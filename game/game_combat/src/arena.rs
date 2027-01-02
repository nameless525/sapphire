//! The arena (`--arena`, M2 O5): the combat stage, and its one home.
//!
//! The look-dev town's square as a place to fight. It draws what the look-dev stage draws, on the
//! same day and under the same light rigs; what it adds is what a fight needs of the place:
//!
//! - **Collision:** `content/arena/square.colliders.ron`. A replay's simulation compiles it in
//!   (`sapphire_gameplay::arena`), so a headless runner needs no assets. The stage loads the same
//!   document as a game would, cooked into its pack ([`COLLIDERS`]), and builds a `PhysicsWorld` from
//!   it ([`ArenaGround`]), which the scene stands on: feet, falls, footsteps, the camera and sound all ask the
//!   scene's ground (`Scene::ground`), and the arena keeps no world. It refuses a pack whose colliders aren't this
//!   build's, and spawn points that don't stand where they should. `--debug-draw colliders` draws the
//!   set over the town, fight or no fight. `tools/sapphire_pipeline/tests/arena.rs` holds the
//!   document to the town's assembly, and this module's tests hold its trees to the stage's plantings.
//! - **The fight's space:** the square's paving between its three rows, 37 m across and 38 m deep,
//!   about 1,150 m² of it reachable. Three sides are the rows' fronts; the street's moon gate and the
//!   courtyard's are closed by blockers, and so is the paving's end on the open side, where the
//!   grass starts. The duel starts on the clear floor right of the pavilion, 11 m by 19 m with one
//!   lantern post in it, so a run or a dodge doesn't find a wall, with a camera's room behind it
//!   and the street's moon gate in the middle of the frame.
//! - **Spawn points:** `sapphire_gameplay::arena`, read from `content/arena/square.spawns.ron`.
//! - **Who stands there:** [`ArenaActors`]: the character, in the look-dev stage's held pose, at the
//!   player's spawn point, and the enemy (`crate::enemy`) and its blade at the enemy's. With `--replay`,
//!   `--record` or `--fight`, each actor's root follows `ActorTransform` a tick at a time, and whoever
//!   else a simulation has comes on as another warrior ([`ArenaActors::next_change`]). Those a zone's
//!   encounters will bring stand by, undrawn, before their triggers fire (`FightShow::follow_volumes`).
//! - **The camera** (`--arena-shot`, [`ArenaShot`]): `sapphire_camera`'s director by default, on its
//!   combat rig, framing both fighters and colliding with the world. `follow` is a plain fixed follow,
//!   what the golden scenes pin, so a change of camera tuning moves none of them. The tests' `framing`
//!   module counts what the director shows over whole fights, and holds it to its bounds.
//!
//! # The seams
//!
//! The arena is where M2's slice meets. Each of these is the one place a package plugs in:
//!
//! - **Moving the player (G1, in):** the `arena` scenario (`sapphire_gameplay::replay`) gives
//!   everyone a capsule on the document's colliders, so a stick collides, steps and jumps.
//!   [`ArenaActors::follow`] reads `ActorView`, whatever moved it.
//! - **Live input (I1 and G6, in):** `--arena --fight` in a window is player against brain with no file
//!   (`crate::combat`), played by the bindings (`crate::combat::read_bindings`), turned by
//!   [`crate::fight::FightShow::camera_heading`], and `--script` drives the same path without a window.
//!   `--arena --record <file> --scenario arena-fight` keeps one, as far as it's got at each trip to the
//!   background. A new fight is a new simulation, and [`ArenaActors::follow`] sees another [`RunKey`]:
//!   everything stands where it now is, and the camera cuts, which
//!   [`crate::fight::FightShow::follow_simulation`] passes on to the renderer as the view's cut, for temporal AA
//!   and the shadows. A party's swap doesn't: who comes in stands where the one who left stood.
//! - **The camera (G5 and G6, in):** [`ArenaCamera`]. Look and zoom reach it through
//!   [`crate::fight::FightShow::drive_camera`]. Its target is the player's soft lock, chosen in the step
//!   (`sapphire_gameplay::SoftLock`), so a fallen enemy, or one out of range, stops being framed, and the
//!   foes nearest the player besides it stand in the shot as long as they're close
//!   (`sapphire_camera::CameraFrame::bystanders`). The player's lock-on button holds the line to it,
//!   through the director's own rig
//!   ([`ArenaActors::set_lock_on`]). Shakes are the director's own calls too, for E3, made on
//!   [`ArenaCamera::director`], which [`ArenaActors::director`] hands to `crate::cues`. The full pose,
//!   including roll, goes to [`OrbitCamera::set_pose`].
//! - **Moves (G2, O3, in) and hits (G3):** `arena-fight` loads the player's real moves and the
//!   `arena` scenario the test moves, and both aim warps, so a script's `Buttons` start them; the script
//!   `arena-walk` (`content/inputs/`) presses only jump. Hits ask the simulation's `PhysicsWorld`, in
//!   `CombatSet::Hits`.
//! - **Animation (N3, in):** `sapphire_stage::scene::Scene::play_fighters` gives each fighter a graph, and each
//!   frame [`ArenaActors::graph_input`] turns what the last step said of it into what its graph plays:
//!   its move at the move's own ticks, its feet from its controller, on its own clock. No root motion comes
//!   from a clip: [`ArenaActors::present`] keeps the transform, and the blade with it, through
//!   [`ArenaActors::hold_blade`].
//! - **IK (N4, in):** each fighter's graph driver casts for its feet on the scene's
//!   ground, and looks at who it's fighting ([`ArenaActors::look_target`]). `--clip <name> --ik on` casts there
//!   too.
//! - **The enemy (O4 and G6, in):** `crate::enemy`'s model and blade, in `spawn_arena`, and its brain in
//!   the `arena-fight` scenario. The `arena` scenario's opponent draws as the same warrior and has no
//!   brain: it just stands there.
//! - **The party (G7, in):** `--party` with the `party` scenario. [`ArenaActors::follow`] takes the player
//!   from whoever's on the field, cutting its graph at a swap, and `crate::party_looks` draws that
//!   member's recolor.
//! - **Effects and cues (E2, E3, in):** `--cues` fires a fight's cues where the simulation has its
//!   actors (`crate::cues::CueStage::Actors`), and `--vfx` draws over whatever scene is up.
//! - **The HUD (I2, in):** `--hud live` shows what [`ArenaActors::hud_values`] reads of the fighters: the
//!   foe the player has, whole, and a small bar for each other one standing.
//! - **Touch (I3, in):** the HUD's zones reach `TickActions` through combat's bindings
//!   (`sapphire_controls::CombatControls::read_touch`), so a fight in a window is played on touch, a
//!   pad or a keyboard (`docs/m2-exit-run.md` has a phone's run).

use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;
use std::time::Duration;

use sapphire_anim::{
    AuthoredFootMotion, CombatInput, GraphInput, HeldFace, HitTaken, MAX_HITS, ReactionInput,
};
use sapphire_assets::AssetId;
use sapphire_assets::material::shader_time;
use sapphire_camera::{CameraDirector, CameraFrame, CameraTuning, MAX_BYSTANDERS, Rig, Subject};
use sapphire_colliders::{ArchivedColliderSet, ArchivedCookedShape, ColliderError, Group};
use sapphire_core::debug_draw::{Color, Shape, Style};
use sapphire_cues::Underfoot;
use sapphire_ecs::bevy_ecs::entity::EntityHashMap;
use sapphire_ecs::prelude::*;
use sapphire_gameplay::arena::{ArenaSpawns, SpawnPoint, cooked_colliders, profile, spawns};
use sapphire_gameplay::replay::{ScenarioError, ZoneFight, find_scenario};
use sapphire_gameplay::zone::{has_ice, is_ice, zone_statics};
use sapphire_gameplay::{
    ActorId, ActorTable, ActorView, Buttons, CharacterController, CueEvent, CueFrom, Faction, HitCue,
    HitOutcome, MoveLibrary, MoveRunner, MoveSetId, PARTY_SLOTS, RunKey, SceneryFloor, SimZone, Simulation,
    TraversalMode, reaction_strength,
};
use sapphire_ground::Ground;
use sapphire_math::{Affine3A, Mat4, Quat, Vec2, Vec3};
use sapphire_moves::{PER_MILLE, RootSample, Weight};
use sapphire_physics::{ColliderId, ColliderSet, HitTarget, PhysicsWorld, Pose, QueryFilter, WorldError};
use sapphire_time::{SimDuration, TICK_HZ};
use sapphire_ui::{
    BossBar, FighterValues, HudValues, OtherFoes, PartyMember, PartyValues, SkillValues, UltimateValues,
};
use sapphire_zone::terrain::ArchivedCookedTerrainField;
use sapphire_zone::water::ArchivedCookedWaterVolume;
use sapphire_zone::{ArchivedZonePresentation, GroundLayers, SurfaceMap, TerrainTile, WaterVolumes};

use crate::combat_views::{self, Canvas};
use crate::enemy;
use crate::swim::{self, FlatWater, SwimEvent, SwimEventKind, SwimEvents, WaveHeight};
use sapphire_stage::RenderTransform;
use sapphire_stage::anim_graph::{LocomotionSamples, combat_input, duration_ticks, time_ticks};
use sapphire_stage::bodies::Finished;
use sapphire_stage::orbit::OrbitCamera;
use sapphire_stage::scene::Scene;
use sapphire_stage::wakes::WaterMark;
use sapphire_stage::water::WaterTwin;

/// Sample the baked root at the same fractional tick as the graph samples the pose.
fn authored_root_at(samples: &[RootSample], position: f64) -> (Vec3, f32) {
    let Some(last) = samples.len().checked_sub(1) else { return (Vec3::ZERO, 0.0) };
    let position = position.clamp(0.0, last as f64);
    let tick = position as usize;
    let blend = (position - tick as f64) as f32;
    let (a, b) = (samples[tick], samples[(tick + 1).min(last)]);
    (a.offset().lerp(b.offset(), blend), a.yaw + (b.yaw - a.yaw) * blend)
}

/// The arena's colliders, by their sidecar's ID (`content/arena/square.colliders.ron.meta`).
pub(crate) const COLLIDERS: AssetId = AssetId::from_text("773529bf-89bd-4e37-b9c7-1a687405b42f");

/// The scenario a replay of the arena on its own starts from.
pub(crate) const SCENARIO: &str = "arena";

/// The scenario of a fight with the enemy (M2 G6): `--fight`, and the replays made from it.
pub const FIGHT_SCENARIO: &str = "arena-fight";

/// The scenario of a party's fight with the enemy (M2 G7): `--fight --party`, and the replays made from it.
pub const PARTY_SCENARIO: &str = "party";

/// The scenario of a party of two playable kinds' fight with the enemy (M5 C8): the heroine and Aster, and
/// the replay made from it.
pub const KINDS_SCENARIO: &str = "party-kinds";

/// The scenario of a party of three playable kinds against a wave of twelve (M5 C12), and the replay made
/// from it: the third kind is named only in its documents.
pub const THREE_KINDS_SCENARIO: &str = "party-three-kinds";

/// The scenario of a fight with two sides of warriors (M3 B1): the replays made from it.
pub const SKIRMISH_SCENARIO: &str = "arena-skirmish";

/// Which noise the director's shakes draw from.
const CAMERA_SEED: u64 = 7;

/// The plain camera's look: how high over the player's feet it aims, how far round from straight
/// behind, how far up, how far back, and its vertical field of view. A chest-high target and a low
/// angle keep the player in the frame's lower middle, at a distance where a dodge doesn't leave the
/// frame. The turn is the opponent's: straight behind, the player stands in front of it.
/// [`ArenaShot::camera`] says what replaces all of it.
const FOLLOW_AIM_HEIGHT: f32 = 1.35;
const FOLLOW_YAW_DEGREES: f32 = 14.0;
const FOLLOW_PITCH_DEGREES: f32 = 6.0;
const FOLLOW_DISTANCE: f32 = 5.2;
const FOLLOW_FOV_DEGREES: f32 = 48.0;

/// What frames the arena (`--arena-shot`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ArenaShot {
    /// `sapphire_camera`'s director, on its combat rig: what a player sees.
    #[default]
    Director,
    /// The plain camera: a fixed follow behind the player, looking up the square toward the street's
    /// moon gate. What the golden scenes pin, so that tuning the director moves none of them.
    Follow,
    /// From high over the square's middle, looking straight down, for checking its colliders against
    /// the town (`--debug-draw colliders`). Holds still.
    Over,
}

impl ArenaShot {
    pub const ALL: [Self; 3] = [Self::Director, Self::Follow, Self::Over];

    pub fn name(self) -> &'static str {
        match self {
            Self::Director => "director",
            Self::Follow => "follow",
            Self::Over => "over",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|shot| shot.name() == name)
    }

    /// The camera, for a player whose feet are at `player`. `--view`, `--fov` and `--zoom` adjust it
    /// as they do a look-dev shot. The director replaces all of it on its first frame.
    pub(crate) fn camera(self, player: Vec3) -> OrbitCamera {
        match self {
            Self::Director | Self::Follow => OrbitCamera::shot(
                follow_target(player),
                FOLLOW_YAW_DEGREES.to_radians(),
                FOLLOW_PITCH_DEGREES.to_radians(),
                FOLLOW_DISTANCE,
                FOLLOW_FOV_DEGREES.to_radians(),
            ),
            Self::Over => {
                OrbitCamera::shot(Vec3::new(0.0, 0.0, 1.0), 0.0, FRAC_PI_2, 52.0, 50f32.to_radians())
            }
        }
    }
}

/// What the plain camera aims at, for a player whose feet are at `player`.
pub(crate) fn follow_target(player: Vec3) -> Vec3 {
    player + Vec3::new(0.0, FOLLOW_AIM_HEIGHT, 0.0)
}

/// The scenario that starts in the arena and goes between the proving zones (M3 W4).
pub const ZONE_TRIP_SCENARIO: &str = "zone-trip";

/// Refuses a fight that doesn't start from a scenario document on the arena's colliders or in a zone, or with
/// `party` a party's on the arena's colliders or in a zone with no way out: its actors aren't standing here, or
/// there aren't three looks to draw them in. Without `party` a party has only the one look. A party in a zone
/// with an exit is refused, naming it (M5 B5): a party's crossing on a stage is unproven. A new scenario here
/// takes no Rust.
pub fn check_scenario(combat: &crate::combat::Combat, party: bool) -> Result<(), String> {
    check_scenario_named(combat.scenario(), party)
}

/// [`check_scenario`] for the scenario named `scenario`, which reads nothing of a run: what a boot checks on a
/// worker (M4 H4, `fight::StandPlan`).
pub fn check_scenario_named(scenario: &str, party: bool) -> Result<(), String> {
    let document = sapphire_script::scenarios::document_of(scenario);
    let on_the_stage =
        document.filter(|document| document.colliders == sapphire_gameplay::arena::COLLIDERS_PATH);
    let has_a_party = on_the_stage.is_some_and(|document| document.party.is_some());
    // A fight a zone stands, a document's on its zone's own colliders (M3 C2) or a zone code builds (M5 B5), and
    // how many ways out its zone has. A built zone this build has no builder for refuses here, saying so.
    let zone = || match document.and(zone_fight_of(scenario)) {
        Some(Ok(fight)) => Ok(Some(fight.exits)),
        Some(Err(error)) => Err(format!("`{scenario}`: {error}")),
        None => Ok(None),
    };
    if party {
        if has_a_party {
            return Ok(());
        }
        // A party in a zone (M5 B5): its triggers, checkpoints and returns watch whoever's on the field, and a
        // swap in a trigger's volume starts its encounter once (`replay::document`'s tests), so it stands here,
        // unless its zone has a way out.
        if document.is_some_and(|document| document.party.is_some()) {
            match zone()? {
                Some(0) => return Ok(()),
                Some(exits) => {
                    return Err(format!(
                        "--arena --party: `{scenario}` stands a party in a zone with {exits} way(s) out, and a \
                         party's crossing to another zone isn't proven on a stage"
                    ));
                }
                None => {}
            }
        }
        return Err(format!(
            "--arena --party plays a fight of a party on the arena's colliders such as `{PARTY_SCENARIO}`, or in \
             a zone with no way out such as `district-encounter`, and this one starts from `{scenario}`"
        ));
    }
    // A fight on the arena's colliders, or one a zone stands with no party; or the one that goes between the
    // proving zones (M3 W4), from the arena.
    // One whose zone refuses to stand is let through, for `FightPlace::of` to say why.
    let in_a_zone =
        document.is_some_and(|document| document.party.is_none()) && zone_fight_of(scenario).is_some();
    // And the animation bench's crowds (M5 C1), code on the arena's colliders.
    let crowd = sapphire_gameplay::replay::CROWD_SCENARIOS.contains(&scenario);
    if (on_the_stage.is_some() && !has_a_party) || in_a_zone || scenario == ZONE_TRIP_SCENARIO || crowd {
        return Ok(());
    }
    Err(format!(
        "--arena plays a fight of a scenario on the arena's colliders such as `{SCENARIO}`, `{FIGHT_SCENARIO}` \
         or `{SKIRMISH_SCENARIO}`, `{ZONE_TRIP_SCENARIO}`, or one in a zone such as `ward-court`, and this one \
         starts from `{scenario}`",
    ))
}

/// [`ZoneFight`] for the scenario named `scenario` among this build's [`crate::combat::SCENARIOS`], if it stands
/// in a zone: a development build's hand a zone code builds its builder (M5 B5), and a game's don't.
pub(crate) fn zone_fight_of(scenario: &str) -> Option<Result<ZoneFight, ScenarioError>> {
    find_scenario(&crate::combat::SCENARIOS, scenario)?.zone_fight()
}

/// Where a fight stands (M3 Q3): the town's square, or a zone a scenario names, whose ground is that zone's
/// colliders, with its terrain (M6 W12b) and its ice (V6b) beside them, and whose fighters stand at its spawners. Either way the
/// stage holds its pack's ground to the one the simulation stands on, which the build holds.
pub struct FightPlace {
    /// The zone, by its stem, and the spawner the player stands at in it, or none for the square.
    pub zone: Option<(&'static str, &'static str)>,
    /// Where the scenario stands its two fighters.
    pub spawns: ArenaSpawns,
    /// The digest of the statics the simulation stands on, which the build holds.
    statics: u64,
}

impl FightPlace {
    /// Where the scenario named `scenario` stands its fight.
    pub fn of(scenario: &str) -> Result<Self, ArenaError> {
        match zone_fight_of(scenario) {
            Some(fight) => {
                let ZoneFight { stem, player_at, spawns, colliders, zone, .. } =
                    fight.map_err(|error| ArenaError::Scenario(error.to_string()))?;
                let zone = sapphire_zone::Zone::read(&zone)
                    .map_err(|error| ArenaError::Scenario(error.to_string()))?;
                let (terrain, water) = (zone.simulation.terrain.as_ref(), &zone.simulation.water);
                let statics = statics_digest(ColliderSet::read(&colliders)?, terrain, water)?;
                Ok(Self { zone: Some((stem, player_at)), spawns, statics })
            }
            None => {
                let statics = statics_digest(ColliderSet::read(&cooked_colliders()?)?, None, &[])?;
                Ok(Self { zone: None, spawns: spawns(), statics })
            }
        }
    }
}

/// The ground of the zone the scenario named `scenario` stands in, at `place`, and its box colliders as blocks to
/// draw, each the transform of a unit box standing on its base's middle (M6 A16b): a look-dev stage for a zone
/// code builds, which has no meshes, so its fight stands in the town's square on the zone's own colliders. Boxes
/// whose tops are at or under the ground's level (the course's ground and its pool's floor) aren't drawn, as the
/// square's paving stands there, unless `ground` asks for them too: a stage with the zone itself open about its
/// blocks and no square (M6 W5, the sandbox's `--zone-open`), whose pool draws its water. A zone's other shapes and
/// its terrain are never drawn.
pub fn zone_blocks(
    scenario: &str,
    place: &FightPlace,
    ground: bool,
) -> Result<(ArenaGround, Vec<Mat4>), ArenaError> {
    let fight = zone_fight_of(scenario)
        .ok_or_else(|| ArenaError::Scenario(format!("{scenario} stands in no zone")))?
        .map_err(|error| ArenaError::Scenario(error.to_string()))?;
    // Boxes alone: a zone with terrain or ice would stand on what this draws nothing of, and its statics wouldn't
    // be the replay's (a stale cook, as the fight would say), so it's refused by name.
    let zone =
        sapphire_zone::Zone::read(&fight.zone).map_err(|error| ArenaError::Scenario(error.to_string()))?;
    if zone.simulation.terrain.is_some() || has_ice(&zone.simulation.water) {
        return Err(ArenaError::Scenario(format!(
            "{scenario}'s zone has terrain or ice, which --zone-blocks doesn't draw: it stands box colliders alone"
        )));
    }
    let set = ColliderSet::read(&fight.colliders)?;
    let floor = ArenaGround::at(set, None, &[], place)?;
    let blocks = set
        .colliders
        .iter()
        .filter_map(|collider| {
            let ArchivedCookedShape::Box { half_extents } = &collider.shape else { return None };
            let half = Vec3::from(half_extents.map(|value| value.to_native()));
            let middle = Vec3::from(collider.position.map(|value| value.to_native()));
            let turn = Quat::from_array(collider.rotation.map(|value| value.to_native()));
            let base = middle + turn * Vec3::new(0.0, -half.y, 0.0);
            (ground || middle.y + half.y > 0.01)
                .then(|| Mat4::from_scale_rotation_translation(half * 2.0, turn, base))
        })
        .collect();
    Ok((floor, blocks))
}

/// The world a fight stands on: the cooked collider `set`, and a zone's `terrain` and the ice of its `water` beside
/// it, past the set's IDs, as the simulation's [`zone_statics`] stands them. With neither, it's the set's alone,
/// as before M6 W12b.
fn fight_world(
    set: &ArchivedColliderSet,
    terrain: Option<&ArchivedCookedTerrainField>,
    water: &[ArchivedCookedWaterVolume],
) -> Result<PhysicsWorld, ArenaError> {
    Ok(PhysicsWorld::new(zone_statics(Some(set), terrain, water)?, 0)?)
}

/// The digest of the statics of [`fight_world`], as the simulation's checksum takes it.
fn statics_digest(
    set: &ArchivedColliderSet,
    terrain: Option<&ArchivedCookedTerrainField>,
    water: &[ArchivedCookedWaterVolume],
) -> Result<u64, ArenaError> {
    Ok(fight_world(set, terrain, water)?.statics_digest())
}

/// Why the stage can't stand on its cooked colliders.
#[derive(Debug, thiserror::Error)]
pub enum ArenaError {
    #[error(transparent)]
    World(#[from] WorldError),
    #[error(transparent)]
    Document(#[from] ColliderError),
    #[error(
        "the pack's colliders aren't this build's, which a replay's simulation stands on: run `cargo xtask \
         content`"
    )]
    StaleCook,
    #[error("the fight's scenario: {0}")]
    Scenario(String),
    #[error("the {who}'s spawn point has nothing under it")]
    NoGround { who: &'static str },
    #[error("the {who}'s spawn point stands {height} m from the ground")]
    OffGround { who: &'static str, height: f32 },
    #[error("a character at the {who}'s spawn point would stand inside collider `{collider}`")]
    Overlapping { who: &'static str, collider: String },
}

/// The arena's collision as the stage loaded it, the statics a replay's simulation has too, with what the arena knows
/// of the place. The arena's fighters stand there by handing it to their scene, which has the world from then on.
pub struct ArenaGround {
    world: PhysicsWorld,
    place: ArenaPlace,
}

/// What the arena knows of the ground its scene is on.
pub(crate) struct ArenaPlace {
    /// Where the fight stands its two fighters.
    spawns: ArenaSpawns,
    /// The kinds of ground its colliders are, by the zone's `surfaces` (M6 A6): empty for ground no zone names,
    /// where every footstep plays its cue's default.
    surfaces: SurfaceMap,
    /// The layers its terrain's tiles paint (M6 W13b), read only where its surfaces name a layer's kind.
    pub(crate) layers: Option<Arc<GroundLayers>>,
    /// It has been offered the stage's live terrain (M6 W14d): the cells brushes pushed before it was built, or a
    /// push since. Built from the cook, it hasn't.
    #[cfg(feature = "dev")]
    took_live: bool,
}

/// The tiles of a zone's terrain whose layers a footstep reads (M6 W13b): every tile, if its `surfaces` name a
/// terrain layer's kind, else none, so a zone naming none reads no tile.
pub(crate) fn layered_tiles(presentation: &ArchivedZonePresentation) -> Vec<AssetId> {
    let names = presentation.surfaces.as_ref().is_some_and(|surfaces| !surfaces.layers.is_empty());
    match presentation.terrain.as_ref() {
        Some(terrain) if names => terrain.cells.iter().map(|cell| cell.tile).collect(),
        _ => Vec::new(),
    }
}

/// The layers `tiles` paint ([`layered_tiles`]), each tile's cooked bytes from `bytes`, for footsteps (M6 W13b):
/// `None` for no tile, refused for a tile that isn't there or doesn't read.
pub(crate) fn ground_layers<'a>(
    tiles: &[AssetId],
    bytes: impl Fn(AssetId) -> Option<&'a [u8]>,
) -> Result<Option<Arc<GroundLayers>>, String> {
    if tiles.is_empty() {
        return Ok(None);
    }
    let read = tiles
        .iter()
        .map(|&id| {
            let bytes = bytes(id).ok_or_else(|| format!("terrain tile {id} isn't loaded"))?;
            TerrainTile::read(bytes).map_err(|error| format!("terrain tile {id}: {error}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let layers = GroundLayers::of_tiles(read).map_err(|error| error.to_string())?;
    Ok(Some(Arc::new(layers)))
}

impl ArenaGround {
    /// Builds the square's world from the cooked `set`, holds it to this build's own document, and checks
    /// the spawn points stand on it.
    pub fn new(set: &ArchivedColliderSet) -> Result<Self, ArenaError> {
        Self::at(set, None, &[], &FightPlace::of(SCENARIO)?)
    }

    /// As [`Self::new`], for the fight at `place`, on its zone's `terrain` beside the set, if it has one
    /// (M6 W12b), and the ice of its `water` past them (V6b).
    pub fn at(
        set: &ArchivedColliderSet,
        terrain: Option<&ArchivedCookedTerrainField>,
        water: &[ArchivedCookedWaterVolume],
        place: &FightPlace,
    ) -> Result<Self, ArenaError> {
        let world = fight_world(set, terrain, water)?;
        let spawns = place.spawns.clone();
        let names = StaticNames { set, terrain, water };
        check_spawn(&world, names, "player", spawns.player)?;
        check_spawn(&world, names, "enemy", spawns.enemy)?;
        for &spawn in &spawns.crowd {
            check_spawn(&world, names, "crowd", spawn)?;
        }
        if place.statics != world.statics_digest() {
            return Err(ArenaError::StaleCook);
        }
        Ok(Self { world, place: ArenaPlace::at(spawns) })
    }

    /// The ground, with its colliders' kinds of ground (M6 A6): a zone's `surfaces` resolved against the set it
    /// was built from.
    #[must_use]
    pub fn with_surfaces(mut self, surfaces: SurfaceMap) -> Self {
        self.place.surfaces = surfaces;
        self
    }

    /// The ground, with the layers its terrain's tiles paint (M6 W13b, [`ground_layers`]), which a footstep on
    /// the terrain reads its kind by where the surfaces name a layer's kind.
    #[must_use]
    pub fn with_layers(mut self, layers: Option<Arc<GroundLayers>>) -> Self {
        self.place.layers = layers;
        self
    }

    /// The layers its terrain's tiles paint ([`Self::with_layers`]), for the stage to hold and count (M6 W13c).
    pub(crate) fn layers(&self) -> Option<Arc<GroundLayers>> {
        self.place.layers.clone()
    }

    /// Stands `scene` on it, and gives what the arena keeps.
    pub(crate) fn stand(self, scene: &mut Scene) -> ArenaPlace {
        scene.stand_on(&self.world);
        self.place
    }

    /// Where the fight stands its two fighters.
    pub fn spawns(&self) -> ArenaSpawns {
        self.place.spawns.clone()
    }
}

impl ArenaPlace {
    /// With the fighters standing at `spawns`, on ground no zone names.
    pub(crate) fn at(spawns: ArenaSpawns) -> Self {
        Self {
            spawns,
            surfaces: SurfaceMap::default(),
            layers: None,
            #[cfg(feature = "dev")]
            took_live: false,
        }
    }

    /// Draws the spawn points, each a character's capsule and an arrow for which way it faces, and every
    /// collider of `ground`'s, if given, as the combat views do.
    fn draw(&self, ground: Option<&Ground>, canvas: &mut impl Canvas) {
        let spawns = &self.spawns;
        if let Some(ground) = ground {
            combat_views::statics(ground.scenery(), spawns.player.position(), canvas);
        }
        let profile = profile();
        let crowd = spawns.crowd.iter().map(|&spawn| (spawn, Color::YELLOW));
        for (spawn, color) in
            [(spawns.player, Color::GREEN), (spawns.enemy, Color::RED)].into_iter().chain(crowd)
        {
            let style = Style::new(color).on_top();
            let feet = spawn.position();
            let from = feet + Vec3::new(0.0, profile.radius, 0.0);
            let to = feet + Vec3::new(0.0, profile.height - profile.radius, 0.0);
            canvas.shape(Shape::Capsule { from, to, radius: profile.radius }, style);
            let facing = Quat::from_rotation_y(spawn.yaw()) * Vec3::Z;
            let from = feet + Vec3::new(0.0, profile.height * 0.6, 0.0);
            canvas.shape(Shape::Arrow { from, to: from + facing * 0.8 }, style);
        }
    }
}

/// The square's ground with two flat cells of terrain beside it at height 0, `[20, 20]` and `[21, 20]`, each 16 m
/// across at a metre's spacing over heights from 0 to 32 m, written as a cook writes a field (M6 W14d's tests), the
/// player standing on the first at (328, 0, 328) and the enemy on the second.
#[cfg(all(test, feature = "dev"))]
pub(crate) fn flat_terrain_ground() -> ArenaGround {
    use sapphire_serialize::rkyv::{self, rancor};
    use sapphire_zone::terrain::{CookedFieldCell, CookedTerrainField, hole_words};

    let cooked = cooked_colliders().expect("it cooks");
    let set = ColliderSet::read(&cooked).expect("it reads");
    let cell = |coord| CookedFieldCell { coord, heights: vec![0; 17 * 17], holes: vec![0; hole_words(17)] };
    let field = CookedTerrainField {
        spacing: 1.0,
        side: 17,
        height_min: 0.0,
        height_max: 32.0,
        cells: vec![cell([20, 20]), cell([21, 20])],
    };
    let bytes = rkyv::to_bytes::<rancor::Error>(&field).expect("a field writes");
    let terrain = rkyv::access::<ArchivedCookedTerrainField, rancor::Error>(&bytes).expect("a field reads");
    let point = |position| SpawnPoint { position, yaw_degrees: 0.0 };
    let place = FightPlace {
        zone: None,
        spawns: ArenaSpawns {
            player: point([328.0, 0.0, 328.0]),
            enemy: point([340.0, 0.0, 328.0]),
            crowd: Vec::new(),
            patrols: Vec::new(),
        },
        statics: statics_digest(set, Some(terrain), &[]).expect("it stands"),
    };
    ArenaGround::at(set, Some(terrain), &[], &place).expect("it stands on the terrain")
}

/// What a fight's statics are called, by ID: the set's colliders by their names, then the terrain's cells by
/// their coordinates, then the ice by its body's name, in the order [`fight_world`] stands them.
#[derive(Clone, Copy)]
struct StaticNames<'a> {
    set: &'a ArchivedColliderSet,
    terrain: Option<&'a ArchivedCookedTerrainField>,
    water: &'a [ArchivedCookedWaterVolume],
}

impl StaticNames<'_> {
    /// The name of static `id`, such as `wall_north`, `terrain cell [0, -1]` or `the ice of mill_pond`.
    fn name(self, id: ColliderId) -> String {
        let index = id.0 as usize;
        if let Some(collider) = self.set.colliders.get(index) {
            return collider.name.to_string();
        }
        let cells = self.terrain.map_or(0, |field| field.cells.len());
        let past = index - self.set.colliders.len();
        if let Some(cell) = self.terrain.and_then(|field| field.cells.get(past)) {
            return format!("terrain cell {:?}", cell.coord());
        }
        // The ice stands one collider a frozen body, in the water's order (`ice_colliders`, by `is_ice` alike).
        let ice = self.water.iter().filter(|body| is_ice(body)).nth(past - cells);
        ice.map_or_else(|| format!("static {}", id.0), |body| format!("the ice of {}", body.name))
    }
}

/// Whether a character fits at `spawn`: on the ground, in nothing.
fn check_spawn(
    world: &PhysicsWorld,
    names: StaticNames<'_>,
    who: &'static str,
    spawn: SpawnPoint,
) -> Result<(), ArenaError> {
    let feet = spawn.position();
    let profile = sapphire_gameplay::ResolvedProfile::new(&profile())
        .expect("the arena's profile is checked by its own test");
    let capsule = profile.capsule();
    let pose = Pose::at(feet + profile.feet_to_center());
    let everything = QueryFilter::new(Group::World.mask() | Group::CharacterBlocker.mask());
    let mut hits = [HitTarget::Static(ColliderId(0)); 1];
    if world.overlap(&capsule, pose, &everything, &mut hits).written > 0 {
        let HitTarget::Static(id) = hits[0] else { unreachable!("this world holds no bodies") };
        return Err(ArenaError::Overlapping { who, collider: names.name(id) });
    }
    let ground = QueryFilter::new(Group::World.mask());
    let over = feet + Vec3::Y;
    let hit = world.cast_ray(over, Vec3::NEG_Y, 3.0, &ground).ok_or(ArenaError::NoGround { who })?;
    let height = 1.0 - hit.distance;
    if height.abs() > 1e-3 {
        return Err(ArenaError::OffGround { who, height });
    }
    Ok(())
}

/// An actor's root, as the fixed step left it, with the step before, to draw between.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Root {
    position: Vec3,
    yaw: f32,
    previous_position: Vec3,
    previous_yaw: f32,
}

impl Root {
    fn at(spawn: SpawnPoint) -> Self {
        Self::standing(spawn.position(), spawn.yaw())
    }

    /// Here, with nothing to draw between.
    fn standing(position: Vec3, yaw: f32) -> Self {
        Self { position, yaw, previous_position: position, previous_yaw: yaw }
    }

    fn advance(&mut self, position: Vec3, yaw: f32) {
        (self.previous_position, self.previous_yaw) = (self.position, self.yaw);
        (self.position, self.yaw) = (position, yaw);
    }

    fn position(&self, alpha: f32) -> Vec3 {
        self.previous_position.lerp(self.position, alpha)
    }

    /// `alpha` of the way from the step before to the latest, the short way round: a yaw turns less than half
    /// a circle a step, but climbing sets it to its face's own, whole turns from what it was.
    fn yaw(&self, alpha: f32) -> f32 {
        self.previous_yaw + sapphire_math::det::wrap_angle(self.yaw - self.previous_yaw) * alpha
    }

    /// Where its entity draws, `alpha` of the way from the step before to the latest.
    fn transform(&self, alpha: f32) -> Mat4 {
        Mat4::from_rotation_translation(Quat::from_rotation_y(self.yaw(alpha)), self.position(alpha))
    }
}

/// What draws an enemy: its model, and what it holds, which is drawn on its own, if it holds a mesh of its own.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ArenaEnemy {
    pub(crate) warrior: Entity,
    /// Its blade, and where its held pose grips it.
    pub(crate) blade: Option<(Entity, enemy::Grip)>,
    /// Its kind of enemy's place among the stage's ([`ArenaActors::set_kinds`]).
    pub(crate) kind: usize,
    /// How big that kind draws.
    pub(crate) sizes: enemy::Sizes,
}

/// A kind of enemy the stage stands by (`FightShow::load_kinds`): the set its fighters play, its place among
/// the stage's, and the key of its name, which the HUD calls them (M4 X2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StagedKind {
    pub(crate) set: MoveSetId,
    pub(crate) place: usize,
    pub(crate) name: String,
    /// Whether its document names it a boss (`KindOfEnemy::boss`), which a boss's element reads (M6 N15).
    pub(crate) boss: bool,
}

/// A warrior of these sizes whose feet are at `position`, as the camera frames one.
fn warrior_subject(sizes: enemy::Sizes, position: Vec3) -> Subject {
    Subject { position, height: sizes.crown, radius: sizes.framed_radius }
}

/// How high the character's eyes stand over its feet, in metres: what the warrior looks at.
pub(crate) const PLAYER_EYES: f32 = 1.5;

/// Farther than this from one frame to the next, in metres, nobody has run: 7 m/s comes to 0.7 m in a tenth of a second.
const ELSEWHERE: f32 = 0.75;

/// The cosine of how far somebody turns at most between two frames: 60°.
const TURNED: f32 = 0.5;

/// Whether whoever was drawn at `before` and is at `after` in the next frame has been put there, and didn't go.
fn is_elsewhere(before: &Mat4, after: &Mat4) -> bool {
    let [from, to] = [before, after].map(|root| root.z_axis.truncate().normalize_or_zero());
    before.w_axis.distance_squared(after.w_axis) > ELSEWHERE * ELSEWHERE || from.dot(to) < TURNED
}

/// What a fighter's graph hears from the steps between one frame and the next.
#[derive(Clone, Copy, Debug, Default)]
struct FighterSignals {
    locomotion: LocomotionSamples,
    /// A new fight or a timeline stood it where it stands since the last frame.
    cut: bool,
    /// The latest hits it took, latest first, on its graph's clock as each was heard (M6 A8): what side each
    /// came from, for the move it started, and its push, for the graph's impact. Presentation's alone: its
    /// player takes them through `GraphPlayer::set_hits`, never its input.
    hits: [Option<HitTaken>; MAX_HITS],
    /// Hits its armour took, all told: each asks its graph for the `flinch` reaction, which a graph without
    /// one counts and plays nothing for. One in a step that also forced a move asks for none: the move is
    /// the reaction.
    absorbed: u32,
    /// What it has heard of the step being followed: nothing between two of them.
    step: StepHits,
    /// The move can begin and end while the fighter is off screen.
    defeat: Option<Defeat>,
    /// Whether its fall has been asked for since it last stood anew (M6 A11): its defeat's, or a dev burst's.
    /// A restart, a swap, a teleport, a zone trip or a new actor clears it, with the rest.
    fell: bool,
    /// Whether its fall came to rest and gave its ragdoll back (M6 A11): it lies as it fell, its pose and
    /// graph held, until it stands anew, as `fell` is cleared. Nothing wakes it: ragdolls don't meet, and a
    /// defeated actor takes no hits.
    lies: bool,
    /// The heavy-hit reaction it plays, which a ragdoll may power (M6 A12), and the playing of it last asked
    /// for ([`ArenaActors::take_powered`]).
    powered: Option<PoweredMove>,
    powered_asked: Option<u32>,
}

/// What a step's hits on one fighter come to, as they're heard one by one.
#[derive(Clone, Copy, Debug, Default)]
struct StepHits {
    /// How strong a reaction the strongest of them forced ([`reaction_strength`]): 0 for none.
    strongest: u8,
    /// Which of the ones heard forced it, counted from 1.
    forcing: Option<usize>,
    heard: usize,
    absorbed: u32,
}

#[derive(Clone, Copy, Debug)]
struct Defeat {
    movement: CombatInput,
    started: f64,
    presented: bool,
}

/// A heavy-hit reaction a fighter plays (M6 A12): its kind's `heavy` or `poise_break` reaction, by the names
/// its set gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PoweredMove {
    /// Which playing of the fighter's moves it is.
    pub(crate) serial: u32,
    /// The tick of the move its body lands on (a knockdown's `body_land` cue), if it has one.
    pub(crate) lands: Option<u32>,
}

/// The cue a knockdown's body lands on, from which a powered reaction's count runs (M6 A12).
const BODY_LAND: sapphire_core::Name = sapphire_core::Name::new("body_land");

/// The heavy-hit reaction `actor` plays, if it plays one: its set's `heavy` or `poise_break` reaction.
fn powered_move(simulation: &Simulation, actor: &ActorView) -> Option<PoweredMove> {
    let current = actor.moves.current?;
    let library = simulation.move_library();
    let reactions = &library.current(actor.moves.set?)?.fighter()?.reactions;
    let named = [reactions.flinch(Weight::Heavy), reactions.poise_break()];
    if !named.contains(&Some(current.name)) {
        return None;
    }
    let cues = &library.get(current.at)?.cues;
    let lands = cues.iter().find(|cue| cue.name() == BODY_LAND).map(|cue| cue.at);
    Some(PoweredMove { serial: current.serial, lands })
}

/// The reaction an absorbed hit asks a fighter's graph for (M6 A8): an additive over whatever it plays.
const ABSORBED_REACTION: sapphire_core::Name = sapphire_core::Name::new("flinch");

/// Under this much across the ground, a hit's normal stands too near upright to say a side by, and the side
/// is where the hit landed from the target's root instead (M6 A8).
const LEVEL_NORMAL: f32 = 0.25;

/// Under this far apart across the ground, in metres, an attacker stands too near its target's root to say a
/// side by, and the hit's normal says it instead (M6 A8).
const ATTACKER_APART: f32 = 0.1;

impl FighterSignals {
    /// Hears `hit`, which landed on `actor` in its latest step, struck by someone standing at `by`. It's stamped on
    /// the graph's clock, `held` ahead of the actor's own under a timeline's hold, so a swing rings on through a hold
    /// that starts after it.
    fn hear(&mut self, hit: &HitCue, by: Option<Vec3>, actor: &ActorView, held: f64) {
        let now = time_ticks(actor.clock_now) + held;
        let step = &mut self.step;
        step.absorbed = step.absorbed.wrapping_add(u32::from(hit.outcome == HitOutcome::Absorbed));
        let weight = match hit.weight {
            Weight::Light => 0,
            Weight::Medium => 1,
            Weight::Heavy => 2,
        };
        let taken = HitTaken::new(blow_from(hit, by, actor), None, weight, now);
        if let Some(taken) = taken {
            self.hits.copy_within(0..MAX_HITS - 1, 1);
            self.hits[0] = Some(taken);
            step.heard += 1;
        }
        let strength = reaction_strength(hit.outcome, hit.weight);
        if strength > step.strongest {
            step.strongest = strength;
            step.forcing = taken.map(|_| step.heard);
        }
    }

    /// Ends the step on `actor` once all its hits are heard. The reaction that plays is the first of the strongest's,
    /// by resolve's own rule ([`reaction_strength`]). It starts on the target's next step and so plays as its next
    /// playing, `started + 1`, and only that hit names it, the playing its side chooses a clip for. The rest swing
    /// the body and choose nothing. Hits armour took ask the graph for the additive, unless the step forced a move.
    fn end_step(&mut self, actor: &ActorView) {
        let step = std::mem::take(&mut self.step);
        // The forcing hit stands `heard - at` places back from the latest, while the ring still holds it.
        if let Some(Some(hit)) = step.forcing.and_then(|at| self.hits.get_mut(step.heard - at)) {
            hit.serial = Some(actor.moves.started.wrapping_add(1));
        }
        if step.strongest == 0 {
            self.absorbed = self.absorbed.wrapping_add(step.absorbed);
        }
    }
}

/// Where `hit` came from, across the ground in `actor`'s own space (+X its left, +Y ahead): where the
/// attacker stands, `by`, from the target's root; with no attacker to read or one standing on the root, the
/// level part of the hit's normal, which points from the hurtbox toward what struck it; and while that
/// stands near upright (a blow from above), where it landed from the root.
///
/// The attacker first (Decision): a sweep's first contact is at its edge, so its normal reads the flank it
/// grazes. A light cut from a metre behind the warrior read 22° off its left by the normal, a side no reader
/// of the fight would name.
fn blow_from(hit: &HitCue, by: Option<Vec3>, actor: &ActorView) -> Vec2 {
    let level = |point: Vec3| Vec3::new(point.x, 0.0, point.z);
    let normal = level(hit.normal);
    let world = match by.map(|by| level(by - actor.position)) {
        Some(apart) if apart.length() >= ATTACKER_APART => apart,
        _ if normal.length() >= LEVEL_NORMAL => normal,
        _ => level(hit.point - actor.position),
    };
    // A character at yaw 0 faces +Z, its left +X.
    let own = Quat::from_rotation_y(-actor.yaw) * world;
    Vec2::new(own.x, own.z)
}

/// Whether `view` is someone to fight, for someone of `side`: up, and not of that side.
fn stands_against(view: &ActorView, side: Faction) -> bool {
    !view.fighter.is_defeated() && view.fighter.faction().is_hostile_to(side)
}

/// The move a player's set names for its ultimate (M3 Q3b), which the HUD's button stands for.
const ULTIMATE: sapphire_core::Name = sapphire_core::Name::new("ultimate");

/// The player's ultimate, for the HUD: its energy meter's share, and whether it has what the set's
/// `ultimate` costs, which is nothing without one. A fighter with no meter has none.
fn ultimate_values(view: &ActorView, cost: u32) -> Option<UltimateValues> {
    let fighter = &view.fighter;
    let max = fighter.max_energy();
    (max > 0).then(|| UltimateValues {
        energy: fighter.energy() as f32 / max as f32,
        ready: fighter.can_afford(cost),
    })
}

/// The party's slots and its swap's button, for the HUD (M5 C9), read from `simulation`'s party as its last
/// step left it: nothing without one. Who comes next is who a press would bring in by the party's own rule
/// (`sapphire_gameplay`'s `party` module), the first after whoever's on the field in the party's order who's
/// standing and rested, and its swap's wait is the rest of the cooldown of whoever's on the field, both on
/// that member's own clock.
fn party_values(simulation: &Simulation) -> Option<PartyValues> {
    let party = simulation.party();
    let tuning = party.tuning()?;
    let active = party.active_slot()?;
    // A share of `whole` ticks still to go, and its whole seconds rounded up, as the skill's are.
    let wait = |left: SimDuration, whole: u32| {
        let whole = SimDuration::from_ticks(u64::from(whole)).as_secs_f32();
        let seconds = left.as_secs_f32();
        let share = if whole > 0.0 { seconds / whole } else { 0.0 };
        (share, (left > SimDuration::ZERO).then(|| seconds.ceil() as u32))
    };
    let mut slots = [None; PARTY_SLOTS];
    for (held, slot) in slots.iter_mut().zip(party.slots()) {
        *held = Some(slot);
    }
    let count = party.slots().count();
    let mut values = PartyValues::default();
    let mut next = None;
    for offset in 1..count {
        let place = (active + offset) % count;
        let Some(slot) = slots[place] else { continue };
        let standing = simulation.actor(slot.actor).is_some_and(|view| !view.fighter.is_defeated());
        if standing && simulation.party_ready_in(slot) == Some(SimDuration::ZERO) {
            next = Some(place);
            break;
        }
    }
    for (place, slot) in slots.iter().flatten().enumerate() {
        let view = simulation.actor(slot.actor);
        let on_field = place == active;
        let left = simulation.party_ready_in(*slot).unwrap_or(SimDuration::ZERO);
        if on_field {
            let (cooldown, seconds) = wait(left, tuning.swap_cooldown);
            values.swap = SkillValues { cooldown, seconds };
        }
        let (rest, seconds) = if on_field { (0.0, None) } else { wait(left, tuning.rest) };
        values.push(PartyMember {
            hp: view.map_or(0.0, |view| fighter_values(&view, false).hp),
            on_field,
            down: view.is_none_or(|view| view.fighter.is_defeated()),
            rest,
            seconds,
            next: next == Some(place),
        });
    }
    Some(values)
}

/// A boss's bar for `actor`, if its kind of enemy is a boss: a mark where each of its phases falls (M3 B3).
/// The HUD's words draw its kind's name over it ([`ArenaActors::foe_name`]).
fn boss_bar(simulation: &Simulation, actor: ActorId) -> Option<BossBar> {
    let library = simulation.move_library();
    let mind = library.mind(simulation.actor(actor)?.moves.set?)?;
    mind.boss()?;
    let mut bar = BossBar::default();
    for phase in mind.phases() {
        bar.mark(f32::from(phase.at) / f32::from(PER_MILLE));
    }
    Some(bar)
}

/// One fighter's bars, for the HUD: `points` asks for its health in digits.
fn fighter_values(view: &ActorView, points: bool) -> FighterValues {
    let share = |left: u32, whole: u32| if whole == 0 { 1.0 } else { left as f32 / whole as f32 };
    let fighter = &view.fighter;
    FighterValues {
        hp: share(fighter.health(), fighter.max_health()),
        poise: share(fighter.poise(), fighter.max_poise()),
        hp_points: points.then(|| fighter.health()),
    }
}

/// The camera's rig for the field fighter's traversal mode (M6 A16b, A20), which takes the view from the framing
/// rigs while the mode lasts: one rig a mode, so a new mode's (A18's grapple) joins here.
fn traversal_rig(mode: TraversalMode) -> Option<Rig> {
    match mode {
        TraversalMode::Climbing => Some(Rig::Climb),
        TraversalMode::Gliding => Some(Rig::Glide),
        // A dive keeps the swim's rig (M6 A19): the water's, at the surface or under it.
        TraversalMode::Swimming | TraversalMode::Diving => Some(Rig::Swim),
        TraversalMode::None => None,
    }
}

/// The rigs [`traversal_rig`] turns on.
const TRAVERSAL_RIGS: [Rig; 3] = [Rig::Climb, Rig::Glide, Rig::Swim];

/// `sapphire_camera`'s director as the arena runs it (M2 G5), and what the frame's clock and input
/// have given it since its last frame.
struct ArenaCamera {
    /// How the player faces where the run on the stage starts: at the authored spawn, until a run starts
    /// elsewhere, as one from a save's checkpoint does.
    spawn_yaw: f32,
    director: CameraDirector,
    dt: f32,
    look: Vec2,
    zoom: f32,
}

impl ArenaCamera {
    /// On its combat rig, behind the player, as it faces at its spawn point. Its first frame is a cut,
    /// so it opens settled.
    fn new(spawn_yaw: f32) -> Self {
        let tuning = CameraTuning::default_tuning();
        let pitch = tuning.explore.pitch;
        let mut director =
            CameraDirector::new(tuning, CAMERA_SEED).expect("the shipped tuning is checked by its own test");
        director.set_rig(Rig::Combat, true);
        director.look_from(spawn_yaw, pitch);
        Self { spawn_yaw, director, dt: 0.0, look: Vec2::ZERO, zoom: 0.0 }
    }

    /// Behind the player again and settled, for a new fight, whatever rigs are on, with no shake of the
    /// last one.
    fn start_over(&mut self) {
        let pitch = self.director.tuning().explore.pitch;
        self.director.set_takeover(None);
        self.director.look_from(self.spawn_yaw, pitch);
        self.director.cut();
        self.director.reset_shakes(CAMERA_SEED);
        self.discard_input();
    }

    /// Takes how the player faces as a run starts, `yaw`. Returns whether that's another way than the last did.
    fn start_facing(&mut self, yaw: f32) -> bool {
        let turned = sapphire_math::det::wrap_angle(yaw - self.spawn_yaw).abs() > 1e-3;
        if turned {
            self.spawn_yaw = yaw;
        }
        turned
    }

    fn discard_input(&mut self) {
        self.dt = 0.0;
        self.look = Vec2::ZERO;
        self.zoom = 0.0;
    }
}

/// What draws a fighter on the stage, which what poses it finds its clips and its versions by (M5 C7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FighterKind {
    /// The scene's character, as whichever playable kind it draws as (`Content::character_kind`): one entity
    /// draws a party's member on the field, as the kind that member is, so the kind is the content's to say
    /// and changes at a swap (M5 C8), with no copy here to fall behind it.
    Playable,
    /// A warrior, as the kind of enemy at this place among the stage's.
    Enemy(usize),
}

/// One who fights on the stage: the character, or a warrior.
#[derive(Clone, Copy, Debug)]
struct StageFighter {
    entity: Entity,
    root: Root,
    /// This frame's world-space mark, independent of the simulation and its interpolated root.
    staged: Option<sapphire_sequencer::Placed>,
    /// What its graph has yet to hear.
    signals: FighterSignals,
    /// A warrior's blade, which is drawn on its own, and the joint that holds it and where that is in the
    /// warrior's model space. The character's is `crate::blade`'s.
    blade: Option<(Entity, enemy::Grip)>,
    /// What draws it.
    kind: FighterKind,
    /// How big a warrior draws. The character draws as it is.
    sizes: enemy::Sizes,
    /// The water's surface over its feet at the last step followed, if they're in water (M6 A19).
    surface: Option<f32>,
}

impl StageFighter {
    /// A warrior drawn by `parts`, at the origin until something stands it somewhere.
    fn of(parts: ArenaEnemy) -> Self {
        Self {
            entity: parts.warrior,
            root: Root::standing(Vec3::ZERO, 0.0),
            staged: None,
            signals: FighterSignals::default(),
            blade: parts.blade,
            kind: FighterKind::Enemy(parts.kind),
            sizes: parts.sizes,
            surface: None,
        }
    }

    /// Draws its blade in its hand, as its last pose has it, with the fighter standing at `root`.
    fn hold_blade_at(&self, world: &mut World, root: Mat4) {
        if let Some((blade, grip)) = self.blade
            && let Some(mut transform) = world.get_mut::<RenderTransform>(blade)
        {
            transform.set_if_neq(RenderTransform(root * grip.at));
        }
    }
}

/// What a simulation has that the stage doesn't yet: [`ArenaActors::next_change`].
#[derive(Clone, Copy, Debug)]
pub(crate) enum RosterChange {
    /// This actor needs a warrior to draw it: [`ArenaActors::stand`].
    Arrived(ActorId),
    /// This warrior's actor is gone, and it's off the roster: nothing's left to draw it for.
    Left { warrior: Entity },
}

/// How the water follows a fighter in a presented frame (M6 H6b), by its traversal and the surface over its feet:
/// a swimmer at the surface for its wake, afloat (swimming under no surface, or diving), or on its feet as a wader.
#[derive(Clone, Copy, Debug, PartialEq)]
enum WaterFollow {
    Swimmer(f32),
    Afloat,
    Wader(Option<f32>),
}

impl WaterFollow {
    const fn of(traversal: TraversalMode, surface: Option<f32>) -> Self {
        match (traversal, surface) {
            (TraversalMode::Swimming, Some(surface)) => Self::Swimmer(surface),
            (TraversalMode::Swimming | TraversalMode::Diving, _) => Self::Afloat,
            (_, surface) => Self::Wader(surface),
        }
    }
}

/// Everyone on the stage and where the simulation has them: what the scene carries from the simulation
/// to the frame (rule R4). A fighter's place is its number here: the character is 0 and the warriors
/// follow, in the order of their actors' IDs. Each frame walks them all, with no list to make.
pub struct ArenaActors {
    fighters: Vec<StageFighter>,
    /// Inverse of the roster for pose and fall queries. Evaluation order stays with `fighters`.
    places: EntityHashMap<usize>,
    /// What the last step said of each of them, for what poses them to read. Nothing before a fight.
    /// Beside [`Self::fighters`] rather than in it, so a fight's cues can read it as it stands.
    seen: Vec<Option<ActorView>>,
    /// Each set of moves a kind of enemy plays, that kind's place among the stage's, and its name. An actor
    /// on any other set draws as the first kind, and goes unnamed.
    kinds: Vec<StagedKind>,
    /// The foe the player has now, which the HUD shows and the character looks at.
    shown: Option<ActorId>,
    /// An encounter's leading actor keeps the role even as the stage's roster changes order.
    encounter_foe: Option<ActorId>,
    has_encounters: bool,
    /// What the player's set's `ultimate` costs, as of the last step: nothing without one.
    ultimate_cost: u32,
    /// Whether the player's lock-on is on.
    locked_on: bool,
    /// Live bindings resolve Hold or Toggle into a level. Older scripts and replays send pulses.
    lock_on_level: bool,
    /// The run last followed, and its tick then. None before observing a fight.
    followed_run: Option<(RunKey, u64)>,
    /// How far the graphs' clocks run ahead of the fighters' own under a timeline's hold, in ticks: what a
    /// hit heard now is stamped on (M6 A8).
    held: f64,
    /// The plain camera follows the player, unless another shot holds still.
    follows: bool,
    /// The director, on its own shot.
    camera: Option<ArenaCamera>,
    place: ArenaPlace,
    /// Whether a fight has stepped, which draws the colliders itself.
    fighting: bool,
    /// The foe shown is a boss, as of the last step.
    boss: Option<BossBar>,
    /// The player's party, as of the last step: nothing without one.
    party: Option<PartyValues>,
    /// The water's waves a swimmer bobs on (M6 A19): the stage's twin once the fight hands it (M6 H1a,
    /// [`Self::follow_water`]), flat until then.
    waves: Box<dyn WaveHeight + Send + Sync>,
    /// The stage's twin the waves are a copy of, to tell when the zone's water changes.
    water: Option<WaterTwin>,
    /// The swim events since their reader last drained them (M6 A19), for W5's rings.
    swim_events: SwimEvents,
    /// The time the waves are sampled at, as the renderer's shaders read it (M6 A19): the scene's presented clock
    /// at the frame being drawn, in seconds wrapped to `SHADER_TIME_PERIOD`.
    wave_seconds: f32,
}

impl ArenaActors {
    /// The two at their spawn points in `place`, drawn by `player` and `enemy`.
    pub(crate) fn new(player: Entity, enemy: ArenaEnemy, shot: ArenaShot, place: ArenaPlace) -> Self {
        let spawns = &place.spawns;
        let character = StageFighter {
            entity: player,
            root: Root::at(spawns.player),
            staged: None,
            signals: FighterSignals::default(),
            blade: None,
            kind: FighterKind::Playable,
            sizes: enemy.sizes,
            surface: None,
        };
        let warrior = StageFighter { root: Root::at(spawns.enemy), ..StageFighter::of(enemy) };
        Self {
            fighters: vec![character, warrior],
            places: EntityHashMap::from([(player, 0), (warrior.entity, 1)]),
            seen: vec![None; 2],
            kinds: Vec::new(),
            shown: None,
            encounter_foe: None,
            has_encounters: false,
            ultimate_cost: 0,
            locked_on: false,
            lock_on_level: false,
            followed_run: None,
            held: 0.0,
            follows: shot == ArenaShot::Follow,
            camera: (shot == ArenaShot::Director).then(|| ArenaCamera::new(spawns.player.yaw())),
            place,
            fighting: false,
            boss: None,
            party: None,
            waves: Box::new(FlatWater),
            water: None,
            swim_events: SwimEvents::default(),
            wave_seconds: 0.0,
        }
    }

    /// Says which kind of enemy draws the fighters on each set, and what the HUD calls them: those a stage has
    /// stood by (`FightShow::load_kinds`). Anyone on another set draws as the first, and goes unnamed.
    pub(crate) fn set_kinds(&mut self, kinds: Vec<StagedKind>) {
        self.kinds = kinds;
    }

    /// The place of the kind of enemy that draws `actor`.
    pub(crate) fn kind_of(&self, actor: &ActorView) -> usize {
        self.kind_of_set(actor.moves.set)
    }

    /// The place of the kind of enemy that draws someone on `set`.
    pub(crate) fn kind_of_set(&self, set: Option<MoveSetId>) -> usize {
        self.kinds.iter().find(|kind| Some(kind.set) == set).map_or(0, |kind| kind.place)
    }

    /// How many warriors of the kind at `kind` stand here with no actor yet.
    pub(crate) fn free_warriors_of(&self, kind: usize) -> usize {
        let free = self.seen.iter().zip(&self.fighters).skip(1).filter(|(seen, _)| seen.is_none());
        free.filter(|(_, fighter)| fighter.kind == FighterKind::Enemy(kind)).count()
    }

    /// What draws `fighter`.
    pub(crate) fn kind(&self, fighter: usize) -> FighterKind {
        self.fighters[fighter].kind
    }

    /// The place of the kind of enemy whose name hashes to `name` (`enemy-warrior`, `boss-captain`): what a
    /// timeline's or a conversation's role names it by (M5 C5).
    pub(crate) fn kind_named(&self, name: sapphire_core::Name) -> Option<usize> {
        self.kinds.iter().find(|kind| sapphire_core::Name::new(&kind.name) == name).map(|kind| kind.place)
    }

    /// How many fight here, the player among them.
    pub(crate) fn fighter_count(&self) -> usize {
        self.fighters.len()
    }

    /// The entity that draws `fighter`, the player being 0.
    pub(crate) fn entity(&self, fighter: usize) -> Entity {
        self.fighters[fighter].entity
    }

    /// Where `fighter`'s own clock stood at the latest step, in ticks with a fraction: what its animation
    /// levels count whole ticks of (M5 C1). Nothing before a fight.
    pub(crate) fn clock_ticks(&self, fighter: usize) -> Option<f64> {
        self.seen[fighter].as_ref().map(|view| time_ticks(view.clock_now))
    }

    /// The latest hits `fighter` took, latest first, each on its graph's clock as it was heard: what its
    /// player's `GraphPlayer::set_hits` takes (M6 A8).
    pub(crate) fn hits(&self, fighter: usize) -> [Option<HitTaken>; MAX_HITS] {
        self.fighters[fighter].signals.hits
    }

    /// `fighter`'s fall, once (M6 A11): the first time it is asked after the fighter's defeat (or, with
    /// `forced`, whether it is defeated or not), the latest hit it took, the defeating blow, if any. `None`
    /// before a defeat and ever after the first, until it stands anew. Allocates nothing.
    pub(crate) fn take_fall(&mut self, fighter: usize, forced: bool) -> Option<Option<HitTaken>> {
        let defeated = self.seen[fighter].is_some_and(|view| view.fighter.is_defeated());
        let signals = &mut self.fighters[fighter].signals;
        // A burst (`forced`) asks again of one refused or lost, never of one lying as it fell.
        if (signals.fell && !forced) || signals.lies || !(defeated || forced) || self.seen[fighter].is_none()
        {
            return None;
        }
        signals.fell = true;
        Some(signals.hits[0])
    }

    /// The heavy-hit reaction `fighter` plays, once a playing (M6 A12): the first time it is asked in each, with
    /// the hit that started it (the latest it took of that playing, else the latest at all). `None` while it
    /// plays none, and ever after the first ask of a playing. Allocates nothing.
    pub(crate) fn take_powered(&mut self, fighter: usize) -> Option<(PoweredMove, Option<HitTaken>)> {
        let signals = &mut self.fighters[fighter].signals;
        let powered = signals.powered?;
        if signals.powered_asked == Some(powered.serial) {
            return None;
        }
        signals.powered_asked = Some(powered.serial);
        let hits = signals.hits.iter().flatten();
        let hit = hits.clone().find(|hit| hit.serial == Some(powered.serial)).or_else(|| hits.clone().next());
        Some((powered, hit.copied()))
    }

    /// The run last followed and its tick then, if one was.
    pub(crate) fn followed_run(&self) -> Option<(RunKey, u64)> {
        self.followed_run
    }

    /// The simulation's tick at the last step followed, if one was.
    pub(crate) fn followed_tick(&self) -> Option<u64> {
        self.followed_run.map(|(_, tick)| tick)
    }

    /// Whether `fighter`'s fall was asked for since it last stood anew ([`Self::take_fall`]).
    pub(crate) fn has_fallen(&self, fighter: usize) -> bool {
        self.fighters[fighter].signals.fell
    }

    /// Lays `fighter` down as its fall came to rest (M6 A11): it holds that pose until it stands anew.
    pub(crate) fn lie_down(&mut self, fighter: usize) {
        self.fighters[fighter].signals.lies = true;
    }

    /// Whether `fighter` lies as its fall came to rest ([`Self::lie_down`]).
    pub(crate) fn lies(&self, fighter: usize) -> bool {
        self.fighters[fighter].signals.lies
    }

    /// Stops every fighter of the kind at `kind` lying as it fell, still fallen (a new version of the kind
    /// replaced the pose it lay in): each fallen one, lying or with its fall restocked away in flight, plays
    /// its graph's defeat end again from a cut, as after a lost drop, so neither its pose nor its springs
    /// carry over from where it lay. A fighter `--defeat-burst` asked to fall counts as fallen though the
    /// tier's cap refused it and it stands: its graph is cut too, its blends and springs starting afresh
    /// (development only, a burst and a reload of its kind).
    pub(crate) fn stand_kind_up(&mut self, kind: usize) {
        for fighter in &mut self.fighters {
            if fighter.kind == FighterKind::Enemy(kind) && fighter.signals.fell {
                fighter.signals.lies = false;
                fighter.signals.cut = true;
            }
        }
    }

    /// The place of the fighter `entity` draws, if one does.
    pub(crate) fn place_of_entity(&self, entity: Entity) -> Option<usize> {
        self.places.get(&entity).copied()
    }

    /// Says how far, in ticks, the fighters' graphs' clocks run ahead of their own under a timeline's hold,
    /// as the next [`Self::follow`] stamps the hits it hears (M6 A8).
    pub(crate) fn hold(&mut self, held: f64) {
        self.held = held;
    }

    /// Whether `fighter` was stood somewhere new since its graph last played, which its next frame poses.
    pub(crate) fn is_cut(&self, fighter: usize) -> bool {
        self.fighters[fighter].signals.cut
    }

    /// What the last step said of the player, nothing before a fight.
    pub(crate) fn player_seen(&self) -> Option<&ActorView> {
        self.seen[0].as_ref()
    }

    /// The player and the first warrior, each one's entity and what the last step said of it: the two a
    /// fight's simulation-owned bodies pose. Nothing's said before a fight. Only the player, while no warrior
    /// stands here: a zone's encounter takes every one off when a new run starts, until its first wave
    /// comes (M3 C2), and a warrior left behind by a zone trip is gone.
    pub(crate) fn fighters(&self) -> impl Iterator<Item = (Entity, Option<&ActorView>)> {
        self.fighters.iter().zip(&self.seen).take(2).map(|(fighter, seen)| (fighter.entity, seen.as_ref()))
    }

    /// The next change a simulation asks of who's on the stage, after each of its steps and before
    /// [`Self::follow`], until there's none. Allocates nothing.
    pub(crate) fn next_change(&mut self, simulation: &Simulation, cast: &[ActorId]) -> Option<RosterChange> {
        if let Some(change) = self.bind_free_warriors(simulation, cast) {
            return Some(change);
        }
        // Both rosters are in ID order. A new recording can reuse an ID for another kind of
        // enemy or a party member. Retain the matching prefix so the first foe stays first.
        let mut needed = Self::warriors(simulation, cast);
        for place in 1..self.fighters.len() {
            if let Some(seen) = &self.seen[place]
                && needed.next().is_none_or(|(id, set)| {
                    seen.id != id || self.fighters[place].kind != FighterKind::Enemy(self.kind_of_set(set))
                })
            {
                return Some(self.take_off(place));
            }
        }
        // Keep the preview warrior for a wave still to come. A cleared walk has nobody left
        // to bind it to, and a trip leaves the zone it stood in, so put it with the hidden
        // spares until a later wave or run needs it.
        let cleared = || {
            simulation.zone().is_some_and(|zone| {
                !zone.encounters().is_empty()
                    && zone
                        .encounters()
                        .iter()
                        .all(|encounter| encounter.phase() == sapphire_gameplay::EncounterPhase::Cleared)
            })
        };
        if let Some(free) = self.seen.iter().skip(1).position(Option::is_none)
            && (simulation.current_zone().is_some() || cleared())
        {
            return Some(self.take_off(free + 1));
        }
        needed.next().map(|(id, _)| RosterChange::Arrived(id))
    }

    /// Takes the warrior at `place` off the stage.
    fn take_off(&mut self, place: usize) -> RosterChange {
        let fighter = self.fighters.remove(place);
        self.seen.remove(place);
        // Rebuild after compaction, retaining capacity for later arrivals without tombstones.
        self.places.clear();
        for (place, fighter) in self.fighters.iter().enumerate() {
            self.places.insert(fighter.entity, place);
        }
        RosterChange::Left { warrior: fighter.entity }
    }

    /// How many warriors stand here with no actor yet.
    pub(crate) fn free_warriors(&self) -> usize {
        self.seen.iter().skip(1).filter(|seen| seen.is_none()).count()
    }

    /// Makes room for `more` to stand here, so their arrival allocates nothing here.
    pub(crate) fn reserve(&mut self, more: usize) {
        self.fighters.reserve(more);
        self.places.reserve(more);
        self.seen.reserve(more);
    }

    /// Every actor with a capsule except the player and party, in ID order. Read just
    /// the components needed for seating. Follow reads the full views after any changes.
    fn warriors(
        simulation: &Simulation,
        cast: &[ActorId],
    ) -> impl Iterator<Item = (ActorId, Option<MoveSetId>)> {
        let world = simulation.world();
        let party = simulation.party();
        world.resource::<ActorTable>().iter().filter_map(move |(id, entity)| {
            if cast.first() == Some(&id) || party.slots().any(|slot| slot.actor == id) {
                return None;
            }
            let actor = world.entity(entity);
            let controller = actor.get::<CharacterController>().expect("every actor has a controller");
            controller
                .is_active()
                .then(|| (id, actor.get::<MoveRunner>().expect("every actor has a runner").set()))
        })
    }

    /// Gives a warrior no actor has yet to the first who needs one, so a fight starts on those who stood
    /// here before it. One of another kind than that actor's can't draw it, and goes: the change to make.
    fn bind_free_warriors(&mut self, simulation: &Simulation, cast: &[ActorId]) -> Option<RosterChange> {
        while let Some(free) = self.seen.iter().skip(1).position(Option::is_none) {
            let (id, set) = Self::warriors(simulation, cast)
                .find(|&(id, _)| !self.seen[1..].iter().flatten().any(|seen| seen.id == id))?;
            let place = free + 1;
            if self.fighters[place].kind != FighterKind::Enemy(self.kind_of_set(set)) {
                return Some(self.take_off(place));
            }
            let actor = simulation.actor(id);
            // A wave's first can come anywhere in its zone: it stands there, as `Self::stand` puts the rest,
            // rather than sweeping across from where the warrior stood.
            let fighter = &mut self.fighters[place];
            if let Some(actor) = &actor
                && fighter.root.position.distance(actor.position) > 1.0
            {
                fighter.root = Root::standing(actor.position, actor.yaw);
                fighter.signals = FighterSignals { cut: true, ..Default::default() };
            }
            self.seen[place] = actor;
        }
        None
    }

    /// Stands `warrior` on the stage for an actor [`Self::next_change`] named, where it stands now.
    pub(crate) fn stand(&mut self, warrior: ArenaEnemy, actor: ActorView) {
        self.places.insert(warrior.warrior, self.fighters.len());
        self.fighters.push(StageFighter {
            root: Root::standing(actor.position, actor.yaw),
            signals: FighterSignals { cut: true, ..Default::default() },
            ..StageFighter::of(warrior)
        });
        self.seen.push(Some(actor));
    }

    /// What `fighter`'s graph plays this frame, the player being 0, `alpha` of the way from its last step
    /// to its latest, as its transform draws. A frozen clock asks the same thing at every `alpha`, and
    /// a defeated fighter keeps its last move's end once that move's over (`GraphInput::defeated`).
    /// Nothing before a fight.
    pub(crate) fn graph_input(&mut self, fighter: usize, alpha: f32) -> Option<GraphInput> {
        let view = self.seen[fighter].as_ref()?;
        let signals = &mut self.fighters[fighter].signals;
        let alpha = if alpha >= 0.0 { f64::from(alpha.min(1.0)) } else { 0.0 };
        let behind = (1.0 - alpha) * duration_ticks(view.clock_delta);
        let locomotion = signals.locomotion.input(view);
        let reaction = match signals.absorbed {
            0 => ReactionInput::default(),
            count => ReactionInput { name: ABSORBED_REACTION, count },
        };
        let ticks = time_ticks(view.clock_now) - behind;
        let mut combat = combat_input(view, behind);
        let mut cut = std::mem::take(&mut signals.cut);
        if view.fighter.is_defeated() {
            // A hit can defeat a fighter one step before its forced reaction starts.
            combat = combat.filter(|movement| {
                signals.defeat.is_some_and(|defeat| defeat.movement.serial == movement.serial)
            });
        }
        if let Some(defeat) = &mut signals.defeat {
            if combat.is_none() && (cut || !defeat.presented) {
                // Hand over a missed move once, on a cut so none of its events play late.
                combat = Some(CombatInput { position: ticks - defeat.started, ..defeat.movement });
                cut = true;
            }
            defeat.presented = true;
        }
        Some(GraphInput { ticks, locomotion, combat, reaction, cut, defeated: view.fighter.is_defeated() })
    }

    /// `fighter`'s own clock's presented time, in ticks, `alpha` of the way from its last step to its latest, and
    /// whether it's defeated (M6 Y7, the breath's): its clock runs at its own speed through another's slow motion.
    pub(crate) fn presented(&self, fighter: usize, alpha: f32) -> Option<(f64, bool)> {
        let view = self.seen.get(fighter)?.as_ref()?;
        let alpha = if alpha >= 0.0 { f64::from(alpha.min(1.0)) } else { 0.0 };
        let behind = (1.0 - alpha) * duration_ticks(view.clock_delta);
        Some((time_ticks(view.clock_now) - behind, view.fighter.is_defeated()))
    }

    /// The move's authored root at this render sample, independent of warp and actor collisions.
    pub(crate) fn authored_foot_motion(
        &self,
        fighter: usize,
        position: f64,
        moves: &MoveLibrary,
    ) -> Option<AuthoredFootMotion> {
        let current = self.seen[fighter]?.moves.current?;
        let motion = moves.get(current.at)?;
        if !motion.warps.iter().any(|warp| warp.max_distance > 0.0) {
            return None;
        }
        let (position, yaw) = authored_root_at(motion.tables.root_samples(), position);
        let scale = if fighter == 0 { 1.0 } else { self.fighters[fighter].sizes.scale };
        Some(AuthoredFootMotion {
            serial: current.serial,
            source_from_model: Affine3A::from_scale_rotation_translation(
                Vec3::splat(scale),
                Quat::from_rotation_y(yaw),
                position,
            ),
        })
    }

    /// The face `fighter` climbs, from the last step, or `None` off one (M6 A16b): what its hands and feet hold,
    /// either of a corner's two faces while a turn carries it (M6 A18).
    pub(crate) fn climb_face(&self, fighter: usize) -> Option<HeldFace> {
        sapphire_gameplay::body::held_face(self.seen.get(fighter)?.as_ref()?)
    }

    /// What `fighter`'s running traversal move holds, from the last step (M6 A18): a mantle's ledge or a grapple's
    /// anchor, or `None`. The stage's IK finds where on it the wrists go.
    pub(crate) fn hands_aim(&self, fighter: usize) -> Option<sapphire_gameplay::body::HandsAim> {
        sapphire_gameplay::body::hands_aim(self.seen.get(fighter)?.as_ref()?)
    }

    /// What `fighter` looks at: the head of whoever it's fighting, while they're up to look at. The player's
    /// is the foe it has, and a warrior's is who its brain's after, or the player with no brain.
    pub(crate) fn look_target(&self, fighter: usize, alpha: f32) -> Option<Vec3> {
        let other = if fighter == 0 {
            self.place_of(self.shown?)?
        } else {
            let foe = self.seen[fighter].as_ref()?.brain.target();
            foe.and_then(|foe| self.place_of(foe)).unwrap_or(0)
        };
        self.seen[other].as_ref().filter(|view| !view.fighter.is_defeated())?;
        Some(self.head(other, alpha))
    }

    /// Where `fighter`'s head is drawn, `alpha` of the way between its last two steps: its root, raised to its
    /// eyes. What a look turns to, and what a timeline's focus on its role keeps sharp (M5 L8).
    pub(crate) fn head(&self, fighter: usize, alpha: f32) -> Vec3 {
        let height = if fighter == 0 { PLAYER_EYES } else { self.fighters[fighter].sizes.eyes };
        self.drawn(fighter, alpha).w_axis.truncate() + Vec3::Y * height
    }

    /// The takeover's share of the view: how far a timeline's shot, and so its focus, is in (M5 L8). 0 with no
    /// director, which shows no shot.
    pub(crate) fn takeover_weight(&self) -> f32 {
        self.camera.as_ref().map_or(0.0, |camera| camera.director.weight(Rig::Takeover))
    }

    pub(crate) fn staged_foe(&self) -> Option<usize> {
        if self.has_encounters {
            self.place_of(self.encounter_foe?)
        } else {
            (self.fighters.len() > 1).then_some(1)
        }
    }

    fn follow_encounters(&mut self, simulation: &Simulation, cast: &[ActorId]) {
        let encounters = simulation.zone().map_or(&[][..], SimZone::encounters);
        self.has_encounters = !encounters.is_empty();
        let mut running =
            encounters.iter().filter(|e| e.phase() == sapphire_gameplay::EncounterPhase::Running);
        // The first authored spawner plays the lead. Don't guess when several rooms are active.
        self.encounter_foe = if let Some(lead) = running.next() {
            lead.fighters().next().filter(|_| running.next().is_none())
        } else if self.has_encounters
            && let [_, opponent] = cast
            && encounters.iter().all(|e| e.phase() == sapphire_gameplay::EncounterPhase::Cleared)
            && let Some(player) = self.seen[0]
            && let Some(foe) = self.place_of(*opponent).and_then(|slot| self.seen[slot])
            && stands_against(&foe, player.fighter.faction())
        {
            // The court duel explicitly casts its own warrior in a ward with all rooms cleared.
            // Resolve that actor by ID, even if defeated fighters still occupy earlier slots.
            Some(*opponent)
        } else {
            None
        };
    }

    /// Has `fighter` stand where a timeline places it in this frame, drawn `alpha` of the way between its last two steps, or
    /// with none where the simulation has it. If that's somewhere else at once, as a timeline may begin, end or cut from one
    /// place to another, its graph cuts there too, and whoever holds it lets go.
    pub(crate) fn stage_at(
        &mut self,
        fighter: usize,
        placed: Option<sapphire_sequencer::Placed>,
        alpha: f32,
    ) {
        if self.fighters[fighter].staged == placed {
            return;
        }
        let before = self.drawn(fighter, alpha);
        self.fighters[fighter].staged = placed;
        if is_elsewhere(&before, &self.drawn(fighter, alpha)) {
            self.fighters[fighter].signals.cut = true;
        }
    }

    /// The place of `actor`, if it's on the stage.
    pub(crate) fn place_of(&self, actor: ActorId) -> Option<usize> {
        self.seen.iter().position(|seen| seen.is_some_and(|seen| seen.id == actor))
    }

    /// The swim events kept since they were last drained (M6 A19): enters, leaves, dives and surfacings as the arena
    /// followed the steps, however many a frame took, and the strokes its fighters' poses passed.
    #[must_use]
    pub fn swim_events(&self) -> &SwimEvents {
        &self.swim_events
    }

    /// Takes the swim events kept since the last drain (M6 A19), oldest first: what W5 turns into rings, once a
    /// presented frame. Allocates nothing.
    pub fn drain_swim_events(&mut self) -> std::vec::Drain<'_, SwimEvent> {
        self.swim_events.drain()
    }

    /// Hands the water what its swimmers did since the last presented frame (M6 W5): each swim event drained, as a
    /// mark on the surface over where it happened (an event over no water marks none), as old as the steps since
    /// its tick, then each fighter swimming at the surface followed for its wake, where it draws `alpha` of the way
    /// between its steps, on the surface over it, and each on its feet followed as a wader (M6 H6b) where its feet
    /// draw, under the surface over them at its last step. Presentation only: what's drained is presentation's own.
    /// Allocates nothing.
    pub(crate) fn mark_water(&mut self, scene: &mut Scene, alpha: f32) {
        let latest = self.followed_tick().unwrap_or(0);
        scene.count_swim_events_dropped(self.swim_events.dropped());
        for event in self.swim_events.drain() {
            let Some(surface) = event.surface else { continue };
            let mark = match event.kind {
                SwimEventKind::Enter => WaterMark::Enter,
                SwimEventKind::Leave => WaterMark::Leave,
                SwimEventKind::Dive => WaterMark::Dive,
                SwimEventKind::Surface => WaterMark::Surface,
                SwimEventKind::Stroke => WaterMark::Stroke,
            };
            let age = (latest.saturating_sub(event.tick) as f64 / f64::from(TICK_HZ)) as f32;
            scene.mark_water(mark, Vec3::new(event.at.x, surface, event.at.z), age);
        }
        for place in 0..self.fighters.len() {
            // Every fighter is followed by its drawn entity (M6 H6b): afloat while it swims or dives, otherwise on
            // its feet, in the water or out of it (its legs' rings, its wake, its splash stepping or landing in).
            let Some((follow, at)) = self.water_follow(place, alpha, |feet| scene.wading_surface(feet))
            else {
                continue;
            };
            let id = self.fighters[place].entity.to_bits();
            match follow {
                WaterFollow::Swimmer(surface) => {
                    scene.follow_afloat(id);
                    let Some(swimmer) = self.actor_of(place) else { continue };
                    scene.follow_swimmer(u64::from(swimmer.raw()), Vec3::new(at.x, surface, at.z));
                }
                WaterFollow::Afloat => scene.follow_afloat(id),
                WaterFollow::Wader(surface) => scene.follow_wader(id, at, surface),
            }
        }
    }

    /// How the water follows the fighter at `place`, and where, if it has an actor. One a timeline stages is on its
    /// feet where it's staged, in the water `surface_over` says is there, whatever its actor stands in.
    fn water_follow(
        &self,
        place: usize,
        alpha: f32,
        surface_over: impl Fn(Vec3) -> Option<f32>,
    ) -> Option<(WaterFollow, Vec3)> {
        let (seen, fighter) = (self.seen[place]?, &self.fighters[place]);
        if let Some(placed) = fighter.staged {
            return Some((WaterFollow::Wader(surface_over(placed.position)), placed.position));
        }
        let follow = WaterFollow::of(seen.controller.state.traversal, fighter.surface);
        Some((follow, fighter.root.position(alpha)))
    }

    /// Keeps a stroke `fighter`'s pose passed this frame, drawn at `at` (M6 A19), under the surface its body was
    /// last followed in.
    pub(crate) fn stroke(&mut self, fighter: usize, at: Vec3) {
        if let Some(actor) = self.actor_of(fighter) {
            let surface = self.fighters[fighter].surface;
            let tick = self.followed_tick().unwrap_or(0);
            self.swim_events.push(SwimEvent { kind: SwimEventKind::Stroke, actor, at, surface, tick });
        }
    }

    /// Reads the renderer's clock for this frame (M6 A19), at its head, before anything poses or presents a
    /// fighter: the scene's `WorldClock` in `world` presented at the frame's own `alpha` (not the fighters', which a
    /// timeline holds at 1), which is `FramePacket::time_seconds`, in seconds wrapped to `SHADER_TIME_PERIOD` as the
    /// shaders read it; 0 with no clock. Every [`Self::drawn`] this frame samples the waves at it.
    pub(crate) fn read_wave_clock(&mut self, world: &World, alpha: f32) {
        self.wave_seconds = world
            .get_resource::<WorldClock>()
            .map_or(0.0, |clock| shader_time(clock.0.presented_ticks(alpha) / f64::from(TICK_HZ)));
    }

    /// Sets the waves a swimmer at the surface bobs on (M6 A19): what [`Self::follow_water`] hands it, or a test's.
    pub fn set_waves(&mut self, waves: Box<dyn WaveHeight + Send + Sync>) {
        self.waves = waves;
        self.water = None;
    }

    /// Bobs a swimmer on the stage's water (M6 H1a): `twin`'s copy, handed to [`Self::set_waves`] only when the
    /// zone's water changed since the last ([`WaterTwin::same_bodies`]); every frame's share and tier reach the copy
    /// through the state it shares with the stage's.
    pub fn follow_water(&mut self, twin: &WaterTwin) {
        if self.water.as_ref().is_some_and(|held| held.same_bodies(twin)) {
            return;
        }
        self.set_waves(Box::new(twin.clone()));
        self.water = Some(twin.clone());
    }

    /// Where `fighter` draws, `alpha` of the way between its last two steps: a swimmer at the surface on the
    /// water's waves ([`swim::bob`], M6 A19), which flat water leaves where its body is. The waves are sampled on
    /// the renderer's own clock, as this frame read it at its head ([`Self::read_wave_clock`]): the scene's
    /// `WorldClock` presented at `alpha`, which is `FramePacket::time_seconds`, wrapped as the shaders wrap it. So
    /// H1a's twin runs on the clock its GPU waves do, and slow motion and a cinematic's time scale slow the bob with
    /// the water, as they slow the wind.
    pub(crate) fn drawn(&self, fighter: usize, alpha: f32) -> Mat4 {
        let mut root = self.fighters[fighter].root.transform(alpha);
        if let Some(placed) = self.fighters[fighter].staged {
            root = Mat4::from_rotation_translation(Quat::from_rotation_y(placed.yaw), placed.position);
        } else if let Some(view) = &self.seen[fighter] {
            let at = root.w_axis.truncate();
            let bob = swim::bob(self.waves.as_ref(), view.controller.state.traversal, at, self.wave_seconds);
            if bob != 0.0 {
                root.w_axis.y += bob;
            }
        }
        let scale = self.fighters[fighter].sizes.scale;
        if fighter == 0 { root } else { root * Mat4::from_scale(Vec3::splat(scale)) }
    }

    /// The entities that draw each fighter's own blade, the player first, which has none here.
    pub(crate) fn blades(&self) -> impl Iterator<Item = Option<Entity>> + '_ {
        self.fighters.iter().map(|fighter| fighter.blade.map(|(blade, _)| blade))
    }

    /// The joint that holds `fighter`'s blade, if it has one here.
    pub(crate) fn blade_hand(&self, fighter: usize) -> Option<usize> {
        self.fighters[fighter].blade.map(|(_, grip)| grip.hand)
    }

    /// A new version of the kind of enemy at `kind`: the joint that holds its blade, and where that is in its
    /// held pose.
    pub(crate) fn follow_new_kind(&mut self, kind: usize, grip: Option<enemy::Grip>) {
        let Some(grip) = grip else { return };
        for fighter in self.fighters.iter_mut().filter(|fighter| fighter.kind == FighterKind::Enemy(kind)) {
            if let Some((_, held)) = &mut fighter.blade {
                *held = grip;
            }
        }
    }

    /// What a footstep on `ground`, the scene's, stands on (M6 A6): it, with the kinds its zone names and the terrain's
    /// layers (M6 W13b).
    pub(crate) fn underfoot<'a>(&'a self, ground: &'a Ground) -> Underfoot<'a> {
        Underfoot { ground, surfaces: &self.place.surfaces, layers: self.place.layers.as_deref() }
    }

    /// The actor `fighter` draws, as of the last step: `None` for one no simulation stands.
    pub(crate) fn actor_of(&self, fighter: usize) -> Option<ActorId> {
        self.seen.get(fighter)?.as_ref().map(|seen| seen.id)
    }

    /// Tells `fighter`'s graph to cut, for hot reload's tests of when it hears.
    #[cfg(all(test, feature = "dev"))]
    pub(crate) fn cut_next(&mut self, fighter: usize) {
        self.fighters[fighter].signals.cut = true;
    }

    /// Whether `fighter`'s graph has yet to hear of a cut.
    #[cfg(all(test, feature = "dev"))]
    pub(crate) fn has_cut_waiting(&self, fighter: usize) -> bool {
        self.fighters[fighter].signals.cut
    }

    /// Where `fighter`'s pose has the hand that holds its blade, in its model space: from a pose that
    /// moves, each frame. [`Self::present`] draws the blade there.
    pub(crate) fn hold_blade(&mut self, fighter: usize, blade_in_model: Mat4) {
        if let Some((_, grip)) = &mut self.fighters[fighter].blade {
            grip.at = blade_in_model;
        }
    }

    /// The key of the name of the foe the HUD shows, in the game's words, as its kind of enemy names it
    /// (M4 X2): a boss's is its bar's. Nobody's while it shows none, or one on a set no kind stood by has,
    /// such as a scenario of code's, rather than another kind's name.
    pub(crate) fn foe_name(&self) -> Option<&str> {
        let set = self.seen[self.place_of(self.shown?)?]?.moves.set?;
        self.kinds.iter().find(|kind| kind.set == set).map(|kind| kind.name.as_str())
    }

    /// The player's current and maximum health, from the same step as the HUD.
    pub(crate) fn player_health(&self) -> Option<(u32, u32)> {
        let fighter = &self.player_seen()?.fighter;
        Some((fighter.health(), fighter.max_health()))
    }

    /// What the HUD shows of the fighters, once a fight has stepped: the foe the player has whole, and of
    /// the others standing against it, as many bars as it has room for, in their places' order.
    pub(crate) fn hud_values(&self) -> Option<HudValues> {
        let player = self.seen[0].as_ref()?;
        let shown = self.shown.and_then(|shown| self.place_of(shown));
        let enemy =
            shown.and_then(|shown| self.seen[shown].as_ref()).map(|enemy| fighter_values(enemy, false));
        let mut others = OtherFoes::default();
        let side = player.fighter.faction();
        for (place, view) in self.seen.iter().enumerate().skip(1) {
            let Some(view) = view.as_ref().filter(|view| stands_against(view, side)) else { continue };
            if Some(place) != shown {
                others.push(fighter_values(view, false).hp);
            }
        }
        let boss = self.boss.filter(|_| enemy.is_some());
        Some(HudValues {
            player: fighter_values(player, true),
            enemy,
            boss,
            others,
            skill: SkillValues::default(),
            ultimate: ultimate_values(player, self.ultimate_cost),
            party: self.party,
        })
    }

    /// How long the fight's gone on, for a HUD with no clock of its own.
    pub(crate) fn fight_time(&self) -> Duration {
        let tick = self.followed_run.map_or(0, |(_, tick)| tick);
        sapphire_time::duration_of_ticks(tick)
    }

    /// The camera director, if it's on: what a fight's shakes go to.
    pub fn director(&mut self) -> Option<&mut CameraDirector> {
        self.camera.as_mut().map(|camera| &mut camera.director)
    }

    /// The director, if it's on, what the last step said of each fighter, the player first, the kinds of enemy that
    /// draw them, and what the zone's ground and props are made of: what a fight's cues read together.
    pub(crate) fn cue_stage(
        &mut self,
    ) -> (Option<&mut CameraDirector>, &[Option<ActorView>], &[StagedKind], &SurfaceMap) {
        let director = self.camera.as_mut().map(|camera| &mut camera.director);
        (director, &self.seen, &self.kinds, &self.place.surfaces)
    }

    /// Selects the meaning of the lock-on action before following a run.
    pub(crate) fn set_lock_on_level(&mut self, level: bool) {
        if self.lock_on_level != level {
            self.lock_on_level = level;
            self.set_lock_on(false);
        }
    }

    /// Holds the line from the player to whoever the soft lock has, or lets go: the director's own rig,
    /// which blends in and out over its own half-life.
    pub(crate) fn set_lock_on(&mut self, on: bool) {
        self.locked_on = on;
        if let Some(camera) = &mut self.camera {
            camera.director.set_rig(Rig::LockOn, on);
        }
    }

    /// Gives each hit the latest step's `cues` say landed to whoever it landed on, once and in the order they applied
    /// (M6 A8): `attacker` says where each attacker stands. A hit that breaks poise or defeats publishes its attack's
    /// cue and then an outcome cue with the same hit, and only the first says it landed
    /// ([`sapphire_gameplay::About::landed`]). One pass over the cues, however many stand here.
    fn hear_hits(
        &mut self,
        cues: impl Iterator<Item = CueEvent>,
        attacker: impl Fn(ActorId) -> Option<Vec3>,
    ) {
        for cue in cues {
            let CueFrom::Actor(by) = cue.from else { continue };
            let Some(hit) = cue.about.landed() else { continue };
            let Some(place) = self.place_of(hit.target) else { continue };
            let Some(target) = &self.seen[place] else { continue };
            self.fighters[place].signals.hear(&hit, attacker(by), target, self.held);
        }
        for (fighter, seen) in self.fighters.iter_mut().zip(&self.seen) {
            if let Some(actor) = seen {
                fighter.signals.end_step(actor);
            }
        }
    }

    /// Takes the fixed step's roots from `simulation`, after each of its steps and [`Self::next_change`]'s.
    /// `cast` is the scenario's, the player first. Another run is a new fight, which stands where it stands
    /// with the camera cut to it, rather than sliding back across the square; the stage's first stands where
    /// it starts. A fighter a teleport put somewhere stands there too, its graph cut, and the camera cuts if
    /// that's the player. Returns whether someone else came in for the player, and for the foe it has.
    pub(crate) fn follow(&mut self, simulation: &Simulation, cast: &[ActorId]) -> [bool; 2] {
        self.fighting = true;
        self.bind_free_warriors(simulation, cast);
        let mut came_in = [false; 2];
        let mut player_teleported = false;
        let (run, tick) = (simulation.run(), simulation.tick());
        let started_over = self.followed_run.is_some_and(|(followed, _)| followed != run);
        let first = self.followed_run.is_none();
        // The stage's first run or another's place taken, and nobody's turned yet.
        let starts = (started_over || first) && tick == 0;
        // The latest step's cues, heard once: following again with no step between hears nothing new.
        let stepped = self.followed_run != Some((run, tick));
        self.followed_run = Some((run, tick));
        if started_over {
            self.set_lock_on(false);
            // A new run's events start a list of their own: nothing from the last run's water is drawn in this one.
            self.swim_events.clear();
        }
        let water = simulation.zone().map_or(&[][..], SimZone::water);
        // As in the controller, a bed or ceiling between the feet and a higher surface rules it out.
        let rays = std::cell::Cell::new(0);
        let volumes = WaterVolumes::over(water, SceneryFloor::new(simulation.physics(), &rays));
        let surface_at = |at: Vec3| volumes.at(at.x, at.y, at.z).map(|w| w.surface_y);
        for (place, fighter) in self.fighters.iter_mut().enumerate() {
            // A cast names a party by its first member: the player is whoever's on the field.
            let id = match place {
                0 => cast.first().map(|player| simulation.party().on_field(*player)),
                _ => self.seen[place].map(|seen| seen.id),
            };
            let actor = id.and_then(|id| simulation.actor(id));
            // Someone else came in: what's drawn starts on them, with no blend from who left.
            let swapped = self.seen[place].zip(actor).is_some_and(|(seen, actor)| seen.id != actor.id);
            // Put somewhere by a teleport: what's drawn stands there, rather than sweeping across. So does someone
            // who came in on that very step for the one it moved.
            let teleported = self.seen[place].zip(actor).is_some_and(|(seen, actor)| {
                let now = if seen.id == actor.id { Some(actor) } else { simulation.actor(seen.id) };
                now.is_some_and(|now| now.teleports != seen.teleports)
            });
            if place == 0 {
                came_in[0] = swapped;
                player_teleported = teleported;
            }
            // Into the water, out of it, under it and back up (M6 A19), as the steps between the frames left it.
            let was = self.seen[place]
                .filter(|_| !swapped && !started_over)
                .map(|seen| seen.controller.state.traversal);
            let surface = actor.and_then(|actor| surface_at(actor.position));
            fighter.surface = surface;
            if let (Some(was), Some(actor)) = (was, actor)
                && let Some(kind) = SwimEventKind::of_change(was, actor.controller.state.traversal)
            {
                self.swim_events.push(SwimEvent { kind, actor: actor.id, at: actor.position, surface, tick });
            }
            self.seen[place] = actor;
            let Some(actor) = actor else { continue };
            let signals = &mut fighter.signals;
            if started_over || swapped || teleported {
                *signals = FighterSignals { cut: true, ..Default::default() };
            }
            if !actor.fighter.is_defeated() {
                signals.defeat = None;
            } else if let Some(movement) = combat_input(&actor, 0.0)
                && signals.defeat.is_none()
                && actor
                    .moves
                    .set
                    .and_then(|set| simulation.move_library().current(set))
                    .and_then(|set| set.fighter())
                    .and_then(|fighter| fighter.reactions.defeat())
                    == Some(movement.name)
            {
                signals.defeat = Some(Defeat {
                    movement,
                    started: time_ticks(actor.clock_now) - movement.position,
                    presented: false,
                });
            }
            if stepped && !started_over {
                signals.locomotion.observe(&actor);
            }
            signals.powered = if place == 0 { None } else { powered_move(simulation, &actor) };
            // A stage's first run too: its save may start it far from the spawner the stage stood on.
            if first || started_over || teleported {
                fighter.root = Root::standing(actor.position, actor.yaw);
            } else {
                fighter.root.advance(actor.position, actor.yaw);
            }
        }
        // Once everyone here is who they are now, with nothing left of the last run's or a teleport's.
        if stepped {
            self.hear_hits(simulation.cues(), |id| simulation.actor(id).map(|attacker| attacker.position));
        }
        // Whoever's on the field now, by their set as it stands: a swap or a tuned set changes it.
        self.ultimate_cost = self.seen[0]
            .and_then(|player| simulation.move_library().current(player.moves.set?))
            .and_then(|set| set.find(ULTIMATE))
            .map_or(0, |(_, ultimate)| ultimate.cost());
        if let Some(camera) = &mut self.camera {
            let faces = self.seen[0].filter(|_| starts).map(|player| player.yaw);
            let turned = faces.is_some_and(|yaw| camera.start_facing(yaw));
            if started_over || turned {
                camera.start_over();
            } else if player_teleported {
                camera.director.cut();
            }
        }
        self.follow_encounters(simulation, cast);
        let shown = self.foe_to_show(started_over);
        came_in[1] = self.shown.zip(shown).is_some_and(|(was, is)| was != is);
        self.shown = shown;
        self.boss = shown.and_then(|shown| boss_bar(simulation, shown));
        self.party = party_values(simulation);
        if stepped {
            let controls = self.seen[0].map(|player| player.controls);
            if self.lock_on_level {
                self.set_lock_on(controls.is_some_and(|c| c.current.buttons.contains(Buttons::LOCK_ON)));
            } else if controls.is_some_and(|c| c.pressed().contains(Buttons::LOCK_ON)) {
                self.set_lock_on(!self.locked_on);
            }
        }
        came_in
    }

    /// Who the HUD shows and the character looks at: who the soft lock has; while it has nobody, the same
    /// one as long as they stand, unless it's `anew`; then the first who stands against the player; and with
    /// nobody left, the last one, whose bar has run out.
    fn foe_to_show(&self, anew: bool) -> Option<ActorId> {
        let player = self.seen[0]?;
        let side = player.fighter.faction();
        let view = |id| self.place_of(id).and_then(|place| self.seen[place]);
        let last = self.shown.filter(|_| !anew).filter(|shown| view(*shown).is_some());
        let foes = || self.seen.iter().skip(1).flatten();
        player
            .soft_lock
            .target()
            .filter(|target| view(*target).is_some())
            .or_else(|| last.filter(|shown| view(*shown).is_some_and(|view| stands_against(&view, side))))
            .or_else(|| foes().find(|foe| stands_against(foe, side)).map(|foe| foe.id))
            .or(last)
            .or_else(|| foes().next().map(|foe| foe.id))
    }

    /// Takes `layers` as the layers its footsteps hear the terrain's kinds by (M6 W14c: the stage's, as a live
    /// terrain push left them, `Scene::follow_terrain_push`). The scene's ground takes the push too (M6 W14d). Gives
    /// back the layers it held, so a caller
    /// can hand them to the stage unshared and lay a push in place.
    #[cfg(feature = "dev")]
    pub fn take_ground_layers(&mut self, layers: Option<Arc<GroundLayers>>) -> Option<Arc<GroundLayers>> {
        std::mem::replace(&mut self.place.layers, layers)
    }

    /// What it knows of the place it's in.
    #[cfg(all(test, feature = "dev"))]
    pub(crate) fn place_mut(&mut self) -> &mut ArenaPlace {
        &mut self.place
    }

    /// Whether the ground has been offered the stage's live terrain since its fighters came to stand there.
    #[cfg(feature = "dev")]
    pub(crate) fn ground_took_live(&self) -> bool {
        self.place.took_live
    }

    /// The ground is offered the stage's live terrain: taken or refused, it isn't offered that again.
    #[cfg(feature = "dev")]
    pub(crate) fn offer_live_ground(&mut self) {
        self.place.took_live = true;
    }

    /// Stands the fighters where `simulation` has them after a zone entry, the camera cut there (M3 W4): as a new fight
    /// does, though the tick goes on. Whoever didn't come has left the roster first ([`Self::next_change`]), so
    /// everyone here is drawn where they stand.
    pub(crate) fn arrive(
        &mut self,
        simulation: &Simulation,
        cast: &[ActorId],
        surfaces: SurfaceMap,
        layers: Option<Arc<GroundLayers>>,
    ) {
        self.swim_events.clear();
        let mut spawns = self.place.spawns.clone();
        self.followed_run = Some((simulation.run(), simulation.tick()));
        for (place, fighter) in self.fighters.iter_mut().enumerate() {
            let id = match place {
                0 => cast.first().map(|player| simulation.party().on_field(*player)),
                _ => self.seen[place].map(|seen| seen.id),
            };
            let actor = id.and_then(|id| simulation.actor(id));
            self.seen[place] = actor;
            fighter.surface = None;
            fighter.signals = FighterSignals { cut: true, ..Default::default() };
            let Some(actor) = actor else { continue };
            fighter.root = Root::standing(actor.position, actor.yaw);
            let spawn =
                SpawnPoint { position: actor.position.to_array(), yaw_degrees: actor.yaw.to_degrees() };
            match place {
                0 => spawns.player = spawn,
                1 => spawns.enemy = spawn,
                _ => {}
            }
        }
        self.place = ArenaPlace { surfaces, layers, ..ArenaPlace::at(spawns) };
        self.follow_encounters(simulation, cast);
        self.shown = None;
        if let Some(camera) = &mut self.camera {
            camera.spawn_yaw = self.place.spawns.player.yaw();
            camera.start_over();
        }
    }

    /// Who the framing rigs frame: who the player's soft lock has, while they stand. A player with no soft
    /// lock frames the first who stands against it, and before a fight, the first warrior there.
    fn framed(&self) -> Option<usize> {
        let Some(player) = self.seen[0].as_ref() else {
            return (self.fighters.len() > 1).then_some(1);
        };
        let side = player.fighter.faction();
        let stands = |place: &usize| self.seen[*place].is_some_and(|view| stands_against(&view, side));
        if player.soft_lock.is_on() {
            return self.place_of(player.soft_lock.target()?).filter(stands);
        }
        (1..self.fighters.len()).find(stands)
    }

    /// What the director keeps in the shot besides who it frames: the foes standing nearest the player
    /// across the ground, the nearest first.
    fn bystanders(&self, framed: Option<usize>, alpha: f32) -> [Option<Subject>; MAX_BYSTANDERS] {
        let mut nearest = [None; MAX_BYSTANDERS];
        let Some(side) = self.seen[0].as_ref().map(|player| player.fighter.faction()) else { return nearest };
        let feet = self.fighters[0].root.position(alpha);
        let mut distances = [f32::INFINITY; MAX_BYSTANDERS];
        for place in 1..self.fighters.len() {
            if Some(place) == framed || !self.seen[place].is_some_and(|view| stands_against(&view, side)) {
                continue;
            }
            let at = self.fighters[place].root.position(alpha);
            let mut subject = warrior_subject(self.fighters[place].sizes, at);
            let mut distance = (at - feet).with_y(0.0).length_squared();
            for (kept, far) in nearest.iter_mut().zip(&mut distances) {
                if distance < *far {
                    let was = kept.replace(subject);
                    std::mem::swap(far, &mut distance);
                    match was {
                        Some(was) => subject = was,
                        None => break,
                    }
                }
            }
        }
        nearest
    }

    /// What the frame's clock and input give the director, if it's on: real seconds, unscaled, and the
    /// look and zoom `sapphire_controls` gives. They wait for its next frame. Says whether it took them.
    pub(crate) fn drive_camera(&mut self, dt: f32, look: Vec2, zoom: f32) -> bool {
        let Some(camera) = &mut self.camera else { return false };
        camera.dt += dt;
        camera.look += look;
        camera.zoom += zoom;
        true
    }

    /// The director, if it frames this stage: a timeline's shots go to it.
    pub(crate) fn director_mut(&mut self) -> Option<&mut CameraDirector> {
        self.camera.as_mut().map(|camera| &mut camera.director)
    }

    /// Whether the director frames this stage.
    #[cfg(feature = "dev")]
    pub(crate) fn has_director(&self) -> bool {
        self.camera.is_some()
    }

    /// Gives the director new tuning, whose goals its view eases to (M2 T2). Refuses with no director on
    /// the stage, or tuning it won't take, keeping what it has either way. Shake IDs resolved from the old
    /// tuning are resolved again by [`FightShow::set_camera_tuning`](crate::fight::FightShow::set_camera_tuning),
    /// which holds the cues' dispatcher beside this.
    #[cfg(feature = "dev")]
    pub(crate) fn set_camera_tuning(&mut self, tuning: CameraTuning) -> Result<(), String> {
        let Some(camera) = &mut self.camera else {
            return Err("this shot has no camera director: `--arena-shot director` has one".to_owned());
        };
        camera.director.set_tuning(tuning).map_err(|error| error.to_string())
    }

    /// Which way the director looks across the ground, if it's on, for the next tick's stick.
    pub(crate) fn heading(&self) -> Option<f32> {
        self.camera.as_ref().map(|camera| camera.director.heading())
    }

    /// [`Self::present`] in a world with no stage to list anyone, everyone where their last two steps have them.
    #[cfg(test)]
    pub(crate) fn present_alone(&mut self, world: &mut World, alpha: f32, aspect: Option<f32>) {
        for index in 0..self.fighter_count() {
            let root = self.drawn(index, alpha);
            world.entity_mut(self.entity(index)).insert(RenderTransform(root));
            self.fighters[index].hold_blade_at(world, root);
        }
        world.resource_scope(|world, on: Mut<'_, AloneOn>| self.aim(world, &on.0, alpha, aspect));
    }

    /// Draws the fighters where `frame` has them, and aims the camera `alpha` of the way between the last two steps
    /// with `ground` round it: at the head of a packet, as the turntable poses its own entity in `Extract`. Not a
    /// system, which would cost an allocation a frame (see [`sapphire_stage::scene`]). With no `aspect` nothing draws,
    /// so the director waits.
    pub(crate) fn present(
        &mut self,
        (world, frame, ground): (&mut World, Option<&Finished>, &Ground),
        alpha: f32,
        aspect: Option<f32>,
    ) {
        for fighter in &self.fighters {
            if let Some(root) = frame.and_then(|frame| frame.draw_at_root(world, fighter.entity)) {
                fighter.hold_blade_at(world, root);
            }
        }
        self.aim(world, ground, alpha, aspect);
    }

    /// Aims the camera at the fighters, `alpha` of the way between their last two steps, with `ground` round it.
    fn aim(&mut self, world: &mut World, ground: &Ground, alpha: f32, aspect: Option<f32>) {
        let feet = self.fighters[0].root.position(alpha);
        // Floors stay whole by where they're drawn, which a timeline may lift off where the simulation has them.
        let drawn_at = self.drawn(0, alpha).w_axis.y;
        let mut view = world.resource_mut::<OrbitCamera>();
        view.follow_feet(Some(drawn_at));
        if self.follows {
            view.set_target(follow_target(feet));
        }
        let framed = self.framed();
        let target = framed.map(|place| {
            warrior_subject(self.fighters[place].sizes, self.fighters[place].root.position(alpha))
        });
        let bystanders = self.bystanders(framed, alpha);
        let player_yaw = self.fighters[0].root.yaw(alpha);
        let state = self.seen[0].as_ref().map(|player| &player.controller.state);
        let mode = state.map_or(TraversalMode::None, |state| state.traversal);
        let face = state.and_then(|state| state.climb).filter(|_| mode == TraversalMode::Climbing);
        if let Some(camera) = &mut self.camera {
            // Input accumulates between presentations. A skipped surface frame still ends that
            // interval, or a held stick can apply seconds of motion on the first frame back.
            let Some(aspect) = aspect else {
                camera.discard_input();
                return;
            };
            // A traversal mode's rig takes the view while it lasts, from the framing rigs.
            let traversing = traversal_rig(mode);
            camera.director.set_diving(mode == TraversalMode::Diving);
            for rig in TRAVERSAL_RIGS {
                camera.director.set_rig(rig, traversing == Some(rig));
            }
            camera.director.set_rig(Rig::Combat, traversing.is_none());
            camera.director.set_rig(Rig::LockOn, traversing.is_none() && self.locked_on);
            let profile = profile();
            let radius = profile.radius;
            let frame = CameraFrame {
                dt: std::mem::take(&mut camera.dt),
                behind: crate::cues::behind_latest(alpha),
                player: Some(Subject { position: feet, height: profile.height, radius }),
                player_yaw,
                target,
                bystanders,
                look: std::mem::take(&mut camera.look),
                zoom: std::mem::take(&mut camera.zoom),
                aspect,
                face: face.map(|hold| hold.normal),
            };
            let pose = camera.director.update(&frame, ground);
            let mut view = world.resource_mut::<OrbitCamera>();
            view.set_pose(pose.eye, pose.rotation, pose.fov_y);
            view.set_shake(Vec3::ZERO, Vec3::ZERO);
        }
    }

    /// The collider view's share of the arena (`combat.view_colliders`, which `--debug-draw colliders`
    /// turns on): the spawn points, and `ground`'s colliders until a fight's own view draws those
    /// ([`crate::combat::Combat::draw_views`]), so the view works with no fight and draws nothing twice.
    pub(crate) fn draw_colliders(&self, ground: &Ground, canvas: &mut impl Canvas) {
        self.place.draw((!self.fighting).then_some(ground), canvas);
    }
}

/// What [`ArenaActors::present_alone`]'s world, with no scene, has for a ground.
#[cfg(test)]
#[derive(Resource)]
pub(crate) struct AloneOn(pub(crate) Ground);

#[cfg(test)]
mod framing;

#[cfg(test)]
mod tests {
    use sapphire_colliders::{ColliderDocument, ColliderEntry, ColliderSet, ColliderShape};
    use sapphire_gameplay::replay::{SCENARIOS, find_scenario};
    use sapphire_gameplay::{About, Stick};
    use sapphire_stage::lookdev::{PLANTINGS, Plant};

    use super::*;
    use crate::combat_views::{CombatViews, NoVisiblePose};

    /// Each traversal mode turns on a rig of its own (M6 A20), every one of which the arena turns off when its mode
    /// ends, and no mode turns on a framing rig.
    #[test]
    fn each_traversal_mode_has_a_rig_of_its_own() {
        let modes = [TraversalMode::Climbing, TraversalMode::Gliding, TraversalMode::Swimming];
        let rigs: Vec<Rig> = modes.into_iter().filter_map(traversal_rig).collect();
        assert_eq!(rigs, TRAVERSAL_RIGS, "one rig a mode, in the list the arena sets");
        assert_eq!(traversal_rig(TraversalMode::None), None);
        assert_eq!(traversal_rig(TraversalMode::Diving), Some(Rig::Swim), "a dive keeps the swim's rig");
    }

    /// Climbing sets a yaw to its face's own, whole turns from what it was. Someone who ran on at three quarters of a
    /// turn and grabs the face ahead already looks its way, so they're drawn still, not once round between the steps;
    /// and a corner past south is drawn as the small turn it is.
    #[test]
    fn a_yaw_whole_turns_away_is_drawn_the_short_way() {
        use std::f32::consts::PI;
        let ahead = |root: &Root, alpha: f32| root.transform(alpha).transform_vector3(Vec3::Z);
        let turned = |from: f32, to: f32| {
            let mut root = Root::standing(Vec3::ZERO, from);
            root.advance(Vec3::ZERO, to);
            root
        };
        let grab = turned(1.5 * PI, -0.5 * PI);
        let corner = turned(PI - 0.03, 0.03 - PI);
        for alpha in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let way = ahead(&grab, alpha);
            assert!(way.abs_diff_eq(Vec3::NEG_X, 1e-5), "the grab at {alpha}: {way}");
            let way = ahead(&corner, alpha);
            assert!(way.z < -0.999, "the corner at {alpha}: {way}");
        }
    }

    /// `course-swim` played headless on the runner's scenarios, the course's zone built by code (M6 A19).
    fn course_swim() -> sapphire_gameplay::replay::Player {
        use sapphire_gameplay::replay::{Player, Replay, Scenario};
        use sapphire_script::scenarios::ALL;
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/course-swim.sreplay");
        let bytes = std::fs::read(path).expect("committed");
        let scenarios: Vec<Scenario> = ALL
            .iter()
            .map(|scenario| Scenario { zones: sapphire_synthetic_zone::ZONES, ..*scenario })
            .collect();
        Player::new(Replay::decode(&bytes).expect("reads"), &scenarios).expect("starts")
    }

    /// The water follows a fighter where a timeline stages it, on its feet, not where its actor stands, and follows
    /// its actor again once it's let go.
    #[test]
    fn the_water_follows_a_fighter_where_a_timeline_stages_it() {
        let (mut actors, _, mut sim, cast) = fight();
        step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);
        let stands = sim.actor(cast[0]).expect("alive").position;
        // A pond well away from the fight.
        let pond = Vec3::new(40.0, -0.4, 0.0);
        let surface_over = |feet: Vec3| (feet.distance(pond) < 5.0).then_some(0.0);
        assert_eq!(actors.water_follow(0, 1.0, surface_over), Some((WaterFollow::Wader(None), stands)));
        actors.stage_at(0, Some(sapphire_sequencer::Placed { position: pond, yaw: 0.0 }), 1.0);
        assert_eq!(actors.water_follow(0, 1.0, surface_over), Some((WaterFollow::Wader(Some(0.0)), pond)));
        actors.stage_at(0, None, 1.0);
        assert_eq!(actors.water_follow(0, 1.0, surface_over), Some((WaterFollow::Wader(None), stands)));
    }

    /// Where a timeline puts a fighter as it begins, ends or cuts is a cut of its graph if it's elsewhere, and none if it's
    /// where they stand, or as far as they'd run in a frame.
    #[test]
    fn a_fighter_who_is_staged_elsewhere_cuts() {
        let (mut actors, _, mut sim, cast) = fight();
        step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);
        let cuts = |actors: &mut ArenaActors, staged: Option<(Vec3, f32)>| {
            actors.graph_input(0, 1.0).expect("a fight");
            let placed = staged.map(|(position, yaw)| sapphire_sequencer::Placed { position, yaw });
            actors.stage_at(0, placed, 1.0);
            actors.graph_input(0, 1.0).expect("a fight").cut
        };
        let (_, turn, at) = actors.drawn(0, 1.0).to_scale_rotation_translation();
        let yaw = turn.to_euler(sapphire_math::EulerRot::YXZ).0;
        assert!(!cuts(&mut actors, Some((at, yaw))), "it begins where they stand");
        assert!(!cuts(&mut actors, Some((at + Vec3::X * 0.7, yaw + 0.3))), "they run, in a slow frame");
        assert!(cuts(&mut actors, Some((at + Vec3::X * 3.0, yaw))), "it jumps");
        assert!(!cuts(&mut actors, Some((at + Vec3::X * 3.0, yaw))), "once");
        assert!(cuts(&mut actors, Some((at + Vec3::X * 3.0, yaw + 2.0))), "they face elsewhere at once");
        assert!(cuts(&mut actors, None), "it ends, and they're where the fight has them");
    }

    #[test]
    fn an_overhead_channel_takes_no_wake_from_a_fighter_below_its_bed() {
        use sapphire_gameplay::{ActorSpawn, SimConfig, TickActions, ZoneCast};
        use sapphire_zone::{Zone, ZoneDocument, ZoneGeometry};

        let geometry = ColliderDocument::from_ron(
            r#"(type: "sapphire::colliders::ColliderDocument",version:1,data:(colliders:[
            (name:"floor",shape:Box(half_extents:(12.,0.5,12.)),position:(0.,-0.5,0.)),
            (name:"channel",shape:Box(half_extents:(12.,0.5,12.)),position:(0.,4.5,0.)),
        ]))"#,
        )
        .unwrap()
        .cook()
        .unwrap()
        .to_cooked()
        .unwrap();
        for lake in [false, true] {
            let lower = if lake {
                r#"(name:"lake",shape:Lake(outline:[(-9.,-9.),(9.,-9.),(9.,9.),(-9.,9.)],height:2.)),"#
            } else {
                ""
            };
            let text = format!(
                r#"(type:"sapphire::zone::ZoneDocument",version:2,data:(
                grid:(cell_size:32.), colliders:Some("6b1ce0a1-7e5e-4d7a-9b6f-5d1c0a1ce6b0"),
                water:[(name:"channel",shape:Lake(outline:[(-8.,-8.),(8.,-8.),(8.,8.),(-8.,8.)],height:8.)),{lower}]))"#
            );
            let geometry_ids =
                ZoneGeometry { reflections: Some(AssetId::from_bytes([0x77; 16])), ..Default::default() };
            let zone =
                ZoneDocument::from_ron(&text).unwrap().cook(geometry_ids).unwrap().to_cooked().unwrap();
            let mut sim = Simulation::new(SimConfig { max_actors: 4, ..Default::default() });
            sim.set_zone(Zone::read(&zone).unwrap(), ZoneCast { moves: &[], controller: None }, |_| {
                Some(geometry.as_slice())
            })
            .unwrap();
            let set = sapphire_gameplay::replay::player_moves().unwrap();
            let profile = set.movement().copied().unwrap_or_default();
            let controller = Some(sim.add_controller_profile(&profile).unwrap());
            let moves = Some(sim.add_move_set(set));
            let player = sim
                .spawn(ActorSpawn {
                    position: Vec3::new(0., 0.7, 0.),
                    moves,
                    controller,
                    ..Default::default()
                })
                .unwrap();
            sim.step(&TickActions::NEUTRAL);
            let (mut actors, mut world) = actors_on(built(), ArenaShot::Director);
            follow_all(&mut actors, &mut world, &sim, &[player]);
            let surface = actors.fighters[0].surface;
            assert_eq!(surface, lake.then_some(2.0));
            if lake {
                let mode = sim.actor(player).unwrap().controller.state.traversal;
                assert_eq!(WaterFollow::of(mode, surface), WaterFollow::Swimmer(2.0));
            }
        }
    }

    #[test]
    fn arrival_faces_the_new_door_and_leaves_the_previous_zones_water_behind() {
        let (mut actors, mut world, _, _) = fight();
        let mut swimmer = course_swim();
        while swimmer.step() {
            follow_all(&mut actors, &mut world, swimmer.simulation(), swimmer.cast());
            if actors.fighters[0].surface.is_some() {
                break;
            }
        }
        assert!(actors.fighters[0].surface.is_some());
        actors.stroke(0, Vec3::ZERO);
        assert!(!actors.swim_events().events().is_empty());

        for yaw in [std::f32::consts::PI, 0.0] {
            let mut dry = Simulation::new(Default::default());
            let player = dry.spawn(sapphire_gameplay::ActorSpawn { yaw, ..Default::default() }).unwrap();
            actors.drive_camera(1.0 / 60.0, Vec2::X, 0.0);
            actors.arrive(&dry, &[player], SurfaceMap::default(), None);
            assert!(actors.fighters.iter().all(|fighter| fighter.surface.is_none()));
            assert!(actors.swim_events().events().is_empty());
            actors.present_alone(&mut world, 1.0, Some(16.0 / 9.0));
            assert!((actors.heading().unwrap() - yaw).cos() > 0.99);
        }
    }

    /// A run from a save's checkpoint starts where the checkpoint is and as it faces, which needn't be as the
    /// zone's own start does: the first run on the stage, and one that takes another's place.
    #[test]
    fn a_run_from_a_checkpoint_opens_behind_the_player_as_they_face() {
        let run = |yaw: f32| {
            let mut sim = Simulation::new(Default::default());
            let player = sim.spawn(sapphire_gameplay::ActorSpawn { yaw, ..Default::default() }).unwrap();
            (sim, player)
        };
        let (mut actors, mut world, ..) = fight();
        for yaw in [0.5 * std::f32::consts::PI, -0.5 * std::f32::consts::PI, std::f32::consts::PI] {
            let (sim, player) = run(yaw);
            actors.follow(&sim, &[player]);
            actors.drive_camera(1.0 / 60.0, Vec2::ZERO, 0.0);
            actors.present_alone(&mut world, 1.0, Some(16.0 / 9.0));
            let heading = actors.heading().unwrap();
            assert!((heading - yaw).cos() > 0.99, "it looks along {heading}, and they face {yaw}");
        }
    }

    /// Swim events last until their reader drains them (M6 A19): over `course-swim`, followed after each step and
    /// drained every second step (a frame of two steps), each change of the swimmer's mode comes out once and in
    /// order, under the surface over her; following again with no step between (a frame of none) adds nothing; and
    /// a run started over (the course again from its first tick) clears what nobody drained.
    #[test]
    fn swim_events_last_until_drained_over_frames_of_two_steps_and_of_none() {
        use SwimEventKind::{Dive, Enter, Leave, Surface};
        let mut player = course_swim();
        let cast = player.cast().to_vec();
        let (mut actors, mut world) = actors_on(built(), ArenaShot::Director);
        let (mut seen, mut steps) = (Vec::new(), 0_u32);
        while player.step() {
            follow_all(&mut actors, &mut world, player.simulation(), &cast);
            steps += 1;
            if steps % 2 == 0 {
                seen.extend(actors.drain_swim_events());
                follow_all(&mut actors, &mut world, player.simulation(), &cast);
                assert!(
                    actors.swim_events().events().is_empty(),
                    "step {steps}: a frame of no step adds none"
                );
            }
        }
        seen.extend(actors.drain_swim_events());
        let kinds: Vec<SwimEventKind> = seen.iter().map(|event| event.kind).collect();
        assert_eq!(kinds, [Enter, Dive, Surface, Leave, Enter], "{seen:?}");
        for event in seen.iter().filter(|event| event.kind != Leave) {
            let surface = event.surface.expect("in the water");
            assert!(surface >= event.at.y, "the surface over her: {event:?}");
        }
        // A stroke nobody drains, then the course again from its first tick: the new run starts with none.
        actors.stroke(0, Vec3::ZERO);
        assert_eq!(actors.swim_events().events().len(), 1);
        let mut again = course_swim();
        assert!(again.step());
        follow_all(&mut actors, &mut world, again.simulation(), &cast);
        assert!(actors.swim_events().events().is_empty(), "a run started over clears the last run's events");
    }

    /// The water follows a fighter over `course-swim` (M6 H6b): on its feet until it enters, at the surface or
    /// afloat while it swims and dives, never as a wader then (the stage would take its swim for a wade), and back
    /// on its feet as it climbs out, with no step between afloat and on its feet that a wader's step in could
    /// mark (the stage starts a body back from afloat afresh, `wakes`' tests); and the walk to the pool is followed
    /// as a wader out of the water.
    #[test]
    fn the_water_follows_a_fighter_afloat_while_it_swims_and_on_its_feet_out_of_it() {
        let mut player = course_swim();
        let cast = player.cast().to_vec();
        let (mut actors, mut world) = actors_on(built(), ArenaShot::Director);
        let mut follows = Vec::new();
        while player.step() {
            follow_all(&mut actors, &mut world, player.simulation(), &cast);
            let Some(seen) = &actors.seen[0] else { continue };
            let follow = WaterFollow::of(seen.controller.state.traversal, actors.fighters[0].surface);
            let afloat =
                matches!(seen.controller.state.traversal, TraversalMode::Swimming | TraversalMode::Diving);
            assert_eq!(afloat, !matches!(follow, WaterFollow::Wader(_)), "{follow:?}");
            follows.push(follow);
        }
        let wader = |follow: &WaterFollow| matches!(follow, WaterFollow::Wader(_));
        let first = follows.iter().position(|follow| !wader(follow)).expect("it swims");
        assert!(first > 0 && wader(&follows[first - 1]), "on its feet before it enters");
        assert!(follows.iter().any(|follow| matches!(follow, WaterFollow::Swimmer(_))));
        assert!(follows.contains(&WaterFollow::Afloat), "it dives");
        // It leaves the water and enters it again (its events: enter, dive, surface, leave, enter).
        let out =
            follows.windows(2).position(|pair| !wader(&pair[0]) && wader(&pair[1])).expect("it climbs out");
        assert!(out > first, "on its feet as it climbs out");
    }

    /// A storm's water over the whole course (M6 H1a): the stage's twin over one body, at a storm's share and every
    /// wave, the water garden's pond's waves as its material authors them.
    fn stormy_water() -> WaterTwin {
        use sapphire_assets::material::{GerstnerWave, Waves};
        let wave = |direction, wavelength, amplitude, steepness| GerstnerWave {
            direction,
            wavelength,
            amplitude,
            steepness,
            speed: None,
        };
        let gerstner = vec![
            wave([1.0, 0.35], 22.0, 0.14, 0.9),
            wave([0.5, 1.0], 19.0, 0.1, 0.9),
            wave([-0.7, 1.0], 17.0, 0.06, 0.8),
            wave([1.0, -0.4], 16.0, 0.04, 0.8),
        ];
        let storm = Waves { gerstner, details: Vec::new() }.set().expect("valid").resolve();
        let shape = sapphire_zone::water::WaterShape::Ocean { height: 0.0 };
        let twin = WaterTwin::new(vec![sapphire_stage::water::TwinBody {
            shape,
            storm,
            coast: None,
            under: sapphire_stage::water::UnderLook::default(),
            frozen: false,
        }]);
        twin.follow(1.0, 4, 4);
        twin
    }

    /// The waves are sampled on the renderer's clock, read once at the frame's head (M6 A19): with the stage's twin of
    /// a storm's waves (M6 H1a), a surface swimmer's drawn root (posing's `place` and her `RenderTransform` alike) is
    /// raised by the twin's height at `shader_time(packet.time_seconds)`, the scene's `WorldClock` presented at the
    /// frame's alpha, and presenting the roots at the fighters' alpha (1, under a timeline) samples the same time.
    #[test]
    fn a_swimmer_bobs_on_the_waves_at_the_renderers_time_for_the_whole_frame() {
        let mut player = course_swim();
        let cast = player.cast().to_vec();
        let (mut actors, mut world) = actors_on(built(), ArenaShot::Director);
        while player.simulation().tick() < 1400 {
            assert!(player.step());
            follow_all(&mut actors, &mut world, player.simulation(), &cast);
        }
        let swimmer = player.simulation().actor(cast[0]).expect("on the course");
        assert_eq!(swimmer.controller.state.traversal, TraversalMode::Swimming);
        let water = stormy_water();
        actors.follow_water(&water);
        world.insert_resource(ArenaShot::Director.camera(swimmer.position));
        world.insert_resource(WorldClock::default());
        for _ in 0..1234 {
            world.resource_mut::<WorldClock>().0.tick();
        }
        let alpha = 0.3;
        // As `Scene::frame_packet` sets `time_seconds`, and as the shaders read it.
        let time_seconds = world.resource::<WorldClock>().0.presented_ticks(alpha) / f64::from(TICK_HZ);
        let seconds = shader_time(time_seconds);
        actors.read_wave_clock(&world, alpha);
        let bob_at = |actors: &ArenaActors, alpha: f32| {
            let root = actors.fighters[0].root.transform(alpha);
            let at = root.w_axis;
            (actors.drawn(0, alpha).w_axis.y - at.y, water.height(at.x, at.z, seconds))
        };
        let (posed, wanted) = bob_at(&actors, alpha);
        assert!(
            wanted.abs() > 1e-3 && (posed - wanted).abs() < 1e-5,
            "posing's place: {posed} against {wanted}"
        );
        actors.drive_camera(1.0 / 60.0, Vec2::ZERO, 0.0);
        actors.present_alone(&mut world, 1.0, Some(16.0 / 9.0));
        let (drawn, wanted) = bob_at(&actors, 1.0);
        assert!(
            (drawn - wanted).abs() < 1e-5,
            "the drawn root, at the fighters' alpha: {drawn} against {wanted}"
        );
        let rendered = world.get::<RenderTransform>(actors.fighters[0].entity).expect("drawn").0;
        assert_eq!(rendered, actors.drawn(0, 1.0), "her RenderTransform is the drawn root");
        // A calmer sea reaches her copy with no new hand: the same bodies, the frame's share.
        water.follow(0.25, 4, 4);
        let (calmer, wanted) = bob_at(&actors, alpha);
        assert!((calmer - wanted).abs() < 1e-5 && (calmer - posed).abs() > 1e-4, "{calmer} against {wanted}");
    }

    /// `course-swim` reaches its checksums with a storm's waves shown (M6 H1a, exit test 11): the swimmer drawn on the
    /// stage's twin at every step, each frame's clock read at its head, and every checksum is the run's with flat
    /// water and as the suite recorded on this architecture (aarch64 here, x86-64 in CI's workspace tests). The proof
    /// is structural before it is measured: `follow_all` reads the simulation by `&Simulation`, so nothing the arena
    /// draws can reach a checksum; the bob is presentation, and moved her.
    #[test]
    fn course_swim_reaches_its_checksums_with_a_storms_waves_shown() {
        use sapphire_gameplay::replay::{ARCHITECTURE, ChecksumFile, checksums_file_name};
        let mut shown = course_swim();
        let mut flat = course_swim();
        let cast = shown.cast().to_vec();
        let (mut actors, mut world) = actors_on(built(), ArenaShot::Director);
        actors.follow_water(&stormy_water());
        world.insert_resource(WorldClock::default());
        let (mut bobbed, mut largest) = (0_u32, 0.0_f32);
        while shown.step() {
            assert!(flat.step());
            follow_all(&mut actors, &mut world, shown.simulation(), &cast);
            world.resource_mut::<WorldClock>().0.tick();
            actors.read_wave_clock(&world, 0.5);
            let at = actors.fighters[0].root.transform(0.5).w_axis.y;
            let bob = actors.drawn(0, 0.5).w_axis.y - at;
            bobbed += u32::from(bob != 0.0);
            largest = largest.max(bob.abs());
        }
        assert!(bobbed > 100 && largest > 0.05, "the storm moved her: {bobbed} frames, {largest} m at most");
        assert!(largest <= 0.14 + 0.1 + 0.06 + 0.04 + 1e-6, "within the waves' amplitude: {largest}");
        let (shown, flat) = (shown.finish(), flat.finish());
        assert_eq!(shown.trail, flat.trail, "no checksum moves");
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays");
        let text = std::fs::read_to_string(path.join(checksums_file_name(ARCHITECTURE)))
            .unwrap_or_else(|error| panic!("{ARCHITECTURE}'s recorded checksums: {error}"));
        let recorded = ChecksumFile::parse(&text).expect("reads");
        let recorded = recorded.get("course-swim").expect("the suite records course-swim");
        assert_eq!(recorded.first_difference(&shown.trail), None, "as recorded on {ARCHITECTURE}");
    }

    #[test]
    fn an_authored_root_follows_the_pose_across_a_fast_clock_step() {
        let mut samples = [RootSample::ZERO; 26];
        for (tick, z, yaw) in [(22, 0.091667, 0.1), (23, 0.095833, 0.2), (24, 0.1, 0.4), (25, 0.19, 0.8)] {
            samples[tick] = RootSample { translation: [0.0, 0.0, z], yaw };
        }
        // A 3× step arrived at elapsed 25. At alpha 2/3 the pose reads tick 24, on the
        // other side of a change in root velocity from the step's last sample.
        let elapsed = 25.0 - (1.0 - 2.0 / 3.0) * 3.0;
        assert_eq!(authored_root_at(&samples, elapsed), (Vec3::Z * 0.1, 0.4));
        let (position, yaw) = authored_root_at(&samples, 24.25);
        assert!(position.abs_diff_eq(Vec3::Z * 0.1225, 1e-6));
        assert!((yaw - 0.5).abs() < 1e-6);
    }
    const DOCUMENT: &str = include_str!("../../../content/arena/square.colliders.ron");

    fn document() -> ColliderDocument {
        ColliderDocument::from_ron(DOCUMENT).expect("the document reads")
    }

    fn entry_at_ground(entry: &ColliderEntry) -> Vec3 {
        Vec3::new(entry.position[0], 0.0, entry.position[2])
    }

    /// The benchmark district stands only where its builder is handed over (M5 B5): a development build's fight
    /// stands the party at the avenue's start in the district, and a game's refuses it, saying who hands the
    /// builder over. Without `--party` it's refused as any party's fight is, having only the one look.
    #[test]
    fn the_district_stands_in_a_development_build_alone() {
        const DISTRICT: &str = "district-encounter";
        let checked = check_scenario_named(DISTRICT, true);
        let place = FightPlace::of(DISTRICT);
        if cfg!(feature = "dev") {
            checked.expect("a development build stands it");
            assert_eq!(place.expect("it stands").zone, Some(("district", "avenue_start")));
        } else {
            let error = checked.expect_err("a game's build has no builder");
            assert!(error.contains("builds no zone `district`"), "{error}");
            assert!(error.contains("hand its builder over"), "{error}");
            let Err(ArenaError::Scenario(error)) = place else { panic!("it can't stand") };
            assert!(error.contains("builds no zone `district`"), "{error}");
        }
        assert!(check_scenario_named(DISTRICT, false).is_err(), "one look for three");
    }

    /// The stage plants its trees, so the town's assembly can't say where they stand: this does. Each
    /// tree on the ground in the arena, or in a planter in it, has a trunk collider at its root, and
    /// each trunk has a tree.
    #[test]
    fn trunks_stand_on_the_stages_trees() {
        let document = document();
        let trunks: Vec<&ColliderEntry> =
            document.colliders.iter().filter(|entry| entry.name.starts_with("tree_")).collect();
        let is_tree = |plant: Plant| {
            matches!(
                plant,
                Plant::GreenTree
                    | Plant::BlossomTree
                    | Plant::AutumnTree
                    | Plant::KitTree
                    | Plant::KitTreeRound
            )
        };
        let in_arena = |at: [f32; 3]| at[0].abs() < 18.6 && (-17.5..20.3).contains(&at[2]);
        let trees: Vec<([f32; 3], Plant)> = PLANTINGS
            .iter()
            .filter(|(plant, at, ..)| is_tree(*plant) && in_arena(*at))
            .map(|&(plant, at, ..)| (at, plant))
            .collect();
        assert!(trees.len() >= 4, "{trees:?}");
        for (at, plant) in &trees {
            let root = Vec3::new(at[0], 0.0, at[2]);
            assert!(
                trunks.iter().any(|trunk| entry_at_ground(trunk).distance(root) < 0.05),
                "the {plant:?} at {at:?} has no trunk",
            );
        }
        for trunk in trunks {
            let root = entry_at_ground(trunk);
            let tree = trees.iter().find(|(at, _)| Vec3::new(at[0], 0.0, at[2]).distance(root) < 0.05);
            let Some((at, _)) = tree else { panic!("{}: no tree stands at {root}", trunk.name) };
            // A trunk's cylinder starts at its root.
            let ColliderShape::Capsule { half_height, .. } = trunk.shape else {
                panic!("{}: a capsule", trunk.name)
            };
            let foot = trunk.position[1] - half_height;
            assert!((foot - at[1]).abs() < 0.05, "{}: its foot at {foot}, its root at {}", trunk.name, at[1]);
        }
    }

    #[test]
    fn the_colliders_id_is_the_sidecars() {
        let sidecar = include_str!("../../../content/arena/square.colliders.ron.meta");
        let id = sidecar.split("id: \"").nth(1).and_then(|rest| rest.split('"').next()).expect("an ID");
        assert_eq!(AssetId::from_text(id), COLLIDERS);
    }

    /// A swap on the first step after a teleport: whoever comes in stands where the teleport put the one who left, and
    /// the camera cuts there, though it isn't the actor drawn before.
    #[test]
    fn a_swap_right_after_a_teleport_stands_where_it_put_them() {
        let (mut actors, mut world, mut sim, cast) = fight_of(PARTY_SCENARIO);
        for _ in 0..30 {
            step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);
        }
        actors.graph_input(0, 1.0);
        let far = Vec3::new(8.6, 0.0, 7.0);
        let place = sapphire_gameplay::Place { position: far, yaw: 1.0 };
        sim.teleport(cast[0], place).expect("the player is alive");
        step_fight(&mut actors, &mut sim, &cast, Buttons::SWAP);
        let on_field = sim.party().on_field(cast[0]);
        assert_ne!(on_field, cast[0], "it swaps on that step");
        let landed = sim.actor(on_field).expect("alive").position;
        assert!(landed.distance(far) < 0.5, "{landed}");
        assert_eq!(actors.fighters[0].root.position(0.0), landed, "nothing sweeps across the square");
        assert_eq!(actors.fighters[0].root.position(1.0), landed);
        assert!(actors.graph_input(0, 1.0).expect("a fight").cut);

        actors.drive_camera(1.0 / 60.0, Vec2::ZERO, 0.0);
        actors.present_alone(&mut world, 1.0, Some(16.0 / 9.0));
        let eye = world.resource::<OrbitCamera>().eye();
        assert!(eye.distance(landed) < 8.0, "{eye} from {landed}");
    }

    /// The HUD's party (M5 C9) is the party's own state: none in a fight without one; with one, who's on the
    /// field, who a press of the swap brings in, each one's rest and the swap's cooldown. A press while it
    /// shows the swap ready brings in the one marked next.
    #[test]
    fn the_huds_party_is_who_a_press_of_the_swap_brings_in() {
        use sapphire_gameplay::{ActorActions, TickActions};

        let fight = find_scenario(&SCENARIOS, SCENARIO).expect("listed");
        let (sim, _) = fight.start(fight.config).expect("sets up");
        assert_eq!(party_values(&sim), None);

        let scenario = find_scenario(&SCENARIOS, PARTY_SCENARIO).expect("listed");
        let (mut sim, cast) = scenario.start(scenario.config).expect("sets up");
        let flags = |values: &PartyValues| -> Vec<(bool, bool, bool)> {
            values.members().iter().map(|member| (member.on_field, member.next, member.down)).collect()
        };
        let on_field = |values: &PartyValues| values.members().iter().position(|member| member.on_field);
        let next = |values: &PartyValues| values.members().iter().position(|member| member.next);
        let start = party_values(&sim).expect("a party");
        assert_eq!(flags(&start), [(true, false, false), (false, true, false), (false, false, false)]);
        assert_eq!(start.swap, SkillValues::default(), "ready from the start");
        assert!(start.members().iter().all(|member| member.hp == 1.0 && member.rest == 0.0));

        let mut press = TickActions::NEUTRAL;
        press.set(cast[0], ActorActions { buttons: Buttons::SWAP, stick: Stick::CENTER }).expect("room");
        // This presses only when the HUD shows the swap ready. A press waits in the input ring a while, so a
        // hit's freeze can hold it a few ticks: whoever comes in is still the one marked when it was pressed,
        // and nothing swaps unpressed.
        let (mut brought, mut waited, mut pending) = (0, 0, None::<(usize, u32)>);
        for tick in 0..600u32 {
            let before = party_values(&sim).expect("a party");
            let ready = before.swap.cooldown == 0.0 && before.has_next();
            waited += usize::from(!ready);
            let pressing = ready && pending.is_none();
            if pressing {
                pending = next(&before).map(|next| (next, tick));
            }
            sim.step(if pressing { &press } else { &TickActions::NEUTRAL });
            let after = party_values(&sim).expect("a party");
            if on_field(&after) == on_field(&before) {
                pending = pending.filter(|&(_, at)| tick - at < 60);
                continue;
            }
            let (marked, _) = pending.take().unwrap_or_else(|| panic!("tick {tick}: a swap nobody pressed"));
            assert_eq!(on_field(&after), Some(marked), "tick {tick}");
            let left = on_field(&before).expect("one on the field");
            let swap = after.swap;
            assert!(swap.cooldown > 0.95 && swap.seconds == Some(1), "tick {tick}: {swap:?}");
            let rested = after.members()[left];
            assert!(rested.rest > 0.99 && rested.seconds == Some(3), "tick {tick}: {rested:?}");
            brought += 1;
        }
        assert!(brought >= 3 && waited > brought, "{brought} brought in, {waited} waited on the swap");
    }

    #[test]
    fn the_scenario_is_listed() {
        assert!(SCENARIOS.iter().any(|scenario| scenario.name == SCENARIO));
    }

    #[test]
    fn shots_parse_by_name_and_the_plain_camera_stands_behind_the_player() {
        for shot in ArenaShot::ALL {
            assert_eq!(ArenaShot::from_name(shot.name()), Some(shot));
        }
        assert_eq!(ArenaShot::from_name("near"), None);

        assert_eq!(ArenaShot::default(), ArenaShot::Director);
        let player = spawns().player.position();
        let eye = ArenaShot::Follow.camera(player).eye();
        assert!(eye.z > player.z, "behind the player, who faces -Z: {eye}");
        assert!(eye.y > FOLLOW_AIM_HEIGHT, "a little over its head's height: {eye}");
        assert!(eye.distance(follow_target(player)) > 3.0, "room for a dodge: {eye}");
        assert!(ArenaShot::Over.camera(player).eye().y > 40.0);
    }

    fn built() -> ArenaGround {
        let bytes = document().cook().expect("it cooks").to_cooked().expect("it writes");
        ArenaGround::new(ColliderSet::read(&bytes).expect("it reads")).expect("the stage stands on it")
    }

    /// What loads the stage holds spawn points to what's cooked: on the ground, and in nothing.
    #[test]
    fn a_collider_over_a_spawn_point_stops_the_stage() {
        let _ = built();
        let spawn = spawns().player;
        let mut document = document();
        document.colliders.push(ColliderEntry {
            name: "moved_here".to_owned(),
            shape: ColliderShape::Box { half_extents: [0.5, 1.0, 0.5] },
            position: [spawn.position[0], 1.0, spawn.position[2]],
            rotation: Default::default(),
            groups: vec![Group::World],
        });
        let bytes = document.cook().expect("it cooks").to_cooked().expect("it writes");
        let error = match ArenaGround::new(ColliderSet::read(&bytes).expect("it reads")) {
            Err(error) => error.to_string(),
            Ok(_) => panic!("the spawn point is inside it"),
        };
        assert!(error.contains("moved_here"), "{error}");
    }

    /// A fight's ground is its set with its zone's terrain beside it (M6 W12b): the stage's world and the digest
    /// it's held to both stand the terrain past the set's IDs, as the simulation does, and a spawn point sunk
    /// into the terrain is named by its cell. No scenario can stand in a zone with terrain yet (a zone document
    /// that names terrain doesn't read as the simulation's), so this gives `ArenaGround::at` a field of two flat
    /// cells at height 0, far from the square's colliders, written as a cook writes one.
    #[test]
    fn a_fights_ground_stands_its_zones_terrain_beside_its_set() {
        use sapphire_serialize::rkyv::{self, rancor};
        use sapphire_zone::terrain::{CookedFieldCell, CookedTerrainField, hole_words};

        let cooked = document().cook().expect("it cooks").to_cooked().expect("it writes");
        let set = ColliderSet::read(&cooked).expect("it reads");
        let cell =
            |coord| CookedFieldCell { coord, heights: vec![0; 17 * 17], holes: vec![0; hole_words(17)] };
        let cells = vec![cell([20, 20]), cell([21, 20])];
        let field = CookedTerrainField { spacing: 1.0, side: 17, height_min: 0.0, height_max: 32.0, cells };
        let bytes = rkyv::to_bytes::<rancor::Error>(&field).expect("a field writes");
        let field = rkyv::access::<ArchivedCookedTerrainField, rancor::Error>(&bytes).expect("a field reads");
        let terrain = Some(field);

        let both = statics_digest(set, terrain, &[]).expect("it stands");
        let alone = statics_digest(set, None, &[]).expect("it stands");
        assert_ne!(both, alone);
        let simulation =
            PhysicsWorld::new(zone_statics(Some(set), terrain, &[]).expect("both"), 0).expect("stands");
        assert_eq!(both, simulation.statics_digest(), "the simulation's statics");
        assert_eq!(alone, PhysicsWorld::from_cooked(set, 0).expect("stands").statics_digest(), "as before");

        let point = |position| SpawnPoint { position, yaw_degrees: 0.0 };
        let on = |feet: f32, statics| FightPlace {
            zone: None,
            spawns: ArenaSpawns {
                player: point([328.0, feet, 328.0]),
                enemy: point([340.0, 0.0, 328.0]),
                crowd: Vec::new(),
                patrols: Vec::new(),
            },
            statics,
        };
        let ground = ArenaGround::at(set, terrain, &[], &on(0.0, both)).expect("it stands on the terrain");
        assert_eq!(ground.world.statics_digest(), both);
        let at = |feet, terrain, statics| match ArenaGround::at(set, terrain, &[], &on(feet, statics)) {
            Ok(_) => panic!("it shouldn't stand"),
            Err(error) => error,
        };
        let ArenaError::Overlapping { who, collider } = at(-0.5, terrain, both) else { panic!("sunk in it") };
        assert_eq!((who, collider.as_str()), ("player", "terrain cell [20, 20]"));
        assert!(matches!(at(0.0, terrain, alone), ArenaError::StaleCook), "held to the set alone");
        assert!(matches!(at(0.0, None, alone), ArenaError::NoGround { who: "player" }), "the set alone");
    }

    /// Actors with entities of a world of their own, and that world.
    fn actors_on(ground: ArenaGround, shot: ArenaShot) -> (ArenaActors, World) {
        let mut world = World::new();
        world.insert_resource(AloneOn(Ground::on(&ground.world)));
        let mut placed = || world.spawn(RenderTransform::default()).id();
        let (player, warrior, blade) = (placed(), placed(), placed());
        (ArenaActors::new(player, warrior_parts(warrior, blade), shot, ground.place), world)
    }

    /// A warrior drawn by these, with its blade in its hand at its model's origin.
    fn warrior_parts(warrior: Entity, blade: Entity) -> ArenaEnemy {
        let grip = enemy::Grip { hand: 0, at: Mat4::IDENTITY };
        ArenaEnemy { warrior, blade: Some((blade, grip)), kind: 0, sizes: enemy::Look::warrior().sizes() }
    }

    /// A fight of the `arena-fight` scenario, on a director, and what it does first.
    fn fight() -> (ArenaActors, World, Simulation, Vec<ActorId>) {
        fight_of(FIGHT_SCENARIO)
    }

    /// Takes every change `sim` asks of who's on the stage, each new warrior an entity of `world`'s, then
    /// what it says of them.
    fn follow_all(
        actors: &mut ArenaActors,
        world: &mut World,
        sim: &Simulation,
        cast: &[ActorId],
    ) -> [bool; 2] {
        while let Some(change) = actors.next_change(sim, cast) {
            match change {
                RosterChange::Arrived(id) => {
                    let warrior = world.spawn(RenderTransform::default()).id();
                    let blade = world.spawn(RenderTransform::default()).id();
                    let actor = sim.actor(id).expect("it just arrived");
                    let parts = ArenaEnemy { kind: actors.kind_of(&actor), ..warrior_parts(warrior, blade) };
                    actors.stand(parts, actor);
                }
                RosterChange::Left { warrior } => {
                    world.despawn(warrior);
                }
            }
        }
        actors.follow(sim, cast)
    }

    /// A fight of `name`, on a director, and what it does first.
    fn fight_of(name: &str) -> (ArenaActors, World, Simulation, Vec<ActorId>) {
        let scenario = find_scenario(&SCENARIOS, name).expect("listed");
        let (sim, cast) = scenario.start(scenario.config).expect("it starts");
        let (mut actors, mut world) = actors_on(built(), ArenaShot::Director);
        world.insert_resource(ArenaShot::Director.camera(spawns().player.position()));
        actors.drive_camera(1.0 / 60.0, Vec2::ZERO, 0.0);
        actors.present_alone(&mut world, 1.0, Some(16.0 / 9.0));
        (actors, world, sim, cast)
    }

    #[test]
    fn skipped_frames_discard_only_their_own_camera_input() {
        let (mut actors, mut world, ..) = fight();
        for _ in 0..15 {
            actors.drive_camera(0.016, Vec2::ONE, 1.0);
            actors.present_alone(&mut world, 1.0, None);
        }
        for _ in 0..2 {
            actors.drive_camera(0.008, Vec2::X, 0.5);
        }
        let camera = actors.camera.as_ref().unwrap();
        assert_eq!((camera.dt, camera.look, camera.zoom), (0.016, 2.0 * Vec2::X, 1.0));
    }

    /// A step of a fight with these buttons held by the player, and the actors told.
    fn step_fight(actors: &mut ArenaActors, sim: &mut Simulation, cast: &[ActorId], buttons: Buttons) {
        let mut tick = sapphire_gameplay::TickActions::NEUTRAL;
        let held = sapphire_gameplay::ActorActions { buttons, stick: Stick::CENTER };
        tick.set(cast[0], held).expect("room");
        sim.step(&tick);
        actors.follow(sim, cast);
    }

    /// Before a fight a graph plays nothing. In one, a move plays at the move's own ticks, the same number
    /// its tables read, and a frame between steps reads as far behind as its transform draws.
    #[test]
    fn a_fighters_graph_reads_its_move_at_the_moves_own_ticks() {
        let (mut actors, _, mut sim, cast) = fight();
        assert_eq!(actors.graph_input(0, 1.0), None, "nothing before a fight");
        step_fight(&mut actors, &mut sim, &cast, Buttons::LIGHT);
        for _ in 0..4 {
            step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);
        }
        let current = sim.actor(cast[0]).expect("alive").moves.current.expect("it swung");
        let whole = duration_ticks(current.elapsed);
        let input = actors.graph_input(0, 1.0).expect("a fight");
        let combat = input.combat.expect("in a move");
        assert_eq!(combat.name, current.name);
        assert_eq!(combat.position, whole);
        let halfway = actors.graph_input(0, 0.5).expect("a fight");
        assert_eq!(halfway.combat.expect("in a move").position, whole - 0.5);
        assert_eq!(halfway.ticks, input.ticks - 0.5);
        assert!(!input.cut);
        assert_eq!(actors.graph_input(1, 1.0).expect("a fight").combat, None, "the warrior hasn't moved");
    }

    /// A hit's cue says its side, in its target's own space (M6 A8): one armour took asks the graph for the
    /// `flinch` additive and starts no move, and one that forces a reaction asks for none and names the
    /// target's next playing. The side is where the attacker stands, else the normal's across the ground,
    /// else where the hit landed from the target's root under a normal standing near upright. Following
    /// again with no step between hears nothing new.
    #[test]
    fn a_hits_cue_says_its_side_and_only_an_absorbed_one_asks_for_an_additive() {
        use sapphire_anim::HitTaken;
        use sapphire_assets::graph::v2::Side;
        use sapphire_time::SimTime;

        let (mut actors, _, mut sim, cast) = fight();
        step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);
        let mut warrior = actors.seen[1].expect("there");
        warrior.yaw = FRAC_PI_2;
        let cue = |outcome, normal: Vec3, point: Vec3| CueEvent {
            from: CueFrom::Actor(cast[0]),
            cue: sapphire_core::Name::new("hit"),
            tick: 1,
            local_time: SimTime::ZERO,
            move_time: SimDuration::ZERO,
            about: About::Hit(HitCue {
                target: cast[1],
                hurtbox: 0,
                point,
                normal,
                weight: Weight::Heavy,
                damage: 1,
                poise: 1,
                hitstop: 4,
                outcome,
            }),
        };
        // Facing +X, so -X is behind it, and +Z, which its left (+X at yaw 0) turns to, is on its right.
        let at = warrior.position;
        actors.seen[1] = Some(warrior);
        let nobody = |_| None;
        // Struck by someone behind it, however the blade's edge grazed its front.
        let behind = |_| Some(at - 2.0 * Vec3::X);
        actors.hear_hits([cue(HitOutcome::Flinched, Vec3::X, at)].into_iter(), behind);
        let hit: HitTaken = actors.fighters[1].signals.hits[0].expect("heard");
        assert_eq!((hit.side, hit.serial, hit.weight), (Side::Behind, Some(warrior.moves.started + 1), 2));
        assert_eq!(actors.fighters[1].signals.absorbed, 0, "a forced reaction asks for no additive");
        // With no attacker to read, the normal: its left.
        actors.hear_hits([cue(HitOutcome::Flinched, -Vec3::Z, at)].into_iter(), nobody);
        assert_eq!(actors.fighters[1].signals.hits[0].map(|hit| hit.side), Some(Side::Left));
        // From above: its normal stands upright, and where it landed says the side.
        let above = cue(HitOutcome::Absorbed, Vec3::Y, at + Vec3::new(0.0, 1.5, 0.3));
        actors.hear_hits([above].into_iter(), nobody);
        let signals = actors.fighters[1].signals;
        let hit = signals.hits[0].expect("heard");
        assert_eq!((hit.side, hit.serial), (Side::Right, None), "armour's starts no move");
        assert_eq!(signals.hits[2].map(|hit| hit.side), Some(Side::Behind), "latest first");
        assert_eq!(signals.absorbed, 1);
        // Someone else's hits are theirs, and a hit on someone who isn't here is nobody's.
        assert_eq!(actors.fighters[0].signals.hits, [None; MAX_HITS]);
        let stranger = ActorId::from_raw(99).expect("not zero");
        actors.seen[1] = Some(ActorView { id: stranger, ..warrior });
        actors.hear_hits([cue(HitOutcome::Flinched, Vec3::X, at)].into_iter(), nobody);
        actors.seen[1] = Some(warrior);
        assert_eq!(actors.fighters[1].signals.hits, signals.hits, "nothing new");

        let reaction = actors.graph_input(1, 1.0).expect("a fight").reaction;
        assert_eq!(reaction, ReactionInput { name: ABSORBED_REACTION, count: 1 });
        actors.follow(&sim, &cast);
        assert_eq!(actors.fighters[1].signals.absorbed, 1, "no step, nothing new heard");
    }

    /// A step's hits are heard once each, and only the one whose reaction plays names its move (M6 A8).
    /// Resolve publishes a poise-breaking or defeating hit twice, its attack's cue and its outcome's, and
    /// forces the first of a step's strongest: after a heavy from behind and then a light from the front, the
    /// stagger is the heavy's, so it plays its row's clip from behind, and the light only swings. An absorbed
    /// hit asks for no additive over the move a step forced. And a hit is stamped on the graph's clock as it's
    /// heard, so a hold that starts mid-swing lets it ring on.
    #[test]
    fn a_step_hears_each_hit_once_and_only_the_forcing_one_names_the_move() {
        use sapphire_assets::graph::v2::Side;
        use sapphire_core::Name;
        use sapphire_gameplay::{DEFEATED, POISE_BROKEN};
        use sapphire_time::SimTime;

        let (mut actors, _, mut sim, cast) = fight();
        step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);
        let mut warrior = actors.seen[1].expect("there");
        // Facing +X: one attacker stands behind it, the other ahead.
        warrior.yaw = FRAC_PI_2;
        let (at, behind, ahead, hit) = (warrior.position, cast[0], cast[1], Name::new("hit"));
        let attacker = |id| Some(at + (if id == behind { -2.0 } else { 2.0 }) * Vec3::X);
        let struck = |by, cue, outcome, weight| CueEvent {
            from: CueFrom::Actor(by),
            cue,
            tick: 1,
            local_time: SimTime::ZERO,
            move_time: SimDuration::ZERO,
            about: About::Hit(HitCue {
                target: cast[1],
                hurtbox: 0,
                point: at,
                normal: Vec3::Y,
                weight,
                damage: 1,
                poise: 1,
                hitstop: 4,
                outcome,
            }),
        };
        let forced = Some(warrior.moves.started + 1);
        actors.seen[1] = Some(warrior);
        // What the warrior hears of one step, from nothing.
        let mut hear = |step: &[CueEvent]| {
            actors.fighters[1].signals = FighterSignals::default();
            actors.hear_hits(step.iter().copied(), attacker);
            actors.fighters[1].signals
        };

        let signals = hear(&[
            struck(behind, hit, HitOutcome::Flinched, Weight::Heavy),
            struck(ahead, hit, HitOutcome::Flinched, Weight::Light),
        ]);
        let [Some(light), Some(heavy), None] = signals.hits else {
            panic!("two hits, each once: {:?}", signals.hits)
        };
        assert_eq!((heavy.side, heavy.serial), (Side::Behind, forced), "the stagger is the heavy's");
        assert_eq!((light.side, light.serial), (Side::Front, None), "the light only swings");

        // A poise break's and a defeat's outcome cues carry the same hit as their attack's: heard once each.
        for (outcome, name) in [(HitOutcome::PoiseBroken, POISE_BROKEN), (HitOutcome::Defeated, DEFEATED)] {
            let landed = struck(behind, hit, outcome, Weight::Heavy);
            let about = About::Outcome(landed.about.landed().expect("a hit"));
            let signals = hear(&[landed, CueEvent { cue: name, about, ..landed }]);
            let heard = signals.hits.iter().flatten().count();
            assert_eq!((heard, signals.hits[0].and_then(|hit| hit.serial)), (1, forced), "{outcome:?}");
        }

        // Armour's hit beside a forced one asks for no additive; alone, it asks.
        let signals = hear(&[
            struck(ahead, hit, HitOutcome::Absorbed, Weight::Light),
            struck(behind, hit, HitOutcome::Flinched, Weight::Medium),
        ]);
        assert_eq!((signals.absorbed, signals.hits[0].and_then(|hit| hit.serial)), (0, forced));
        let signals = hear(&[struck(ahead, hit, HitOutcome::Absorbed, Weight::Light)]);
        assert_eq!((signals.absorbed, signals.hits[0].and_then(|hit| hit.serial)), (1, None));

        // Heard 5 ticks into a hold, it's stamped there; the hold goes on, and the stamp stays, so the swing's
        // time on the graph's clock (the owner's plus the hold) runs on.
        let owner = time_ticks(warrior.clock_now);
        actors.hold(5.0);
        let step = [struck(behind, hit, HitOutcome::Flinched, Weight::Heavy)];
        actors.hear_hits(step.into_iter(), attacker);
        assert_eq!(actors.fighters[1].signals.hits[0].map(|hit| hit.tick), Some(owner + 5.0));
        actors.hold(30.0);
        let stamp = actors.hits(1)[0].expect("heard").tick;
        assert_eq!((owner + 30.0) - stamp, 25.0, "25 ticks into its swing, not frozen at 0");
    }

    /// Two who trade blows in one step each hear their own, in the order they landed, whoever's come between: which
    /// one plays its reaction is judged for each alone.
    #[test]
    fn a_step_gives_each_hit_to_whoever_took_it() {
        use sapphire_core::Name;
        use sapphire_time::SimTime;

        let (mut actors, _, mut sim, cast) = fight();
        step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);
        let at = actors.seen[1].expect("there").position;
        let struck = |by: usize, outcome, weight| CueEvent {
            from: CueFrom::Actor(cast[by]),
            cue: Name::new("hit"),
            tick: 1,
            local_time: SimTime::ZERO,
            move_time: SimDuration::ZERO,
            about: About::Hit(HitCue {
                target: cast[1 - by],
                hurtbox: 0,
                point: at,
                normal: Vec3::X,
                weight,
                damage: 1,
                poise: 1,
                hitstop: 4,
                outcome,
            }),
        };
        let step = [
            struck(0, HitOutcome::Flinched, Weight::Light),
            struck(1, HitOutcome::Absorbed, Weight::Heavy),
            struck(0, HitOutcome::Flinched, Weight::Heavy),
            struck(1, HitOutcome::Absorbed, Weight::Light),
            struck(0, HitOutcome::Flinched, Weight::Heavy),
        ];
        actors.hear_hits(step.into_iter(), |_| None);
        // Each one's, latest first: its weight, and whether it names the move.
        let heard = |place: usize| {
            let hits = actors.fighters[place].signals.hits.iter().flatten();
            hits.map(|hit| (hit.weight, hit.serial.is_some())).collect::<Vec<_>>()
        };
        assert_eq!(heard(1), [(2, false), (2, true), (0, false)], "the first of the strongest");
        assert_eq!(heard(0), [(0, false), (2, false)], "armour's name none");
        assert_eq!([0, 1].map(|place| actors.fighters[place].signals.absorbed), [2, 0]);
    }

    /// Hitstop: a frozen clock asks the same thing at any `alpha`, which is what a graph skips on.
    #[test]
    fn a_frozen_fighter_asks_the_same_thing_at_every_alpha() {
        let (mut actors, _, mut sim, cast) = fight();
        let mut frozen = false;
        for _ in 0..240 {
            step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);
            if sim.actor(cast[0]).expect("alive").clock_delta == SimDuration::ZERO {
                frozen = true;
                break;
            }
        }
        assert!(frozen, "the warrior's overhead lands inside 4 s");
        // Whatever the steps had to say, once: then it's the same every frame.
        actors.graph_input(0, 1.0);
        let first = actors.graph_input(0, 1.0);
        assert_eq!(actors.graph_input(0, 0.25), first);
        assert_eq!(actors.graph_input(0, 0.75), first);
    }

    #[test]
    fn a_defeat_missed_off_screen_rejoins_at_its_current_position_once() {
        let (mut actors, _, mut sim, cast) = fight();
        actors.graph_input(0, 1.0);
        let mut started = None;
        for _ in 0..4_000 {
            step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);
            let actor = sim.actor(cast[0]).unwrap();
            if actor.fighter.is_defeated()
                && let Some(movement) = combat_input(&actor, 0.0)
                && movement.name == sapphire_core::Name::new("defeat")
            {
                started = Some((time_ticks(actor.clock_now) - movement.position, movement));
                break;
            }
        }
        let (start, movement) = started.expect("a defeat move");
        for _ in 0..240 {
            step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);
        }
        assert!(sim.actor(cast[0]).unwrap().moves.current.is_none());
        let resumed = actors.graph_input(0, 0.5).unwrap();
        assert!(resumed.cut && resumed.defeated);
        assert_eq!(resumed.combat, Some(CombatInput { position: resumed.ticks - start, ..movement }));
        let held = actors.graph_input(0, 0.75).unwrap();
        assert!(!held.cut && held.combat.is_none());
        assert!(held.ticks >= resumed.ticks);
    }

    /// A defeated fighter's graph hears so through its fall and after it, which is what keeps it down
    /// (`GraphInput::defeated`), and the next fight is a cut.
    #[test]
    fn a_defeated_fighter_says_so_and_the_next_fight_is_a_cut() {
        let scenario = find_scenario(&SCENARIOS, FIGHT_SCENARIO).expect("listed");
        let (mut actors, _, mut sim, cast) = fight();
        // An idle player falls inside a minute.
        let mut steps = 0;
        loop {
            step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);
            let defeated = sim.actor(cast[0]).expect("alive").fighter.is_defeated();
            assert_eq!(actors.graph_input(0, 1.0).expect("a fight").defeated, defeated);
            if defeated {
                break;
            }
            steps += 1;
            assert!(steps < 4000, "the player never fell");
        }
        let mut fell = false;
        for _ in 0..240 {
            step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);
            let input = actors.graph_input(0, 1.0).expect("a fight");
            assert!(input.defeated, "for good");
            fell |= input.combat.is_some_and(|combat| combat.name == sapphire_core::Name::new("defeat"));
        }
        assert!(fell, "its fall played");
        let over = actors.graph_input(0, 1.0).expect("a fight");
        assert_eq!(over.combat, None, "and it's over");
        assert_eq!(actors.look_target(1, 1.0), None, "there's no one to look at");
        assert!(actors.look_target(0, 1.0).is_some());

        let (mut again, cast) = scenario.start(scenario.config).expect("it starts");
        again.step(&sapphire_gameplay::TickActions::NEUTRAL);
        actors.follow(&again, &cast);
        let next = actors.graph_input(0, 1.0).expect("a fight");
        assert!(next.cut, "a new fight stands alone");
        assert_eq!(next.combat, None);
        assert!(!actors.graph_input(0, 1.0).expect("a fight").cut, "once");
    }

    #[test]
    fn following_a_landing_twice_does_not_restore_a_consumed_touchdown() {
        let (mut actors, _, mut sim, cast) = fight();
        // The first step can itself report contact with the arena floor.
        for tick in 0..240 {
            let buttons = if tick == 0 { Buttons::JUMP } else { Buttons::NONE };
            step_fight(&mut actors, &mut sim, &cast, buttons);
            if sim.actor(cast[0]).unwrap().controller.state.events.landed {
                assert!(actors.graph_input(0, 1.).unwrap().locomotion.landed);
                actors.follow(&sim, &cast);
                assert!(!actors.graph_input(0, 1.).unwrap().locomotion.landed);
                return;
            }
        }
        panic!("no landing event");
    }

    /// What a landing says lasts until a frame hears it.
    #[test]
    fn a_landing_waits_for_a_frame() {
        let (mut actors, _, mut sim, cast) = fight();
        let mut landed = false;
        for tick in 0..240 {
            let buttons = if tick == 0 { Buttons::JUMP } else { Buttons::NONE };
            step_fight(&mut actors, &mut sim, &cast, buttons);
            landed |= sim.actor(cast[0]).expect("alive").controller.state.events.landed;
            if landed {
                break;
            }
        }
        assert!(landed, "it came down");
        step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);
        assert!(actors.graph_input(0, 1.0).expect("a fight").locomotion.landed);
        assert!(!actors.graph_input(0, 1.0).expect("a fight").locomotion.landed, "once");
    }

    /// Whatever a move set can start, its fighter's graph has a row for: a move with none would play
    /// locomotion, so a knocked-down fighter would stand there.
    #[test]
    fn every_move_a_fighter_has_is_in_its_graph() {
        let read = |text: &str| {
            let graph = sapphire_assets::graph::v2::AnimGraph::from_document(text).expect("it reads");
            graph.compile_for(sapphire_assets::graph::v2::Target::COOKED).expect("it compiles")
        };
        let warrior = read(include_str!("../../../content/combat/enemy/warrior.animgraph.ron"));
        let character = read(include_str!("../../../content/lookdev/character/character.animgraph.ron"));
        for (graph, set) in [
            (&warrior, sapphire_gameplay::replay::warrior_moves().expect("it compiles")),
            (&character, sapphire_gameplay::replay::player_moves().expect("it reads")),
            (&character, sapphire_gameplay::replay::test_moves().expect("it compiles")),
        ] {
            // A set's traversal moves (M6 A15) are held too: their rows play their clips in place (M6 A16b).
            for mv in set.moves() {
                let label = mv.label();
                assert!(graph.move_row(label).is_some(), "no clip plays {label}");
            }
        }
    }

    /// The kinds a scenario stands, as `FightShow::load_kinds` gives them to the arena, each at the place it
    /// would load at.
    fn staged(scenario: &sapphire_gameplay::replay::Scenario) -> Vec<StagedKind> {
        let kinds = scenario.kinds_of_enemy().expect("it plans");
        let staged = kinds.into_iter().enumerate();
        staged
            .map(|(place, kind)| StagedKind { set: kind.set, place, name: kind.name, boss: kind.boss })
            .collect()
    }

    /// A boss's bar is a boss's kind's, named by the key its kind of enemy holds, the one its mind has; a
    /// fight with no kinds stood by names nobody.
    #[test]
    fn a_bosss_bar_names_it_by_its_kinds_key() {
        let (mut actors, _, mut sim, cast) = fight();
        step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);
        assert_eq!(actors.hud_values().expect("a fight").boss, None);
        assert_eq!(actors.foe_name(), None, "no kind stood by");

        let (mut actors, _, mut sim, cast) = fight_of("arena-boss");
        actors.set_kinds(staged(find_scenario(&SCENARIOS, "arena-boss").expect("listed")));
        step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);
        assert!(actors.hud_values().expect("a fight").boss.is_some());
        let set = sim.actor(cast[1]).expect("there").moves.set.expect("a set");
        let key = sim.move_library().mind(set).and_then(|mind| mind.boss());
        assert!(key.is_some_and(|key| key.starts_with("boss-")), "{key:?}");
        assert_eq!(actors.foe_name(), key);
    }

    /// A fight against each kind of enemy this build holds names its foe by that kind's own key, from its
    /// document, a boss's on its bar (M4 X2): no kind is named by another's, as a Lancer was by the warrior's.
    #[test]
    fn a_fight_against_each_kind_names_that_kind() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let base = *find_scenario(&SCENARIOS, FIGHT_SCENARIO).expect("listed");
        let kinds = sapphire_gameplay::replay::kinds_held().expect("they read");
        assert!(kinds.len() > 1, "more than the warrior");
        let mut names = std::collections::BTreeSet::new();
        for (kind, moves) in kinds {
            let stem = sapphire_gameplay::replay::document_file_name(kind).trim_end_matches(".enemy.ron");
            let text = format!(
                r#"(type: "sapphire::gameplay::ScenarioDocument", version: 1, data: (
                    about: "the player against one of a kind", max_actors: 8,
                    colliders: "content/arena/square.colliders.ron",
                    moves: ["content/combat/player/player.moves.ron", "{moves}"],
                    enemies: ["{kind}"],
                    cast: [
                        (moves: "player", at: "player", faction: 1, soft_lock: true),
                        (moves: "{stem}", at: "enemy", faction: 2, brain: true),
                    ],
                ))"#
            );
            let document =
                sapphire_serialize::from_ron(&text).unwrap_or_else(|error| panic!("{kind}: {error}"));
            let setup = sapphire_gameplay::replay::ScenarioSetup::Document(Box::leak(Box::new(document)));
            let scenario = sapphire_gameplay::replay::Scenario { setup, ..base };
            let (mut sim, cast) =
                scenario.start(scenario.config).unwrap_or_else(|error| panic!("{kind}: {error}"));
            let (mut actors, _) = actors_on(built(), ArenaShot::Director);
            actors.set_kinds(staged(&scenario));
            step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);

            let own =
                sapphire_moves::EnemyDocument::parse(&std::fs::read_to_string(root.join(kind)).unwrap())
                    .unwrap_or_else(|error| panic!("{kind}: {error}"));
            let values = actors.hud_values().expect("a fight");
            assert!(values.enemy.is_some(), "{kind}: the HUD shows its foe");
            assert_eq!(values.boss.is_some(), own.boss, "{kind}: a boss's bar is a boss's");
            assert_eq!(actors.foe_name(), Some(own.name.as_str()), "{kind}");
            names.insert(own.name);
        }
        assert_eq!(names.len(), sapphire_gameplay::replay::kinds_held().unwrap().len(), "each its own name");
    }

    /// The bars are the simulation's, in shares, with only the player's in digits.
    #[test]
    fn the_hud_reads_the_fighters() {
        let (mut actors, _, mut sim, cast) = fight();
        assert_eq!(actors.hud_values(), None, "nothing before a fight");
        step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);
        let values = actors.hud_values().expect("a fight");
        assert_eq!(values.player.hp, 1.0);
        assert_eq!(values.player.hp_points, Some(300));
        assert_eq!(actors.player_health(), Some((300, 300)));
        let enemy = values.enemy.expect("there");
        assert_eq!((enemy.hp, enemy.poise, enemy.hp_points), (1.0, 1.0, None));
        // A built-in fight starts the player's meter full, with what its set's ultimate costs.
        let player = sim.actor(cast[0]).expect("alive");
        let set = sim.move_library().current(player.moves.set.expect("a set")).expect("loaded");
        let (_, ultimate) = set.find(ULTIMATE).expect("the player has an ultimate");
        assert!(ultimate.cost() > 0 && player.fighter.max_energy() >= ultimate.cost());
        assert_eq!(actors.ultimate_cost, ultimate.cost());
        assert_eq!(values.ultimate, Some(UltimateValues { energy: 1.0, ready: true }));
        // Nobody with no meter has one.
        let enemy = sim.actor(cast[1]).expect("there");
        assert_eq!(enemy.fighter.max_energy(), 0);
        assert_eq!(ultimate_values(&enemy, 0), None);
        for _ in 0..240 {
            step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);
        }
        let hurt = actors.hud_values().expect("a fight");
        let player = sim.actor(cast[0]).expect("alive").fighter;
        assert!(player.health() < 300, "the overhead landed");
        assert_eq!(hurt.player.hp, player.health() as f32 / 300.0);
        assert_eq!(hurt.player.hp_points, Some(player.health()));
        assert_eq!(actors.player_health(), Some((player.health(), player.max_health())));
        assert_eq!(hurt.player.poise, player.poise() as f32 / player.max_poise() as f32);
    }

    /// The soft lock's choice is what the camera frames: the first warrior before a fight says, then who
    /// the step chose, and nobody while it's chosen nobody.
    #[test]
    fn the_camera_frames_who_the_soft_lock_chooses() {
        let (mut actors, mut world, mut sim, cast) = fight_of(SKIRMISH_SCENARIO);
        assert_eq!(actors.framed(), Some(1), "before a fight");
        sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
        follow_all(&mut actors, &mut world, &sim, &cast);
        assert_eq!(actors.fighter_count(), cast.len());
        let lock = sim.actor(cast[0]).expect("alive").soft_lock;
        assert!(lock.is_on());
        let framed = actors.framed().expect("someone's in reach");
        assert_eq!(actors.seen[framed].map(|view| view.id), lock.target());

        let mut player = actors.seen[0].expect("there");
        player.soft_lock = sapphire_gameplay::SoftLock::ON;
        actors.seen[0] = Some(player);
        assert_eq!(actors.framed(), None, "the step chose nobody");
    }

    /// A warrior comes on for whoever a simulation has beyond the first, in their IDs' order, and goes
    /// when its actor does. The first stays who it was, at its place in the first fight.
    #[test]
    fn a_warrior_stands_for_each_actor_and_leaves_with_it() {
        let (mut actors, mut world, mut sim, cast) = fight_of(SKIRMISH_SCENARIO);
        let first = actors.entity(1);
        assert_eq!(actors.fighter_count(), 2);
        sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
        follow_all(&mut actors, &mut world, &sim, &cast);
        assert_eq!(actors.fighter_count(), 8);
        assert_eq!(actors.entity(1), first);
        for (place, &actor) in cast.iter().enumerate() {
            assert_eq!(actors.place_of_entity(actors.entity(place)), Some(place));
            assert_eq!(actors.seen[place].map(|view| view.id), Some(actor), "at {place}");
            let spot = sim.actor(actor).expect("alive").position;
            assert!(actors.drawn(place, 1.0).w_axis.truncate().distance(spot) < 1e-5, "at {place}");
        }

        let (leaving, stays) = (actors.entity(3), actors.entity(4));
        assert!(sim.despawn(cast[3]));
        sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
        follow_all(&mut actors, &mut world, &sim, &cast);
        assert_eq!(actors.fighter_count(), 7);
        assert_eq!(actors.entity(3), stays);
        assert_eq!(actors.place_of_entity(leaving), None);
        for place in 0..actors.fighter_count() {
            assert_eq!(actors.place_of_entity(actors.entity(place)), Some(place));
        }
        assert!(world.get_entity(leaving).is_err());
        assert_eq!(actors.blades().flatten().count(), 6);
        assert_eq!(actors.blades().next(), Some(None), "the player's isn't the stage's");
    }

    #[test]
    fn forming_a_party_takes_the_bench_off_stage_without_a_step() {
        use sapphire_gameplay::replay::{PARTY_TUNING, party_moves};
        use sapphire_gameplay::{ActorSpawn, ControllerProfile, SimConfig};

        let (mut actors, mut world) = actors_on(built(), ArenaShot::Director);
        let mut sim = Simulation::new(SimConfig { max_actors: 3, ..SimConfig::default() });
        let moves = Some(sim.add_move_set(party_moves(0).unwrap()));
        let controller = Some(sim.add_controller_profile(&ControllerProfile::default()).unwrap());
        let cast = [0., 2., 4.].map(|x| {
            sim.spawn(ActorSpawn { position: x * Vec3::X, moves, controller, ..Default::default() }).unwrap()
        });
        follow_all(&mut actors, &mut world, &sim, &cast);
        assert_eq!(actors.actor_of(1), Some(cast[1]));
        let last = actors.entity(2);
        sim.form_party(&cast[..2], PARTY_TUNING).unwrap();
        follow_all(&mut actors, &mut world, &sim, &cast);
        assert_eq!(actors.fighter_count(), 2);
        assert_eq!(actors.actor_of(1), Some(cast[2]));
        assert_eq!(actors.entity(1), last);
    }

    /// With every warrior gone, as when a zone's encounter starts a new run with nobody but the player (M3 C2),
    /// the stage stands the player alone, and says so, until someone comes again.
    #[test]
    fn a_stage_with_every_warrior_gone_stands_the_player_alone() {
        let (mut actors, mut world, mut sim, cast) = fight_of(SKIRMISH_SCENARIO);
        sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
        follow_all(&mut actors, &mut world, &sim, &cast);
        for &actor in &cast[1..] {
            assert!(sim.despawn(actor));
        }
        sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
        follow_all(&mut actors, &mut world, &sim, &cast);
        assert_eq!(actors.fighter_count(), 1);
        let alone: Vec<_> =
            actors.fighters().map(|(entity, seen)| (entity, seen.map(|view| view.id))).collect();
        assert_eq!(alone, [(actors.entity(0), Some(cast[0]))]);
        assert!(actors.graph_input(0, 1.0).is_some(), "it still poses the player");
    }

    /// Who the HUD shows is the player's lock's, and everyone else standing against it has a small bar. One
    /// who falls loses theirs, and someone else coming in for the big one is a change for its trail.
    #[test]
    fn the_hud_shows_the_foe_the_player_has_and_a_bar_for_the_rest() {
        let (mut actors, mut world, mut sim, cast) = fight_of(SKIRMISH_SCENARIO);
        sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
        let came_in = follow_all(&mut actors, &mut world, &sim, &cast);
        assert_eq!(came_in, [false, false]);
        let locked = sim.actor(cast[0]).expect("alive").soft_lock.target();
        assert_eq!(actors.shown, locked);
        let values = actors.hud_values().expect("a fight");
        assert_eq!(values.enemy.map(|enemy| enemy.hp), Some(1.0));
        assert_eq!(values.others.bars(), &[1.0; 6]);

        // With nobody locked it stays on the one it has, as long as they stand.
        let mut player = actors.seen[0].expect("there");
        player.soft_lock = sapphire_gameplay::SoftLock::ON;
        actors.seen[0] = Some(player);
        let was = actors.shown.expect("one");
        let other = cast[1..].iter().copied().find(|foe| *foe != was).expect("seven of them");
        actors.shown = Some(other);
        assert_eq!(actors.foe_to_show(false), Some(other));

        let down = fallen_fighter(&mut sim, &cast);
        let place = actors.place_of(other).expect("on the stage");
        let mut fallen = actors.seen[place].expect("there");
        fallen.fighter = down;
        actors.seen[place] = Some(fallen);
        let next = actors.foe_to_show(false).expect("six more");
        assert_ne!(next, other, "it moves on to someone standing");

        actors.shown = Some(next);
        let values = actors.hud_values().expect("a fight");
        assert_eq!(values.others.bars().len(), 5, "and the fallen has no bar");
    }

    #[test]
    fn sorting_nearby_foes_keeps_each_fighters_own_size() {
        let (mut actors, mut world, mut sim, cast) = fight_of(SKIRMISH_SCENARIO);
        sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
        follow_all(&mut actors, &mut world, &sim, &cast);
        let feet = actors.fighters[0].root.position(1.0);
        let count = actors.fighters.len();
        for (place, fighter) in actors.fighters.iter_mut().enumerate().skip(1) {
            let distance = (count - place) as f32;
            fighter.root = Root::standing(feet + Vec3::Z * distance, 0.0);
            fighter.sizes.crown = 1.0 + distance;
            fighter.sizes.framed_radius = distance * 0.1;
        }
        for framed in [None, actors.framed()] {
            let nearest = actors.bystanders(framed, 1.0);
            assert!(nearest.iter().all(Option::is_some));
            for subject in nearest.into_iter().flatten() {
                let distance = subject.position.z - feet.z;
                assert!((subject.height - (1.0 + distance)).abs() < 1e-5);
                assert!((subject.radius - distance * 0.1).abs() < 1e-5);
            }
        }
    }

    /// The nearest foes stand in the shot, those who aren't who it frames: never more than it has room
    /// for, and none in a one-on-one, so a duel's framing is what it was.
    #[test]
    fn the_nearest_foes_stand_in_the_shot() {
        let (mut actors, mut world, mut sim, cast) = fight_of(SKIRMISH_SCENARIO);
        sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
        follow_all(&mut actors, &mut world, &sim, &cast);
        let framed = actors.framed();
        let kept = actors.bystanders(framed, 1.0);
        let feet = actors.fighters[0].root.position(1.0);
        let reach = |subject: &Subject| (subject.position - feet).with_y(0.0).length();
        let reaches: Vec<f32> = kept.iter().flatten().map(reach).collect();
        assert_eq!(reaches.len(), MAX_BYSTANDERS);
        assert!(reaches.windows(2).all(|pair| pair[0] <= pair[1]), "{reaches:?}");
        let framed_at = actors.fighters[framed.expect("one")].root.position(1.0);
        assert!(kept.iter().flatten().all(|subject| subject.position != framed_at));
        let furthest = reaches.last().copied().expect("some");
        for place in 1..actors.fighter_count() {
            let at = (actors.fighters[place].root.position(1.0) - feet).with_y(0.0).length();
            let shot = kept
                .iter()
                .flatten()
                .any(|subject| subject.position == actors.fighters[place].root.position(1.0));
            assert!(shot || Some(place) == framed || at >= furthest, "{place} at {at}");
        }

        let (mut actors, mut world, mut sim, cast) = fight();
        sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
        follow_all(&mut actors, &mut world, &sim, &cast);
        assert_eq!(actors.bystanders(actors.framed(), 1.0), [None; MAX_BYSTANDERS]);
    }

    /// Nobody stands to frame once the enemy's fallen, and a new fight stands it up again.
    #[test]
    fn a_fallen_enemy_stops_being_framed() {
        let (mut actors, mut world, mut sim, cast) = fight();
        sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
        follow_all(&mut actors, &mut world, &sim, &cast);
        actors.present_alone(&mut world, 1.0, None);
        assert_eq!(actors.framed(), Some(1));

        let mut fallen = actors.seen[1].expect("it's there");
        assert!(!fallen.fighter.is_defeated());
        fallen.fighter = fallen_fighter(&mut sim, &cast);
        actors.seen[1] = Some(fallen);
        actors.present_alone(&mut world, 1.0, None);
        assert_eq!(actors.framed(), None);
    }

    /// The warrior, felled through real hits: the player's fists on the fight's first thousands of
    /// ticks, from a dash attack's reach.
    fn fallen_fighter(sim: &mut Simulation, cast: &[ActorId]) -> sapphire_gameplay::Fighter {
        let mut source = sapphire_gameplay::replay::find_script("fight-back").expect("listed");
        for _ in 0..4000 {
            let actions = sapphire_gameplay::replay::ActionSource::actions(&mut source, sim.tick(), cast);
            sim.step(&actions);
            let down = cast[1..].iter().filter_map(|id| sim.actor(*id)).find(|foe| foe.fighter.is_defeated());
            if let Some(enemy) = down {
                return enemy.fighter;
            }
        }
        panic!("the script doesn't beat it any more");
    }

    /// Another run ([`RunKey`]) is a new fight: everyone stands where it says, with
    /// nothing to draw between, and the camera cuts. A replay past its end is still the same run.
    #[test]
    fn a_new_fight_stands_where_it_stands() {
        let (mut actors, mut world, mut sim, cast) = fight();
        let mut source = sapphire_gameplay::replay::find_script("fight-back").expect("listed");
        for _ in 0..200 {
            let actions = sapphire_gameplay::replay::ActionSource::actions(&mut source, sim.tick(), &cast);
            sim.step(&actions);
            follow_all(&mut actors, &mut world, &sim, &cast);
        }
        let moved = actors.fighters[0].root.position(1.0);
        assert!(moved.distance(spawns().player.position()) > 0.5, "it fought: {moved}");
        actors.follow(&sim, &cast);
        assert_eq!(actors.fighters[0].root.previous_position, moved, "the same tick again is no new fight");

        let scenario = find_scenario(&SCENARIOS, FIGHT_SCENARIO).expect("listed");
        let (fresh, cast) = scenario.start(scenario.config).expect("it starts");
        assert!(sapphire_core::alloc::is_installed(), "this regression requires counting");
        let scope = sapphire_core::alloc::AllocScope::begin();
        actors.follow(&fresh, &cast);
        let allocations = scope.counts();
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(allocations.allocations, 0, "following a new world retains camera preparation");
            assert_eq!(allocations.bytes, 0);
        }
        let start = spawns().player.position();
        assert_eq!(actors.fighters[0].root.position(0.0), start, "it doesn't slide back across the square");
        assert_eq!(actors.fighters[0].root.position(1.0), start);
        assert_eq!(actors.fighters[1].root.position(0.0), spawns().enemy.position());

        // The cut lands the view behind the player, at once, however far off it was.
        actors.drive_camera(1.0 / 60.0, Vec2::ZERO, 0.0);
        actors.present_alone(&mut world, 1.0, Some(16.0 / 9.0));
        let eye = world.resource::<OrbitCamera>().eye();
        assert!(eye.distance(start) < 8.0, "{eye} from {start}");
    }

    /// A teleport puts the player somewhere between two steps: what's drawn stands there at every
    /// `alpha`, its graph hears a cut once, and the camera lands behind it at once, as for a new fight.
    #[test]
    fn a_teleport_stands_where_it_put_them() {
        let (mut actors, mut world, mut sim, cast) = fight();
        for _ in 0..30 {
            step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);
        }
        actors.graph_input(0, 1.0);
        // The last crowd spot, clear floor 6 m from where the player starts.
        let far = Vec3::new(8.6, 0.0, 7.0);
        let place = sapphire_gameplay::Place { position: far, yaw: 1.0 };
        sim.teleport(cast[0], place).expect("the player is alive");
        sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
        actors.follow(&sim, &cast);
        let landed = sim.actor(cast[0]).expect("alive").position;
        assert!(landed.distance(far) < 0.1, "{landed}");
        assert_eq!(actors.fighters[0].root.position(0.0), landed, "nothing sweeps across the square");
        assert_eq!(actors.fighters[0].root.position(1.0), landed);
        assert!(actors.graph_input(0, 1.0).expect("a fight").cut, "its springs start over");
        assert!(!actors.graph_input(0, 1.0).expect("a fight").cut, "once");

        actors.drive_camera(1.0 / 60.0, Vec2::ZERO, 0.0);
        actors.present_alone(&mut world, 1.0, Some(16.0 / 9.0));
        let eye = world.resource::<OrbitCamera>().eye();
        assert!(eye.distance(landed) < 8.0, "{eye} from {landed}");

        // The next step draws between again.
        step_fight(&mut actors, &mut sim, &cast, Buttons::NONE);
        assert!(!actors.graph_input(0, 1.0).expect("a fight").cut);
    }

    /// A run goes on from a save's checkpoint, far from where its zone starts: the first frames, drawn before
    /// any fixed step, have the player there with the camera behind them, not on the way from the zone's start.
    #[test]
    fn a_stages_first_run_stands_where_it_starts() {
        let scenario = find_scenario(&SCENARIOS, "cart-yard").expect("listed");
        let spawns = scenario.zone_fight().expect("a zone of its own").expect("it stands").spawns;
        let start = spawns.player.position();
        let (mut sim, cast) = scenario.start(scenario.config).expect("it starts");
        let saved = sapphire_gameplay::Place { position: Vec3::new(9.0, 0.0, 10.0), yaw: 1.0 };
        sim.teleport(cast[0], saved).expect("the player is alive");
        let mut ground = built();
        ground.place.spawns = spawns;
        let (mut actors, mut world) = actors_on(ground, ArenaShot::Director);
        follow_all(&mut actors, &mut world, &sim, &cast);

        let player = sim.actor(cast[0]).expect("alive");
        assert!(player.position.distance(start) > 5.0, "far off: {} from {start}", player.position);
        for alpha in [0.0, 0.25, 1.0] {
            let root = actors.fighters[0].root;
            assert_eq!((root.position(alpha), root.yaw(alpha)), (player.position, player.yaw), "at {alpha}");
        }
        world.insert_resource(ArenaShot::Director.camera(start));
        actors.drive_camera(0.001, Vec2::ZERO, 0.0);
        actors.present_alone(&mut world, 0.0, Some(16.0 / 9.0));
        let eye = world.resource::<OrbitCamera>().eye();
        assert!(eye.distance(player.position) < 8.0, "{eye} from {}", player.position);
    }

    /// The warrior who stands in a zone before its first wave draws whoever comes first, wherever they come: it
    /// stands there at every `alpha`, its graph cut, rather than sweeping across from where it stood. The cart
    /// yard's preview is at the spawner nearest the player, and its first wave starts at another.
    #[test]
    fn a_waves_first_stands_where_it_came() {
        let scenario = find_scenario(&SCENARIOS, "cart-yard").expect("listed");
        let spawns = scenario.zone_fight().expect("a zone of its own").expect("it stands").spawns;
        let stood = spawns.enemy.position();
        let (mut sim, cast) = scenario.start(scenario.config).expect("it starts");
        let mut ground = built();
        ground.place.spawns = spawns;
        let (mut actors, mut world) = actors_on(ground, ArenaShot::Director);
        follow_all(&mut actors, &mut world, &sim, &cast);
        assert!(actors.seen[1].is_none(), "nobody's come yet");

        let yard = sapphire_gameplay::Place { position: Vec3::new(9.0, 0.0, 10.0), yaw: 0.0 };
        sim.teleport(cast[0], yard).expect("the player is alive");
        while actors.seen[1].is_none() {
            assert!(sim.tick() < 60, "the first wave comes");
            sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
            follow_all(&mut actors, &mut world, &sim, &cast);
        }
        let came = actors.seen[1].as_ref().expect("just came").position;
        assert!(came.distance(stood) > 2.0, "somewhere else: {came} and {stood}");
        assert_eq!(actors.fighters[1].root.position(0.0), came, "nothing sweeps across the yard");
        assert_eq!(actors.fighters[1].root.position(1.0), came);
        assert!(actors.graph_input(1, 1.0).expect("a fight").cut, "its springs start over");
    }

    #[test]
    fn a_frame_without_a_surface_consumes_only_that_frames_camera_input() {
        let (mut actors, mut world, _, _) = fight();
        for _ in 0..15 {
            actors.drive_camera(1.0 / 60.0, Vec2::X * 0.04, 0.1);
            actors.present_alone(&mut world, 1.0, None);
        }
        for _ in 0..2 {
            actors.drive_camera(1.0 / 120.0, Vec2::Y * 0.02, 0.05);
        }
        let camera = actors.camera.as_ref().unwrap();
        assert_eq!(camera.dt, 1.0 / 60.0);
        assert_eq!(camera.look, Vec2::Y * 0.04);
        assert_eq!(camera.zoom, 0.1);
        actors.present_alone(&mut world, 1.0, Some(1.5));
        assert_eq!(actors.camera.as_ref().unwrap().dt, 0.0);
    }

    /// Legacy recordings send pulses. Live bindings resolve both Hold and Toggle to the level
    /// that should be displayed, so a falling edge turns the rig off.
    #[test]
    fn the_lock_on_button_turns_the_directors_rig() {
        use sapphire_gameplay::{ActorActions, TickActions};
        let (mut actors, mut world, mut sim, cast) = fight();
        let mut step = |actors: &mut ArenaActors, buttons: Buttons| {
            let mut actions = TickActions::NEUTRAL;
            actions.set(cast[0], ActorActions { buttons, ..ActorActions::NEUTRAL }).expect("room");
            sim.step(&actions);
            actors.follow(&sim, &cast);
            // Content can follow the same tick again before the next step.
            actors.follow(&sim, &cast);
        };
        let wanted = |actors: &mut ArenaActors, world: &mut World| {
            for _ in 0..240 {
                actors.drive_camera(1.0 / 60.0, Vec2::ZERO, 0.0);
                actors.present_alone(world, 1.0, Some(16.0 / 9.0));
            }
            actors.camera.as_ref().expect("a director").director.weight(Rig::LockOn)
        };
        step(&mut actors, Buttons::NONE);
        assert_eq!(wanted(&mut actors, &mut world), 0.0);
        step(&mut actors, Buttons::LOCK_ON);
        step(&mut actors, Buttons::LOCK_ON);
        assert!(actors.locked_on, "held, it's one press");
        assert!(wanted(&mut actors, &mut world) > 0.99);
        step(&mut actors, Buttons::NONE);
        assert!(actors.locked_on, "it isn't held on");
        step(&mut actors, Buttons::LOCK_ON);
        assert!(!actors.locked_on);
        assert!(wanted(&mut actors, &mut world) < 0.01);

        actors.set_lock_on_level(true);
        for _ in 0..2 {
            step(&mut actors, Buttons::LOCK_ON);
            step(&mut actors, Buttons::LOCK_ON);
            assert!(wanted(&mut actors, &mut world) > 0.99);
            step(&mut actors, Buttons::NONE);
            assert!(wanted(&mut actors, &mut world) < 0.01);
        }
        step(&mut actors, Buttons::LOCK_ON);
        actors.set_lock_on_level(false);
        assert!(!actors.locked_on, "a live latch must not carry into a pulse recording");
        step(&mut actors, Buttons::NONE);
        step(&mut actors, Buttons::LOCK_ON);
        step(&mut actors, Buttons::NONE);
        assert!(actors.locked_on);
    }

    /// An ultimate's cinematic holds what the player presses, not the lock they have on: the rig is still up
    /// when the shot comes back to the fight.
    #[test]
    fn the_lock_stays_on_through_a_cinematic() {
        use sapphire_gameplay::{ActorActions, TickActions};
        use sapphire_timeline::TimelineSimulation;
        let (mut actors, _, mut sim, cast) = fight();
        actors.set_lock_on_level(true);
        let mut locked = TickActions::NEUTRAL;
        let held = ActorActions { buttons: Buttons::LOCK_ON, ..ActorActions::NEUTRAL };
        locked.set(cast[0], held).expect("room");
        let id = sim.add_timeline(TimelineSimulation { ticks: 3, beats: Vec::new() }).expect("loads");
        sim.step(&locked);
        actors.follow(&sim, &cast);
        sim.play_timeline(id).expect("plays");
        while sim.timeline_steps_held() > 0 {
            sim.step(&locked);
            actors.follow(&sim, &cast);
            assert!(actors.locked_on);
        }
        sim.step(&TickActions::NEUTRAL);
        actors.follow(&sim, &cast);
        assert!(!actors.locked_on, "let go of once the input is the player's again");
    }

    /// What a canvas is asked to draw, whatever it is.
    #[derive(Default)]
    struct Drawn(usize);

    impl Canvas for Drawn {
        fn shape(&mut self, _shape: Shape, _style: Style) {
            self.0 += 1;
        }

        fn label(&mut self, _at: Vec3, _style: Style, _text: std::fmt::Arguments<'_>) {}
    }

    /// The collider view shows the arena's set with no fight running, and through a fight the fight's
    /// own view has them: the stage adds only its spawn points, so nothing draws twice.
    #[test]
    fn the_colliders_draw_once_with_or_without_a_fight() {
        // Two for each spawn point: the player's, the enemy's and the crowd's eleven.
        const SPAWN_SHAPES: usize = 26;
        let cooked = cooked_colliders().expect("it cooks");
        let ground = ArenaGround::new(ColliderSet::read(&cooked).expect("it reads")).expect("it stands");
        let colliders = ground.world.statics().len();
        let (mut actors, world) = actors_on(ground, ArenaShot::Follow);
        let ground = &world.resource::<AloneOn>().0;

        let mut alone = Drawn::default();
        actors.draw_colliders(ground, &mut alone);
        assert_eq!(alone.0, colliders + SPAWN_SHAPES);

        let scenario = find_scenario(&SCENARIOS, SCENARIO).expect("listed");
        let (sim, cast) = scenario.start(scenario.config).expect("it starts");
        actors.follow(&sim, &cast);
        let mut beside = Drawn::default();
        actors.draw_colliders(ground, &mut beside);
        assert_eq!(beside.0, SPAWN_SHAPES);

        let mut fight = Drawn::default();
        combat_views::draw(CombatViews::COLLIDERS, &sim, &NoVisiblePose, &mut fight);
        assert!(fight.0 >= colliders, "{} shapes for {colliders} colliders", fight.0);
    }

    /// A pack from another build draws and frames another square from the one the fight stands on.
    #[test]
    fn a_pack_that_isnt_this_builds_stops_the_stage() {
        let own = cooked_colliders().expect("it cooks");
        assert!(ArenaGround::new(ColliderSet::read(&own).expect("it reads")).is_ok());

        let mut document = document();
        document.colliders[1].position[0] += 0.25;
        let bytes = document.cook().expect("it cooks").to_cooked().expect("it writes");
        assert!(matches!(
            ArenaGround::new(ColliderSet::read(&bytes).expect("it reads")),
            Err(ArenaError::StaleCook)
        ));
    }

    #[test]
    fn a_root_draws_between_its_last_two_steps() {
        let mut root = Root::at(spawns().player);
        let start = spawns().player.position();
        root.advance(start + Vec3::X, 0.5);
        assert_eq!(root.position(0.0), start);
        assert_eq!(root.position(1.0), start + Vec3::X);
        assert!(root.position(0.5).distance(start + Vec3::X * 0.5) < 1e-5);
        let drawn = root.transform(1.0);
        assert_eq!(drawn.transform_point3(Vec3::ZERO), start + Vec3::X);
        let forward = drawn.transform_vector3(Vec3::Z);
        assert!((forward - Quat::from_rotation_y(0.5) * Vec3::Z).length() < 1e-5, "{forward}");
    }
}
