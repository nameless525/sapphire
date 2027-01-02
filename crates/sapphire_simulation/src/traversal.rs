//! Traversal moves (M6 A15): a ledge in front of a fighter, found by a few casts on the tick it presses jump,
//! starts a mantle onto it or a vault over it, in place of the jump. Climbing's presses (M6 A16a): a climbable
//! face in front of it grabbed, let go of, and topped out over by a mantle. And gliding's (M6 A17): a glide opened
//! in the air high enough, and dropped. And grappling's (M6 A18): a zone's anchor in reach grappled, swung from
//! and let go of. And swimming's (M6 A19): a dive, its return to the surface, and a climb out over a side.
//!
//! # What finds a ledge
//!
//! `find_ledges` runs in [`CombatSet::Intents`](crate::CombatSet::Intents), after targeting, for every actor on
//! the field whose set names traversal moves ([`sapphire_moves::TraversalMoves`]) and that presses jump this tick,
//! grounded, with no move running and its clock moving. [`probe`] asks the collision world, in this order, and
//! stops at the first refusal:
//!
//! 1. **The face:** a ray from the axis at half the lowest ledge's height, along the facing, for the capsule's
//!    radius and [`REACH`] more. It must meet a face too steep to walk up within 45° of the facing, inclusive by
//!    a slack ([`APPROACH_COS`]).
//! 2. **The top:** a ray down where a mantle would stand, or just inside the edge for a possible running
//!    vault. It must be walkable and within the mantle heights by [`HEIGHT_SLACK`]. A ledge no higher than
//!    `step_height` and the slack is stepped, never mantled.
//! 3. **Room to rise:** the capsule cast up by that height and [`CLEARANCE`], or for a vault by its table's
//!    apex if higher.
//! 4. **The far side:** a vault needs walkable ground both just beyond the depth limit and under the landing
//!    axis. Without it the probe tries the mantle at its own standing point.
//! 5. **Room to cross:** the capsule cast at the height it rose to, and for a vault down to the landing too: to a
//!    step's height over it, or to where a steeper slope holds the capsule. A blocked arc refuses the press outright.
//!
//! A mantle takes four casts, a vault seven and a mantle after checking both far points eight. A tick with
//! no press costs none: [`crate::SimStats::ledge_casts`] counts them. Only
//! static scenery in [`Group::World`] is a ledge; the capsule's own casts meet whatever it meets.
//!
//! # What it starts
//!
//! A found ledge forces its move ([`MoveRunner::force_toward`]) aimed at where the root should arrive: on the
//! top, [`CLEARANCE`] over it, for a mantle, and on the far ground for a vault. The aim is the move's own and
//! ends with it, so the actor's [`crate::WarpTarget`] is left as it was and no later move warps toward the
//! ledge. The move's warp windows bring the table there ([`sapphire_moves::WarpWindow::max_rise`] for the
//! height) and it flies ([`sapphire_moves::MoveDrive::Flight`]). A refused press jumps as it would have, unless
//! it grabs a face. None of this enters a [`crate::TraversalMode`]: a mantle is a move.
//!
//! # Climbing (M6 A16a)
//!
//! `climb_and_glide` runs after `find_ledges`, for the same fighters (a set that names mantles, since a climb's top
//! is a mantle's), on the field, standing or defeated not, no move running or forced, clock moving:
//!
//! - **A grab:** a press of jump that no ledge took, standing or in the air, casts one ray from the hands (the
//!   capsule's top) along the facing, `radius + climb_reach` long. A static face in [`Group::Climbable`],
//!   too steep to stand on, not a ceiling and within 45° of the facing ([`APPROACH_COS`]) is grabbed: the
//!   fighter enters [`crate::TraversalMode::Climbing`] holding it ([`crate::ClimbHold`]), and the controller
//!   climbs from its next move. A face only in [`Group::World`] is never grabbed, and nor is any face once
//!   its stamina is spent, until the feet stand on the ground again. Why a press, not a run into the face: the
//!   button is one the ledges already read, so a tick with no press costs nothing, and nobody fighting beside
//!   tagged scenery climbs it by walking into it.
//! - **A let-go:** a press of jump while climbing: the fighter falls from where it hangs.
//! - **A top-out:** once the hands have reached the face's lip ([`crate::Lip::Reached`]) and the stick asks
//!   for higher, [`probe`] runs from where it hangs, as from the ground, and a ledge it finds forces the mantle
//!   for its height (the heroine's lip is about 1.6 m over her feet: `mantle_high`). The move takes the stick,
//!   which lets go of the face. A refused top-out marks the lip [`crate::Lip::Refused`], and it hangs there
//!   until it climbs down, moves along the top, or climbs on up a face that goes on there. One waits while a
//!   corner's turn carries the climber ([`crate::ClimbTurn`], M6 A16c): a top-out starts square to a face. A16a
//!   reuses the set's mantles rather than adding a
//!   `climb_top` move: a hang's top is a mantle from the feet's height, which their warp already bends to,
//!   and a new move would change every set's format for no new motion. A16b may key one for the look, with
//!   the format's bump and every replay's re-stamp that brings. A set whose numbers can't top out from a hang
//!   is refused when it compiles or cooks.
//!
//! So a grab's press costs one cast more than a ledge's probe, a let-go none, and a top-out the probe's four.
//! [`crate::SimStats::climb_casts`] counts them with the controller's.
//!
//! # Gliding (M6 A17)
//!
//! `climb_and_glide` reads a press of jump in the air too, for a fighter whose set names traversal moves (a set
//! with none never glides, so no enemy opens one by a press), once the press has grabbed no face:
//!
//! - **Opening a glide:** a press in the air, with the coyote time after a ledge spent (in it, the press jumps),
//!   rising or falling, casts one ray down from the feet, the profile's `glide_min_height` long, against static
//!   scenery in [`Group::World`]. If it meets nothing, the ground is further down than that, or there is none in
//!   reach, and the fighter enters [`crate::TraversalMode::Gliding`]: the controller sinks it and steers it from
//!   this tick's move on. Ground within the height refuses it, and the press does what it did before (nothing, in
//!   the air). Why a press, not a held button: it's the reference games' feel, where a press in the air opens the
//!   glider and another folds it, and a press is what every other traversal reads, so a tick with no press costs
//!   nothing. A spent stamina opens none until the feet stand on the ground again.
//! - **Dropping it:** a press while gliding, unless it grabs a climbable face in front of the glider (the same
//!   ray from the hands as any grab, so a glide meets a climbable wall by a press, and only for a set that
//!   climbs): the fighter falls from there, with the speed it had. A fallen glider drops at once, as a fallen
//!   climber lets go.
//!
//! So an opening press costs one cast (two for a set that climbs, whose press first looks for a face), a drop
//! none of its own (a set that climbs first looks for a face, A16a's one ray, counted in `climb_casts`), and a
//! gliding tick none of its own: [`crate::SimStats::glide_casts`] counts the opening rays. The
//! controller ends a glide on landing, when a move takes the stick and when stamina runs out.
//!
//! # Grappling (M6 A18)
//!
//! A zone's grapple anchors ([`sapphire_zone::anchors`], [`crate::SimZone::anchors`]) are points a fighter in the
//! air grapples to. `climb_and_glide` reads the press, for a fighter whose set names a grapple
//! ([`sapphire_moves::TraversalMoves::grapple`]), after a grab and before a glide:
//!
//! - **The press:** jump in the air, rising or falling, with the coyote time spent (in it, the press jumps), not
//!   climbing, whether gliding or not, once the press has grabbed no face. On the ground a press jumps, and
//!   weighs no anchor. Why the jump press and not a button of its own: it's the one every other traversal reads,
//!   so the bindings and the HUD stay, and a tick with no press costs nothing.
//! - **Which anchor:** each of the zone's is weighed by distance and angles alone, before any cast: from the
//!   hands ([`grapple_hands`], the capsule's top, as a grab's) no further than its reach, over them, in front
//!   (within [`GRAPPLE_BEARING_COS`] of the facing, square or less, which the move's warp turns to), and, for an
//!   anchor with a cone, within it. Those that pass are tried nearest first, the first by ID on a tie
//!   ([`nearest_anchors`]), at most [`GRAPPLE_RAYS`] of them: one ray from the hands toward each
//!   ([`grapple_ray`]) against static scenery ([`ledge_filter`]), stopping [`ANCHOR_CLEAR`] short of it, so the
//!   beam it hangs from doesn't hide it. The first in sight is the one, so a nearer anchor behind a pillar
//!   doesn't hide a farther one in the open. With none in sight the press is refused and goes on to a glide's,
//!   as if there were no anchors.
//! - **What it starts:** the set's grapple, forced toward the anchor's hang ([`MoveRunner::force_toward`]),
//!   the set's `grapple_hang` ([`sapphire_moves::TraversalMoves::grapple_hang`], where its table hangs by the
//!   hands) under it: a move, not a mode, so no [`TraversalMode`] is added and the checksum's layout
//!   stays. It flies ([`sapphire_moves::MoveDrive::Flight`]) and its one warp window turns her to the anchor and
//!   bends the pull's length and height to it ([`sapphire_moves::WarpWindow::max_rise`]); the swing after it is
//!   the table's own arc on past the hang, bent by nothing, and the move's end lets go at the swing's top, where
//!   she falls with no speed, as from any flown move. A move taking the stick ends a glide, so a glide's press
//!   grapples rather than drops. A party won't swap her out while it runs (the move holds an aim of its own), and
//!   a hit's reaction or a defeat ends it, as any move. It costs no stamina, and spent stamina doesn't refuse it.
//!
//! So a press weighs at most [`sapphire_zone::anchors::MAX_ANCHORS`] anchors by arithmetic and costs at most
//! [`GRAPPLE_RAYS`] rays, or none if none passes: [`crate::SimStats::grapple_casts`] counts them. A zone with no anchors costs nothing.
//!
//! # Swimming (M6 A19)
//!
//! The controller takes a fighter into the water and out of it ([`crate::TraversalMode::Swimming`], by depth: the
//! controller's docs). Its presses in the water are read here, for any fighter swimming (a set needs no traversal
//! moves to dive), and nothing else of `climb_and_glide`'s is:
//!
//! - **A climb out:** jump at the surface is `find_ledges`' press, as on the ground, from where it floats: the
//!   probe's face ray at the lowest ledge's height over its feet, its top within the mantle heights, so a pool's
//!   side up to `mantle_high`'s height over the feet held under the surface takes a mantle out over it. A press
//!   with no ledge in front does nothing: nobody jumps in water.
//! - **A dive:** dodge at the surface, with its stamina not spent, enters [`crate::TraversalMode::Diving`]; the
//!   controller swims it down toward the floor. Why dodge: no binding is added, and nobody dodges in water (a
//!   swimmer's intents are dropped by `moves`' `settle_cancels`, so no move starts).
//!   [`crate::SimStats::dives_started`] counts them.
//! - **Surfacing:** dodge or jump under the surface: back to `Swimming`, and the controller swims it up to its
//!   line. Stamina's end surfaces it too (the controller's).
//!
//! None of these casts but the climb out, whose probe is the ledge's, counted in `ledge_casts`. A party won't
//! swap a swimmer out (A16a's rule for any mode), and a defeat in the water ends the swim: `move_characters` asks
//! no water for the defeated.
//!
//! # Drawing the probes (M6 A20)
//!
//! What a press would find is presentation's to show, through the same functions the systems call, on the
//! simulation's own world between steps: [`probe_traced`] reports each cast [`probe`] makes as a [`ProbeCast`];
//! [`grab_ray`] and [`glide_ray`] are the rays a grab and a glide's opening cast, and a hold's is [`hands`] into
//! [`into_face`] of its normal for [`hand_reach`], each met through [`climbable_face`] or [`ledge_filter`]; a
//! grapple's are [`nearest_anchors`] and their [`grapple_ray`]s (M6 A18). A caller
//! casts them inside [`PhysicsWorld::uncounted_for_presentation`], so the next step's stats don't count them;
//! nothing they find reaches the simulation.
//!
//! The view that draws them, `game_combat::traversal_views` (a `dev` build's), also repeats what these systems
//! ask before they cast: who presses (`find_ledges`' and `climb_and_glide`'s gates), which mantle a height
//! takes (`mantle_for` past [`HEIGHT_SLACK`]), and the press's precedence (a ledge before a grab, a grab before a
//! grapple, a grapple before a glide). A change to any of them here changes it there.

use std::f32::consts::FRAC_1_SQRT_2;

use sapphire_ecs::prelude::*;
use sapphire_math::{Vec3, det};
use sapphire_moves::{Move, MoveSet};
use sapphire_physics::{BodyId, Group, PhysicsWorld, QueryFilter, RayHit};
use sapphire_time::SimDuration;

use crate::TraversalMode;
use crate::actions::{Buttons, Controls};
use crate::actors::ActorTable;
use crate::controller::{
    CharacterController, CharacterWorld, ControllerState, GroundMode, Lip, ResolvedProfile, actor_body,
    drop_glide, grab, in_water, let_go, open_glide, wants_up,
};
pub use crate::controller::{climbable_face, hand_reach, hands, into_face};
use crate::encounter::SimZone;
use crate::grabs::Grabs;
use crate::movement::ActorTransform;
use crate::moves::{MoveLibrary, MoveRunner};
use crate::party::Party;
use crate::resolve::Fighter;

/// How far past the capsule's side a ledge's face may be, in metres.
pub const REACH: f32 = 0.6;
/// The approach a ledge takes: its face within 45° of the facing, by the cosine, with a slack for the turn a
/// stick leaves a hair short.
pub const APPROACH_COS: f32 = FRAC_1_SQRT_2 - 1e-4;
/// How far outside the profile's mantle heights a ledge still counts, in metres, so a ledge built on a limit
/// takes it.
pub use sapphire_moves::HEIGHT_SLACK;
/// How far over a ledge's top the feet come before they go in, in metres: the root's warp target.
pub const CLEARANCE: f32 = 0.05;
/// How far past a ledge's edge, beyond the capsule's radius and two skins, a mantle stands, in metres.
pub const ON_TOP: f32 = 0.05;
/// How deep an obstacle a vault crosses, in metres from its face: the far ray looks down [`ON_TOP`] past that,
/// where the capsule's near side lands, so an obstacle up to 0.85 m deep is vaulted and a deeper one mantled.
pub const VAULT_DEPTH: f32 = 0.8;

/// How far under an anchor a grapple's pull hangs the feet by default, in metres (M6 A18): a set says its own
/// ([`sapphire_moves::TraversalMoves::grapple_hang`]); this is the heroine's.
pub use sapphire_moves::GRAPPLE_HANG;
/// The most anchors a press casts a ray to, nearest first (M6 A18): past a few hidden ones, a press gives up.
pub const GRAPPLE_RAYS: usize = 3;
/// The widest bearing off the facing an anchor is grappled at, by its cosine: in front, square or less, which the
/// grapple's warp turns to.
pub const GRAPPLE_BEARING_COS: f32 = 0.0;
/// How far short of an anchor a grapple's ray stops, in metres, so the scenery it hangs from doesn't hide it.
pub const ANCHOR_CLEAR: f32 = 0.1;

/// A zone's grapple anchor as a simulation holds it (M6 A18): the cooked one's numbers, its cone turned into a
/// heading on the simulation's own maths. Never state: the zone's digest holds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    /// The name's hash.
    pub id: u64,
    pub position: Vec3,
    /// How far from it a grappler's hands may be, in metres.
    pub reach: f32,
    /// If it's grappled from one side only: the horizontal unit heading from it toward that side, and the cosine
    /// of how far off it a grappler may be.
    pub facing: Option<(Vec3, f32)>,
}

impl Anchor {
    pub(crate) fn of(cooked: &sapphire_zone::ArchivedCookedAnchor) -> Self {
        let facing = cooked
            .facing()
            .map(|[yaw, within]| (det::direction_from_yaw(yaw.to_radians()), det::cos(within.to_radians())));
        Self {
            id: cooked.id.to_native(),
            position: Vec3::from_array(cooked.position()),
            reach: cooked.reach.to_native(),
            facing,
        }
    }

    /// How far it is from hands at `hands` facing `forward`, if they may grapple it, weighed before any cast: in
    /// its reach, over them, in front and in its cone.
    #[must_use]
    pub fn weigh(&self, hands: Vec3, forward: Vec3) -> Option<f32> {
        let to = self.position - hands;
        let distance = to.length();
        if !distance.is_finite()
            || !forward.is_finite()
            || !self.reach.is_finite()
            || self.facing.is_some_and(|(heading, within)| !heading.is_finite() || !within.is_finite())
            || distance > self.reach
            || to.y <= 0.0
        {
            return None;
        }
        let across = flat(to);
        let length = across.length();
        // Directly overhead there is no horizontal bearing. For all other bearings allow
        // the normalized direction and the cone's sine and cosine to round independently.
        const DOT_SLACK: f32 = 1e-6;
        if length > 0.0 {
            let bearing = across / length;
            if bearing.dot(flat(forward)) < GRAPPLE_BEARING_COS - DOT_SLACK {
                return None;
            }
            if let Some((heading, within)) = self.facing
                && (-bearing).dot(heading) < within - DOT_SLACK
            {
                return None;
            }
        }
        Some(distance)
    }

    /// Where a grapple's pull hangs the feet: `hang` under it, its set's
    /// [`grapple_hang`](sapphire_moves::TraversalMoves::grapple_hang).
    #[must_use]
    pub fn hang(&self, hang: f32) -> Vec3 {
        self.position - Vec3::Y * hang
    }
}

/// Where a grapple is weighed from, for a fighter whose feet are at `feet` (M6 A18): its hands, the capsule's top,
/// as a grab's.
#[must_use]
pub fn grapple_hands(profile: &ResolvedProfile, feet: Vec3) -> Vec3 {
    hands(profile, feet + profile.feet_to_center())
}

/// Of `anchors`, those hands at `hands` facing `forward` may grapple, before any cast (M6 A18): each that
/// [`Anchor::weigh`] passes, nearest first, and on a tie in the slice's order, which is by ID. A press casts to
/// the first [`GRAPPLE_RAYS`] of them. Allocates nothing: each next is a scan for the nearest past the last.
#[must_use]
pub fn nearest_anchors(anchors: &[Anchor], hands: Vec3, forward: Vec3) -> NearestAnchors<'_> {
    NearestAnchors { anchors, hands, forward, last: None }
}

/// [`nearest_anchors`]' order.
#[derive(Clone, Debug)]
pub struct NearestAnchors<'a> {
    anchors: &'a [Anchor],
    hands: Vec3,
    forward: Vec3,
    /// The last one given, by distance and index.
    last: Option<(f32, usize)>,
}

impl<'a> Iterator for NearestAnchors<'a> {
    type Item = &'a Anchor;

    fn next(&mut self) -> Option<&'a Anchor> {
        let mut best: Option<(f32, usize)> = None;
        for (index, anchor) in self.anchors.iter().enumerate() {
            let Some(distance) = anchor.weigh(self.hands, self.forward) else { continue };
            let key = (distance, index);
            let after = self.last.is_none_or(|last| key.0 > last.0 || (key.0 == last.0 && key.1 > last.1));
            let before = best.is_none_or(|best| key.0 < best.0 || (key.0 == best.0 && key.1 < best.1));
            if after && before {
                best = Some(key);
            }
        }
        self.last = best;
        best.map(|(_, index)| &self.anchors[index])
    }
}

/// A grapple's one ray (M6 A18), from `hands` toward `anchor`, stopping [`ANCHOR_CLEAR`] short: an anchor it meets
/// nothing on through [`ledge_filter`] is in sight.
#[must_use]
pub fn grapple_ray(hands: Vec3, anchor: &Anchor) -> (Vec3, Vec3, f32) {
    let to = anchor.position - hands;
    let distance = to.length();
    (hands, to / distance.max(f32::EPSILON), (distance - ANCHOR_CLEAR).max(0.0))
}

/// Which of a set's traversal moves one is (M6 A18).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraversalKind {
    Mantle,
    Vault,
    Grapple,
}

/// What a running traversal move aims at, as presentation reads it (M6 A18): where its warp brings the root, and
/// what its hands hold, from the move's own aim and the set's numbers. Never state: read from the running move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TraversalAim {
    pub kind: TraversalKind,
    /// Where the move's warp brings the root.
    pub toward: Vec3,
    /// What the hands hold. A mantle's: `toward` is [`Self::past`] beyond the ledge's edge along the face's
    /// normal and [`CLEARANCE`] over its top, as the probe stood it, so the edge is found along the face (see
    /// `body::HandsAim::points`). A grapple's: its anchor, the set's `grapple_hang` over `toward`. A vault's top isn't
    /// known from where it lands, so it has none.
    pub hold: Option<Vec3>,
    /// How far past the ledge's edge a mantle's `toward` stands, in metres, along the face's normal: 0 otherwise.
    pub past: f32,
}

impl TraversalAim {
    /// The aim of move `name` of `set`, aimed at `toward` in a root space turned `yaw`, if it's one of `traversal`'s.
    /// `profile` is the fighter's movement, as the probes read it: the set's, or the one it spawned with.
    pub(crate) fn of(
        traversal: &sapphire_moves::TraversalMoves,
        set: &MoveSet,
        name: sapphire_core::Name,
        toward: Vec3,
        yaw: f32,
        profile: Option<&ResolvedProfile>,
    ) -> Option<Self> {
        let named = |at: u32| set.move_at(at).is_some_and(|mv| mv.name() == name);
        let kind = if traversal.mantles.iter().any(|mantle| named(mantle.at)) {
            TraversalKind::Mantle
        } else if traversal.vault.is_some_and(named) {
            TraversalKind::Vault
        } else if traversal.grapple.is_some_and(named) {
            TraversalKind::Grapple
        } else {
            return None;
        };
        let (hold, past) = match kind {
            // The probe stands the root this far past the edge it found, `CLEARANCE` over the top. Square ahead
            // of the move's frame is where the edge is if the approach was square: `body::HandsAim::points` finds
            // it along the face's own normal.
            TraversalKind::Mantle => {
                let p = profile?.authored();
                let past = p.radius + 2.0 * p.skin + ON_TOP;
                (Some(toward - det::direction_from_yaw(yaw) * past - Vec3::Y * CLEARANCE), past)
            }
            TraversalKind::Vault => (None, 0.0),
            TraversalKind::Grapple => (Some(toward + Vec3::Y * traversal.grapple_hang), 0.0),
        };
        Some(Self { kind, toward, hold, past })
    }
}

/// What a probe found in front of a fighter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ledge {
    pub kind: LedgeKind,
    /// The top's height over the feet, in metres.
    pub height: f32,
    /// Where the move's warp brings the root: on the top for a mantle, on the far ground for a vault.
    pub target: Vec3,
}

/// Which move a ledge takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LedgeKind {
    Mantle,
    Vault,
}

/// Why a press found nothing to mantle or vault: it jumps instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// No face in reach, or one gentle enough to walk up.
    NoFace,
    /// A face further than 45° from the facing.
    Approach,
    /// No walkable top within the mantle's heights over the face's edge.
    Height,
    /// Something in the way of the rise, of going in, or of crossing.
    NoRoom,
}

/// The traversal moves' counters, deterministic but not state: nothing reads them back.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TraversalStats {
    pub(crate) ledge_casts: u64,
    pub(crate) mantles_started: u64,
    pub(crate) vaults_started: u64,
    pub(crate) ledges_refused: u64,
    pub(crate) climb_casts: u64,
    pub(crate) climbs_started: u64,
    pub(crate) climb_top_outs: u64,
    pub(crate) glide_casts: u64,
    pub(crate) glides_started: u64,
    pub(crate) grapple_casts: u64,
    pub(crate) grapples_started: u64,
    pub(crate) grapples_refused: u64,
    pub(crate) dives_started: u64,
}

/// What a ledge's rays and a glide's opening ray meet: static scenery is a ledge; characters and blockers aren't.
#[must_use]
pub fn ledge_filter() -> QueryFilter {
    QueryFilter::new(Group::World.mask())
}

const fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

/// A press's grab ray (M6 A20) for a fighter whose feet are at `feet`, facing `yaw`: from its hands along its
/// facing, as far as they reach. What `climb_and_glide` casts through [`climbable_face`], and a view draws.
#[must_use]
pub fn grab_ray(profile: &ResolvedProfile, feet: Vec3, yaw: f32) -> (Vec3, Vec3, f32) {
    let center = feet + profile.feet_to_center();
    (hands(profile, center), det::direction_from_yaw(yaw), hand_reach(profile))
}

/// A glide's opening ray (M6 A20) for a fighter whose feet are at `feet`: straight down for the profile's
/// `glide_min_height`. A press opens a glide only when it meets nothing through [`ledge_filter`].
#[must_use]
pub fn glide_ray(profile: &ResolvedProfile, feet: Vec3) -> (Vec3, Vec3, f32) {
    (feet, Vec3::NEG_Y, profile.authored().glide_min_height)
}

/// One cast a ledge's [`probe`] made, as [`probe_traced`] reports it (M6 A20): what a view draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ProbeCast {
    /// A ray from `from` along `direction` (a unit long) for `reach`, and where it met a ledge's scenery, if it did.
    Ray { from: Vec3, direction: Vec3, reach: f32, hit: Option<Vec3> },
    /// The fighter's own capsule, offset by `lift` from where it stands and swept along `direction` (a unit long,
    /// or zero when `reach` is) for `reach`, and whether it had the room.
    Capsule { lift: Vec3, direction: Vec3, reach: f32, clear: bool },
}

/// Looks for a ledge in front of a fighter whose feet are at `feet`, facing `yaw` and moving at `velocity`:
/// see the [module docs](self). `vault_apex` is how high its set's vault lifts the root, if it has one. Adds
/// each cast it makes to `casts`, refused or not.
#[allow(clippy::too_many_arguments, reason = "a probe reads the fighter's whole standing")]
pub fn probe(
    world: &PhysicsWorld,
    body: BodyId,
    feet: Vec3,
    yaw: f32,
    velocity: Vec3,
    profile: &ResolvedProfile,
    vault_apex: Option<f32>,
    casts: &mut u32,
) -> Result<Ledge, Refused> {
    probe_traced(world, body, feet, yaw, velocity, profile, vault_apex, casts, &mut |_| {})
}

/// [`probe`], telling `trace` of each cast as it makes it, in order: for a view of the probes (M6 A20), which runs it
/// on the simulation's world between steps inside [`PhysicsWorld::uncounted_for_presentation`]. What it finds is
/// what [`probe`] would.
#[allow(clippy::too_many_arguments, reason = "a probe reads the fighter's whole standing")]
pub fn probe_traced(
    world: &PhysicsWorld,
    body: BodyId,
    feet: Vec3,
    yaw: f32,
    velocity: Vec3,
    profile: &ResolvedProfile,
    vault_apex: Option<f32>,
    casts: &mut u32,
    trace: &mut impl FnMut(ProbeCast),
) -> Result<Ledge, Refused> {
    let p = profile.authored();
    let forward = det::direction_from_yaw(yaw);
    let lowest = p.mantle_min_height.max(p.step_height);
    let highest = p.mantle_max_height;

    *casts += 1;
    let knee = feet + Vec3::Y * (lowest * 0.5);
    let reach = p.radius + REACH;
    let face = world.cast_ray(knee, forward, reach, &ledge_filter());
    trace(ProbeCast::Ray { from: knee, direction: forward, reach, hit: face.map(|face| face.point) });
    let face = face.ok_or(Refused::NoFace)?;
    let into = flat(-face.normal).try_normalize().ok_or(Refused::NoFace)?;
    if profile.walkable(face.normal) {
        return Err(Refused::NoFace);
    }
    if forward.dot(into) < APPROACH_COS {
        return Err(Refused::Approach);
    }

    let edge = flat(face.point);
    let past = p.radius + 2.0 * p.skin + ON_TOP;
    let above = highest + HEIGHT_SLACK + CLEARANCE;
    let mut probe = LedgeProbe { world, body, feet, profile, casts, trace };
    let top = |probe: &mut LedgeProbe<'_, _>, at| {
        let height = above - probe.down(at, above, above - lowest * 0.5)?.distance;
        (height >= p.mantle_min_height - HEIGHT_SLACK
            && height > p.step_height + HEIGHT_SLACK
            && height <= highest + HEIGHT_SLACK)
            .then_some(height)
    };

    // A vault needn't have room to stand on the obstacle. Measure its height just inside the face.
    let running = flat(velocity).length() >= p.walk_speed + (p.run_speed - p.walk_speed) * 0.5;
    if let Some(apex) = vault_apex.filter(|_| running)
        && let Some(height) = top(&mut probe, edge + into * ON_TOP)
        && height <= p.vault_max_height + HEIGHT_SLACK
    {
        let lift = height + CLEARANCE;
        let rise = Vec3::Y * lift.max(apex);
        probe.room(Vec3::ZERO, rise)?;

        // Allow a millimetre at the inclusive depth limit so a ray right on the back edge can't hit it.
        let near = edge + into * (VAULT_DEPTH + ON_TOP + 0.001);
        let beyond = edge + into * (VAULT_DEPTH + past);
        let limit = feet.y + height - lowest + HEIGHT_SLACK;
        let reach = lift + p.step_height;
        if probe.down(near, lift, reach).is_some_and(|hit| hit.point.y <= limit)
            && let Some(landing) = probe.down(beyond, lift, reach).filter(|hit| hit.point.y <= limit)
        {
            let across = beyond - flat(feet);
            probe.room(rise, across)?;
            // Keep the measured world-space height. Converting it to an offset and back
            // can move the warp target even on a level floor.
            let target = landing.point;
            // On a slope or by a kerb the capsule meets the ground beside its axis, above the point under it. Up to a
            // step's height that's ground to stand on, and what it meets higher is in the way.
            let beside = (p.radius * (1.0 / landing.normal.y - 1.0)).max(p.step_height);
            probe.room(rise + across, Vec3::Y * (target.y + beside - feet.y) - rise)?;
            return Ok(Ledge { kind: LedgeKind::Vault, height, target });
        }
    }

    let stand = edge + into * past;
    let height = top(&mut probe, stand).ok_or(Refused::Height)?;
    let lift = Vec3::Y * (height + CLEARANCE);
    probe.room(Vec3::ZERO, lift)?;
    probe.room(lift, stand - flat(feet))?;
    let target = Vec3::new(stand.x, feet.y + lift.y, stand.z);
    Ok(Ledge { kind: LedgeKind::Mantle, height, target })
}

/// The remaining casts after finding a face. All use the same feet and record the same geometry for the view.
struct LedgeProbe<'a, F> {
    world: &'a PhysicsWorld,
    body: BodyId,
    feet: Vec3,
    profile: &'a ResolvedProfile,
    casts: &'a mut u32,
    trace: &'a mut F,
}

impl<F: FnMut(ProbeCast)> LedgeProbe<'_, F> {
    /// Walkable support below the ray origin. Starting inside a solid is never a top.
    fn down(&mut self, at: Vec3, above: f32, reach: f32) -> Option<RayHit> {
        let from = Vec3::new(at.x, self.feet.y + above, at.z);
        *self.casts += 1;
        let hit = self.world.cast_ray(from, Vec3::NEG_Y, reach, &ledge_filter());
        (self.trace)(ProbeCast::Ray { from, direction: Vec3::NEG_Y, reach, hit: hit.map(|hit| hit.point) });
        hit.filter(|hit| hit.distance > 0.0 && self.profile.walkable(hit.normal))
    }

    fn room(&mut self, lift: Vec3, travel: Vec3) -> Result<(), Refused> {
        *self.casts += 1;
        let reach = travel.length();
        let clear = matches!(self.world.cast_body(self.body, lift, travel, reach), Ok(None));
        let direction = travel.try_normalize().unwrap_or(Vec3::ZERO);
        (self.trace)(ProbeCast::Capsule { lift, direction, reach, clear });
        if clear { Ok(()) } else { Err(Refused::NoRoom) }
    }
}

/// How high a vault's table lifts the root over where it starts: the room it needs over the fighter, and what
/// [`probe`]'s `vault_apex` asks.
#[must_use]
pub fn vault_apex(vault: &Move) -> f32 {
    vault.tables.root_samples().iter().fold(0.0, |apex, sample| det::max(apex, sample.translation[1]))
}

/// [`crate::CombatSet::Intents`], after targeting: a press of jump in front of a ledge starts a mantle or a
/// vault. See the [module docs](self).
#[allow(clippy::type_complexity, reason = "a system's query reads as what it touches")]
pub(crate) fn find_ledges(
    table: Res<'_, ActorTable>,
    (party, grabs): (Res<'_, Party>, Res<'_, Grabs>),
    library: Res<'_, MoveLibrary>,
    characters: Res<'_, CharacterWorld>,
    mut stats: ResMut<'_, TraversalStats>,
    mut actors: Query<
        '_,
        '_,
        (&Controls, &EntityClock, &mut MoveRunner, &CharacterController, &ActorTransform, &Fighter),
    >,
) {
    for (id, entity) in table.iter() {
        let Ok((controls, clock, mut runner, controller, transform, fighter)) = actors.get_mut(entity) else {
            continue;
        };
        if !controls.pressed().contains(Buttons::JUMP)
            || party.is_off_field(id)
            || fighter.is_defeated()
            || runner.is_running()
            || runner.forced.is_some()
            || grabs.is_held(id)
            || !(controller.state.mode == GroundMode::Grounded
                || controller.state.traversal == TraversalMode::Swimming)
            || clock.0.last_delta() == SimDuration::ZERO
        {
            continue;
        }
        let Some(set) = runner.set() else { continue };
        let Some(moves) = library.current(set).and_then(|current| current.traversal().map(|t| (current, t)))
        else {
            continue;
        };
        let Some(spawned) = controller.profile().and_then(|profile| characters.profile(profile)) else {
            continue;
        };
        let profile = library.movement(set).unwrap_or(spawned);
        let (current, traversal) = moves;
        let mut casts = 0;
        let found = probe(
            characters.physics(),
            actor_body(id),
            transform.position,
            transform.yaw,
            controller.state.velocity,
            profile,
            traversal.vault.and_then(|at| current.move_at(at)).map(vault_apex),
            &mut casts,
        );
        stats.ledge_casts += u64::from(casts);
        let chosen = found.ok().and_then(|ledge| {
            let at = match ledge.kind {
                LedgeKind::Mantle => traversal.mantle_for(ledge.height - HEIGHT_SLACK)?,
                LedgeKind::Vault => traversal.vault?,
            };
            Some((ledge, current.move_at(at)?.name()))
        });
        let Some((ledge, name)) = chosen else {
            stats.ledges_refused += 1;
            continue;
        };
        // The move holds the ledge's point as its own aim, so nothing after it warps toward the ledge.
        runner.force_toward(name, ledge.target);
        match ledge.kind {
            LedgeKind::Mantle => stats.mantles_started += 1,
            LedgeKind::Vault => stats.vaults_started += 1,
        }
    }
}

/// [`crate::CombatSet::Intents`], after [`find_ledges`]: a press of jump grabs a climbable face in front of a
/// fighter or lets go of the one it holds, and a climber at a face's top tops out; a press in the air that grabs
/// nothing grapples an anchor in reach (M6 A18), or else opens a glide or drops it. See the [module docs](self).
#[allow(clippy::type_complexity, reason = "a system's query reads as what it touches")]
pub(crate) fn climb_and_glide(
    table: Res<'_, ActorTable>,
    (party, grabs): (Res<'_, Party>, Res<'_, Grabs>),
    library: Res<'_, MoveLibrary>,
    characters: Res<'_, CharacterWorld>,
    zone: Option<Res<'_, SimZone>>,
    mut stats: ResMut<'_, TraversalStats>,
    mut actors: Query<
        '_,
        '_,
        (&Controls, &EntityClock, &mut MoveRunner, &mut CharacterController, &ActorTransform, &Fighter),
    >,
) {
    for (id, entity) in table.iter() {
        let Ok((controls, clock, mut runner, mut controller, transform, fighter)) = actors.get_mut(entity)
        else {
            continue;
        };
        if fighter.is_defeated() && controller.state.climb.is_some() {
            // A fallen climber lets go at once, whatever drives its fall, so nothing waits on it to.
            let_go(&mut controller.state);
            continue;
        }
        if fighter.is_defeated() && controller.state.traversal == TraversalMode::Gliding {
            // A fallen glider drops, as a fallen climber lets go.
            drop_glide(&mut controller.state);
            continue;
        }
        if party.is_off_field(id)
            || fighter.is_defeated()
            || runner.is_running()
            || runner.forced.is_some()
            || grabs.is_held(id)
            || clock.0.last_delta() == SimDuration::ZERO
        {
            continue;
        }
        let pressed = controls.pressed().contains(Buttons::JUMP);
        if in_water(controller.state.traversal) {
            swim_press(controls.pressed(), &characters, &library, &runner, &mut controller, &mut stats);
            continue;
        }
        let Some(hold) = controller.state.climb else {
            let free = matches!(controller.state.traversal, TraversalMode::None | TraversalMode::Gliding);
            let anchors = zone.as_deref().map_or(&[][..], SimZone::anchors);
            if pressed
                && free
                && !grab_ahead(&characters, &library, &runner, &mut controller, transform, &mut stats)
                && !grapple_press(
                    &characters,
                    &library,
                    anchors,
                    &mut runner,
                    &controller,
                    transform,
                    &mut stats,
                )
            {
                glide_press(&characters, &library, &runner, &mut controller, transform, &mut stats);
            }
            continue;
        };
        if pressed {
            let_go(&mut controller.state);
            continue;
        }
        // A top-out waits for a corner's turn to end (M6 A16c): it starts square to a face.
        if hold.turn.is_some()
            || hold.lip != Lip::Reached
            || !wants_up(controls.current.stick.to_vec2(), &hold)
        {
            continue;
        }
        let Some((profile, traversal, current)) = climber(&characters, &library, &runner, &controller) else {
            continue;
        };
        let mut casts = 0;
        let found = probe(
            characters.physics(),
            actor_body(id),
            transform.position,
            transform.yaw,
            Vec3::ZERO,
            profile,
            None,
            &mut casts,
        );
        stats.climb_casts += u64::from(casts);
        let mantle = found.ok().filter(|ledge| ledge.kind == LedgeKind::Mantle).and_then(|ledge| {
            let at = traversal.mantle_for(ledge.height - HEIGHT_SLACK)?;
            Some((ledge, current.move_at(at)?.name()))
        });
        match mantle {
            Some((ledge, name)) => {
                // The mantle takes the stick, which lets go of the face as it starts.
                runner.force_toward(name, ledge.target);
                stats.climb_top_outs += 1;
            }
            None => {
                if let Some(hold) = &mut controller.state.climb {
                    hold.lip = Lip::Refused;
                }
            }
        }
    }
}

/// What a fighter climbs by, if it climbs: its numbers, its set's traversal moves and the set.
fn climber<'a>(
    characters: &'a CharacterWorld,
    library: &'a MoveLibrary,
    runner: &MoveRunner,
    controller: &CharacterController,
) -> Option<(&'a ResolvedProfile, &'a sapphire_moves::TraversalMoves, &'a MoveSet)> {
    let set = runner.set()?;
    let current = library.current(set)?;
    let traversal = current.traversal().filter(|traversal| !traversal.mantles.is_empty())?;
    let spawned = characters.profile(controller.profile()?)?;
    Some((library.movement(set).unwrap_or(spawned), traversal, current))
}

/// A press's grab: the face along the facing, from the hands. Counts its cast, grabbed or not, and says whether it
/// grabbed.
fn grab_ahead(
    characters: &CharacterWorld,
    library: &MoveLibrary,
    runner: &MoveRunner,
    controller: &mut CharacterController,
    transform: &ActorTransform,
    stats: &mut TraversalStats,
) -> bool {
    let Some((profile, ..)) = climber(characters, library, runner, controller) else { return false };
    if spent(profile, &controller.state) {
        return false;
    }
    let (from, forward, reach) = grab_ray(profile, transform.position, transform.yaw);
    stats.climb_casts += 1;
    let Some(face) = climbable_face(characters.physics(), profile, from, forward, reach) else {
        return false;
    };
    if forward.dot(into_face(face.normal)) < APPROACH_COS {
        return false;
    }
    grab(&mut controller.state, face.normal);
    stats.climbs_started += 1;
    true
}

/// Whether a fighter's stamina is spent, so it can neither grab a face, open a glide nor dive.
fn spent(profile: &ResolvedProfile, state: &ControllerState) -> bool {
    profile.stamina().is_some_and(|stamina| state.stamina_spent >= stamina)
}

/// A press in the air that grabbed nothing (M6 A18): the best anchor in reach that is in sight, of the first
/// [`GRAPPLE_RAYS`], starts the set's grapple toward it. Counts its rays and what it refused, and says whether it
/// started.
fn grapple_press(
    characters: &CharacterWorld,
    library: &MoveLibrary,
    anchors: &[Anchor],
    runner: &mut MoveRunner,
    controller: &CharacterController,
    transform: &ActorTransform,
    stats: &mut TraversalStats,
) -> bool {
    let state = &controller.state;
    if anchors.is_empty() || state.mode != GroundMode::Airborne || state.coyote > SimDuration::ZERO {
        return false;
    }
    let Some(set) = runner.set() else { return false };
    let Some(current) = library.current(set) else { return false };
    let grapple = current.traversal().and_then(|traversal| traversal.grapple);
    let Some(name) = grapple.and_then(|at| current.move_at(at)).map(Move::name) else { return false };
    let Some(spawned) = controller.profile().and_then(|profile| characters.profile(profile)) else {
        return false;
    };
    let profile = library.movement(set).unwrap_or(spawned);
    let hang = current.traversal().map_or(GRAPPLE_HANG, |traversal| traversal.grapple_hang);
    let hands = grapple_hands(profile, transform.position);
    let forward = det::direction_from_yaw(transform.yaw);
    for anchor in nearest_anchors(anchors, hands, forward).take(GRAPPLE_RAYS) {
        stats.grapple_casts += 1;
        let (from, toward, length) = grapple_ray(hands, anchor);
        if characters.physics().cast_ray(from, toward, length, &ledge_filter()).is_none() {
            // The move holds the hang as its own aim, so nothing after it warps toward the anchor.
            runner.force_toward(name, anchor.hang(hang));
            stats.grapples_started += 1;
            return true;
        }
    }
    stats.grapples_refused += 1;
    false
}

/// A swimmer's press (M6 A19): dodge at the surface dives, unless its stamina is spent; jump or dodge under it
/// surfaces. Jump at the surface was the ledge probe's ([`find_ledges`]). Casts nothing.
fn swim_press(
    pressed: Buttons,
    characters: &CharacterWorld,
    library: &MoveLibrary,
    runner: &MoveRunner,
    controller: &mut CharacterController,
    stats: &mut TraversalStats,
) {
    match controller.state.traversal {
        TraversalMode::Swimming if pressed.contains(Buttons::DODGE) => {
            let spawned = controller.profile().and_then(|profile| characters.profile(profile));
            let profile = runner.set().and_then(|set| library.movement(set)).or(spawned);
            if profile.is_some_and(|profile| !spent(profile, &controller.state)) {
                controller.state.traversal = TraversalMode::Diving;
                stats.dives_started += 1;
            }
        }
        TraversalMode::Diving if pressed.contains(Buttons::DODGE) || pressed.contains(Buttons::JUMP) => {
            controller.state.traversal = TraversalMode::Swimming;
        }
        _ => {}
    }
}

/// A press that grabbed nothing: in a glide it drops it, and in the air high enough, for a set that names
/// traversal moves, it opens one. Counts the opening's ray.
fn glide_press(
    characters: &CharacterWorld,
    library: &MoveLibrary,
    runner: &MoveRunner,
    controller: &mut CharacterController,
    transform: &ActorTransform,
    stats: &mut TraversalStats,
) {
    let state = &controller.state;
    if state.traversal == TraversalMode::Gliding {
        drop_glide(&mut controller.state);
        return;
    }
    if state.mode != GroundMode::Airborne || state.coyote > SimDuration::ZERO {
        return;
    }
    let Some(set) = runner.set() else { return };
    if library.current(set).and_then(MoveSet::traversal).is_none() {
        return;
    }
    let Some(spawned) = controller.profile().and_then(|profile| characters.profile(profile)) else { return };
    let profile = library.movement(set).unwrap_or(spawned);
    if spent(profile, &controller.state) {
        return;
    }
    stats.glide_casts += 1;
    let (from, down, height) = glide_ray(profile, transform.position);
    if characters.physics().cast_ray(from, down, height, &ledge_filter()).is_some() {
        return;
    }
    open_glide(&mut controller.state, profile);
    stats.glides_started += 1;
}

#[test]
fn grapple_scoring_rejects_nonfinite_spatial_inputs() {
    let anchor = Anchor { id: 1, position: Vec3::Y, reach: 2.0, facing: None };
    assert_eq!(anchor.weigh(Vec3::ZERO, Vec3::Z), Some(1.0));
    assert_eq!(anchor.weigh(Vec3::new(f32::NAN, 0.0, 0.0), Vec3::Z), None);
    assert_eq!(anchor.weigh(Vec3::ZERO, Vec3::splat(f32::INFINITY)), None);
}
