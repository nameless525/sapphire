//! A clip playing on a character (M2 N2): `--clip`, one clip with nothing choosing, which contact
//! sheets and benches want. A game's characters play a graph (N3, [`crate::anim_graph`]).
//!
//! - **[`ClipPlayer`]** is a component: a character's [`CharacterPose`], where the clip started on
//!   its [`EntityClock`], and which joints its [`Figure`] follows. A character without one holds
//!   whatever [`RenderPose`] it has, and nothing here touches it.
//! - **Time is the owner's.** A character's position comes from its clock's presented time
//!   ([`LocalClock::presented_ticks`](sapphire_time::LocalClock::presented_ticks)): `alpha` of the
//!   way from its previous fixed step to its latest, where transforms draw. A clock that didn't
//!   advance (hitstop, pause) gives the position it gave before, and a position already drawn is
//!   not evaluated again: the [`RenderPose`] isn't written, so it isn't extracted and the renderer
//!   doesn't skin. Hitstop freezes a pose at no cost, as it does the turntable.
//! - **A frame's work** ([`Evaluation`]) writes only the character's own components: the pose and morph
//!   weights that `Extract` sends when they change, and what follows the skeleton every frame: its
//!   [`Figure`] (the head and feet that its light rig, face basis, shadow and capsule AO read), its
//!   light rig's head, and its transform by the clip's root motion. See `Scene::animate`.
//! - **Looping** is this harness's: the position wraps at the clip's end, and root motion starts
//!   over with it, so a loop's first frame teleports back, which resets the springs. A graph (N3)
//!   chooses what plays next.
//! - **Spring bones** ([`SpringBones`], M2 N5) live beside the pose and have their own key: they run
//!   whenever their clock moved, whether or not the clip's position did, so hair goes on settling
//!   after a clip holds, until it has stopped. Their time is the pose's too, presented time, so hair
//!   never leads the body. They sleep off screen and past the tier's distance ([`SpringView`]), and
//!   coming back starts from the pose. `--springs off` leaves them out.
//! - **Sharing the budget** (M5 C2): a frame with several characters enters each in its [`SpringView`]
//!   by a [`SpringKey`], its role and place. The one on field steps every frame; the others take turns
//!   in a fixed rotation by the frame's count, as many a frame as the tier's [`StaggerQuality`] says, and
//!   wait between ([`SpringPace`]). A scene with one character schedules it as before.
//! - **A floor** (M5 C2): a character with IK lays its springs and cloth on the ground its feet's probes
//!   find, under the lower foot ([`IkDriver`]'s `spring_floor`), while it's grounded and its feet show.
//!   No ground found, or no IK, is no floor. `--spring-floor off` leaves it out.
//! - **IK** ([`IkDriver`], `--ik on`, M2 N4) runs between sampling and `finish`, so the rig's helpers
//!   and the springs follow it, and everything [`Figure`] reads does too. It has a say in what's
//!   evaluated at all.

use std::time::Duration;

use sapphire_anim::{
    ArchivedClip, CharacterPose, SPRING_TICK_HZ, SpringBones, SpringFrame, SpringPace, SpringWork,
    StaggerQuality, Substeps, root_motion,
};
use sapphire_ecs::prelude::*;
use sapphire_math::{Affine3A, Frustum, Mat4, Sphere, Vec3};
use sapphire_ragdoll::{RagdollQuality, RagdollWork};
use sapphire_render::quality::TierId;
use sapphire_render::{CameraData, WindField};
use sapphire_time::{Stopwatch, TICK_HZ};
use sapphire_world::light_rig::CharacterLightRig;

use crate::extract::{RenderPose, RenderTransform};
use crate::ik::IkDriver;
use crate::lookdev::FigureJoints;
use crate::ragdolls::{RagdollDriver, RagdollSlots};
use crate::scene::Figure;

/// How a fight's springs run and enter, for the sandbox's `--spring-interval`, `--spring-close` and
/// `--spring-entry` (M6 J1).
pub use sapphire_anim::{ClearanceMeasures, ClearanceSchedule, ClearanceSearch, SpringEntry, SpringQuality};

const _: () = assert!(SPRING_TICK_HZ == TICK_HZ, "springs count the ticks clocks do");

/// How far from the middle of its body a character's hair and limbs can reach, in meters: what it
/// takes to be off screen. Hair that wakes as this sphere reaches the frame starts out of sight.
pub(crate) const CHARACTER_REACH: f32 = 1.5;

/// The air springs lean into this frame (M6 Y3): the last frame's wind field, which the frame's packet resolved
/// from the zone's wind, the weather's over it and the volumes chosen for the camera, at this frame's presented
/// time. A frame poses its characters before it writes its packet, so the field is one frame old, and the gusts
/// and turbulence are on time. Each character with chains that lean into it samples it once, at the middle of its
/// body ([`SpringView::air`]). Calm, as a scene starts and as `--spring-wind off` keeps it, the springs step as they
/// did before the wind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringAir {
    field: WindField,
    seconds: f64,
}

impl SpringAir {
    /// No air.
    pub const CALM: Self = Self { field: WindField::CALM, seconds: 0.0 };

    /// `field` at `seconds` of presentation time (`FramePacket::time_seconds`'s clock).
    #[must_use]
    pub fn new(field: WindField, seconds: f64) -> Self {
        Self { field, seconds }
    }

    /// The air at `position` in the world.
    #[must_use]
    pub fn at(&self, position: Vec3) -> Vec3 {
        if self.field == WindField::CALM { Vec3::ZERO } else { self.field.sample(position, self.seconds) }
    }

    /// The air `springs` lean into, for a character standing as `transform` and `figure` say: the air at the
    /// middle of its body, sampled only for springs with a chain that leans into it, and zero for the rest.
    pub(crate) fn on(&self, springs: &SpringBones, transform: &Mat4, figure: &Figure) -> Vec3 {
        if springs.wind_chains() == 0 {
            return Vec3::ZERO;
        }
        self.at(transform.transform_point3((figure.head + figure.feet) * 0.5))
    }
}

impl Default for SpringAir {
    fn default() -> Self {
        Self::CALM
    }
}

/// Where a stand playing on a clock of its own stands this frame, for [`ClipPlayer::pose_at`] (M5 L10).
#[derive(Clone, Copy, Debug)]
pub(crate) struct StandFrame {
    /// Its clock, in ticks.
    pub(crate) ticks: f64,
    pub(crate) world_from_model: Mat4,
    /// Its springs' sub-steps, and how often their clearance solves ([`SpringBones::set_clearance_interval`])
    /// and spreads and searches a solve ([`SpringBones::set_clearance_schedule`], M6 J1b;
    /// [`SpringBones::set_clearance_search`], M6 J1d).
    pub(crate) substeps: Substeps,
    pub(crate) clearance: Option<u32>,
    pub(crate) schedule: ClearanceSchedule,
    pub(crate) search: ClearanceSearch,
    /// How its springs enter ([`SpringBones::set_entry`], M6 J1).
    pub(crate) entry: SpringEntry,
    /// The air it stands in (M6 Y3, [`SpringFrame::wind`]).
    pub(crate) wind: Vec3,
}

impl StandFrame {
    /// A stand at `ticks` of its clock, placed by `world_from_model`, as `quality` runs springs with its
    /// camera `reach` off: the tier's sub-steps and its clearance as close as the camera stands. It enters
    /// settled by solving whatever the tier: its first frame is a close-up of the one character, where a
    /// seeded entry's strands would lie through the shirt until their ticks (M6 J1).
    pub(crate) fn new(ticks: f64, world_from_model: Mat4, quality: &SpringQuality, reach: f32) -> Self {
        Self {
            ticks,
            world_from_model,
            substeps: quality.substeps,
            clearance: quality.clearance.interval_at(reach),
            schedule: quality.clearance.schedule,
            search: quality.clearance.search,
            entry: SpringEntry::Settle,
            wind: Vec3::ZERO,
        }
    }

    /// The same stand in air `wind`.
    pub(crate) fn in_air(self, wind: Vec3) -> Self {
        Self { wind, ..self }
    }
}

/// How a tier runs springs.
pub fn spring_quality(tier: TierId) -> SpringQuality {
    match tier {
        TierId::DesktopHigh => SpringQuality::DESKTOP_HIGH,
        TierId::DesktopLow => SpringQuality::DESKTOP_LOW,
        TierId::MobileHigh => SpringQuality::MOBILE,
        TierId::MobileLow => SpringQuality::MOBILE_LOW,
    }
}

/// Whether a new lap of `clip` jumps the character: a run in place, as KayKit's are, doesn't, so its hair
/// swings on through the loop.
fn loop_teleports(clip: &ArchivedClip) -> bool {
    /// How far counts as a jump, in meters and radians.
    const JUMP: f32 = 0.01;
    let end = f32::from(clip.ticks.to_native());
    root_motion(clip, 0.0).zip(root_motion(clip, end)).is_some_and(|(start, end)| {
        start.translation.distance(end.translation) > JUMP
            || start.rotation.angle_between(end.rotation) > JUMP
    })
}

/// What a character is to the frame's secondary motion (M5 C2), most important first: what decides
/// whether it steps every frame or takes turns, and in what order it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SpringRole {
    /// The one the player controls, whom the camera follows: steps every frame, with the clearance pass.
    OnField,
    /// The party's others.
    Party,
    Enemy,
    /// Townsfolk and passers-by.
    Ambient,
}

/// Where a character stands in the frame's rotation: its role, then its place among the role's (a
/// roster's index, a party slot), never a pointer, a hash or the order it arrived in. Keys sort by role,
/// then place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SpringKey {
    pub role: SpringRole,
    pub place: u32,
}

impl SpringKey {
    /// The on-field character: a scene with one character schedules it as before.
    pub const LEAD: Self = Self { role: SpringRole::OnField, place: 0 };

    pub const fn new(role: SpringRole, place: u32) -> Self {
        Self { role, place }
    }
}

/// How many characters besides the one on field can take turns in a frame's rotation. Past it, the
/// least important sleep, whatever order they were entered in.
pub const MAX_TAKING_TURNS: usize = 32;

/// Who steps this frame (M5 C2): the on-field character always, and the others in a fixed rotation by
/// the frame's own count, [`StaggerQuality::stepping`] of them a frame, so none waits longer than the
/// tier's longest wait. Built fresh every frame from what the frame enters. Allocates nothing.
#[derive(Clone, Copy, Debug)]
struct SpringSchedule {
    /// The frame's count, which turns the rotation.
    frame: u64,
    stagger: StaggerQuality,
    /// The characters taking turns, least first: the most important `MAX_TAKING_TURNS` entered.
    others: [SpringKey; MAX_TAKING_TURNS],
    count: usize,
}

impl SpringSchedule {
    fn new(frame: u64, stagger: StaggerQuality) -> Self {
        Self { frame, stagger, others: [SpringKey::LEAD; MAX_TAKING_TURNS], count: 0 }
    }

    /// Adds `key` to the rotation, keeping the most important when full, in any order of entry.
    fn enter(&mut self, key: SpringKey) {
        if key.role == SpringRole::OnField {
            return;
        }
        let Err(at) = self.others[..self.count].binary_search(&key) else { return };
        if at == MAX_TAKING_TURNS {
            return;
        }
        let end = self.count.min(MAX_TAKING_TURNS - 1);
        self.others.copy_within(at..end, at + 1);
        self.others[at] = key;
        self.count = (self.count + 1).min(MAX_TAKING_TURNS);
    }

    /// `key`'s pace this frame, or `None` for one the rotation has no room for, which sleeps.
    fn pace(&self, key: SpringKey) -> Option<SpringPace> {
        if key.role == SpringRole::OnField {
            return Some(SpringPace::Lead);
        }
        let Ok(rank) = self.others[..self.count].binary_search(&key) else {
            // Never entered: a frame that doesn't take turns steps everyone every frame, as before.
            return (self.count < MAX_TAKING_TURNS).then_some(SpringPace::Step);
        };
        let turns = self.count as u64;
        let stepping = u64::from(self.stagger.stepping(self.count as u32));
        if stepping >= turns {
            return Some(SpringPace::Step);
        }
        // This frame's turn starts `first` along the rotation and takes the next `stepping`.
        let first = (self.frame % turns) * stepping % turns;
        let along = (rank as u64 + turns - first) % turns;
        Some(if along < stepping { SpringPace::Step } else { SpringPace::Wait })
    }
}

/// What decides whose springs run this frame and how: the view, the tier's distance, and the frame's
/// rotation of who steps ([`SpringKey`]). A frame enters every character with springs
/// ([`SpringView::enter`]) before it decides any.
pub struct SpringView {
    frustum: Frustum,
    eye: Vec3,
    quality: SpringQuality,
    schedule: SpringSchedule,
    /// Whether the springs lie on the ground under the feet.
    floor: bool,
    /// The air they lean into (M6 Y3).
    air: SpringAir,
}

impl SpringView {
    pub(crate) fn new(
        camera: &CameraData,
        quality: SpringQuality,
        frame: u64,
        floor: bool,
        air: SpringAir,
    ) -> Self {
        let frustum = Frustum::from_view_proj(&(camera.proj * camera.view));
        let schedule = SpringSchedule::new(frame, quality.stagger);
        Self { frustum, eye: camera.position, quality, schedule, floor, air }
    }

    /// The air `springs` lean into this frame, for a character standing as `transform` and `figure` say:
    /// the frame's air at the middle of its body ([`SpringAir`]), sampled only for springs with a chain that
    /// leans into it, and zero for the rest (M6 Y3).
    pub(crate) fn air(&self, springs: &SpringBones, transform: &Mat4, figure: &Figure) -> Vec3 {
        self.air.on(springs, transform, figure)
    }

    /// Puts the character `key` names into this frame's rotation. Enter every character with springs
    /// before deciding any; the order doesn't matter.
    pub fn enter(&mut self, key: SpringKey) {
        self.schedule.enter(key);
    }

    /// Whether springs lie on the ground under the feet this frame.
    pub(crate) fn floor(&self) -> bool {
        self.floor
    }

    /// Whether `springs` run this frame, for the character `key` names standing as `transform` and
    /// `figure` say, at the tier's substeps and entry and, by its distance, the tier's clearance interval
    /// (every frame in a close-up on Desktop-High, M6 J1), and with
    /// its pace in the frame's rotation: the on-field character leads, stepping every frame; the others
    /// step or wait their turn. Those that don't run go to sleep at once, at no further cost. After the
    /// pace comes the character's animation level ([`crate::anim_levels`], M5 C1): a band past the tier's
    /// distance for springs says `level` is false, and they sleep as off screen, waking from the pose. Last,
    /// the character's cloth, if it wears any, takes the tier's iterations out to the tier's distance for
    /// cloth and none past it, easing in and out over a second so a running skirt never pops (M5 C4,
    /// [`sapphire_anim::ClothQuality`], [`SpringBones::ease_cloth_iterations`]): that distance is nearer than the
    /// band where springs rest, so a sheet never solves on a character whose springs don't, and a character
    /// waiting its turn solves its cloth on the frames it steps, as its springs do.
    ///
    /// Everything that decides a character's springs by its role or distance belongs here, beside these:
    /// cloth's iterations, a crowd's cut-off, characters sharing a graph.
    pub(crate) fn decide(
        &self,
        springs: &mut SpringBones,
        transform: &RenderTransform,
        figure: &Figure,
        key: SpringKey,
        level: bool,
    ) -> bool {
        springs.set_substeps(self.substeps());
        springs.set_entry(self.quality.entry);
        let center = transform.0.transform_point3((figure.head + figure.feet) * 0.5);
        let distance = self.eye.distance(center);
        springs.set_clearance_interval(self.quality.clearance.interval_at(distance));
        springs.set_clearance_schedule(self.quality.clearance.schedule);
        springs.set_clearance_search(self.quality.clearance.search);
        let pace = self.schedule.pace(key);
        let runs = pace.is_some() && level && self.sees(center, distance, springs.is_running());
        if let Some(pace) = pace {
            springs.set_pace(pace);
        }
        let solving = springs.cloth_iterations().is_some_and(|iterations| iterations > 0);
        springs.ease_cloth_iterations(self.quality.cloth.iterations_at(distance, solving));
        if !runs {
            springs.sleep();
        }
        runs
    }

    /// Whether the springs of a character whose middle is at `center`, `distance` from the eye, should
    /// run, given whether they ran last frame.
    fn sees(&self, center: Vec3, distance: f32, running: bool) -> bool {
        self.quality.in_range(distance, running)
            && self.frustum.intersects_sphere(&Sphere::new(center, CHARACTER_REACH))
    }

    fn substeps(&self) -> Substeps {
        self.quality.substeps
    }
}

/// Plays a clip on its entity. See the [module docs](self).
#[derive(Component, Debug)]
pub struct ClipPlayer {
    pose: CharacterPose,
    joints: FigureJoints,
    /// Where the clip started on the entity's clock, in ticks.
    start: f64,
    /// Where the entity stood then, which root motion goes on top of.
    base: Mat4,
    /// Whether its transform follows the clip's root motion.
    root_motion: bool,
    /// The position and clip version last evaluated: `None` before the first.
    drawn: Option<(u32, u32)>,
    /// How many times the clip has come round since it started.
    lap: i64,
    /// Its hair and cloth: `None` for a rig with none, or left out by [`Self::with_springs_on`].
    springs: Option<SpringBones>,
    /// False for `--springs off`, which a new version of the character keeps to.
    springs_on: bool,
    /// Loops whose first frame jumped the character back ([`Self::teleports`]).
    teleports: u32,
    /// Its IK, with `--ik on`.
    ik: Option<IkDriver>,
    /// Its ragdoll (M6 A10), with `--ragdoll-drop`: while it holds a slot it poses the character, and the
    /// clip, IK and root motion wait.
    ragdoll: Option<RagdollDriver>,
}

impl ClipPlayer {
    /// A clip player for a character with this `pose`, its figure found by `joints`.
    pub fn new(pose: CharacterPose, joints: FigureJoints) -> Self {
        Self {
            pose,
            joints,
            start: 0.0,
            base: Mat4::IDENTITY,
            root_motion: true,
            drawn: None,
            lap: 0,
            springs: None,
            springs_on: true,
            teleports: 0,
            ik: None,
            ragdoll: None,
        }
    }

    /// Runs its hair and cloth and its IK by `motion` from now on, wherever they've got to: its sheets of
    /// cloth too, given `rig`, the rig its springs were made from (M5 C4).
    pub(crate) fn set_motion(
        &mut self,
        motion: &sapphire_anim::CharacterMotion,
        rig: Option<&sapphire_assets::rig::ArchivedCharacterRig>,
    ) {
        if let Some(springs) = &mut self.springs {
            match rig {
                Some(rig) => crate::lookdev::wear_motion(springs, motion, rig),
                None => springs.set_tuning(motion.springs),
            }
        }
        if let Some(ik) = &mut self.ik {
            ik.set_motion(motion);
        }
    }

    /// Solves its IK by `body` from now on, wherever its feet and gaze have got to.
    pub(crate) fn set_body(&mut self, body: &sapphire_anim::BodyTuning) {
        if let Some(ik) = &mut self.ik {
            ik.set_body(body);
        }
    }

    /// This player, simulating `springs` beside its pose.
    #[must_use]
    pub(crate) fn with_springs(self, springs: Option<SpringBones>) -> Self {
        Self { springs, ..self }
    }

    /// This player, leaving its springs out if `on` is false (`--springs off`).
    #[must_use]
    pub fn with_springs_on(self, on: bool) -> Self {
        Self { springs_on: on, springs: self.springs.filter(|_| on), ..self }
    }

    /// This player, moving its entity by the clip's root motion or not (`--clip-in-place`).
    #[must_use]
    pub fn with_root_motion(self, root_motion: bool) -> Self {
        Self { root_motion, ..self }
    }

    /// This player, solving IK over its clip.
    #[must_use]
    pub fn with_ik(self, ik: IkDriver) -> Self {
        Self { ik: Some(ik), ..self }
    }

    /// Its IK, for whatever drives it.
    pub(crate) fn ik_mut(&mut self) -> Option<&mut IkDriver> {
        self.ik.as_mut()
    }

    /// Whether it solves IK.
    pub(crate) fn has_ik(&self) -> bool {
        self.ik.is_some()
    }

    /// This player, able to fall as a ragdoll ([`RagdollDriver::ask`]).
    #[must_use]
    pub fn with_ragdoll(self, ragdoll: RagdollDriver) -> Self {
        Self { ragdoll: Some(ragdoll), ..self }
    }

    /// Its ragdoll, for whatever asks for a drop or hands the pose back.
    pub fn ragdoll_mut(&mut self) -> Option<&mut RagdollDriver> {
        self.ragdoll.as_mut()
    }

    /// Whether its ragdoll has work this frame, standing at `transform`, whatever the clip's position
    /// does.
    pub(crate) fn ragdoll_due(&self, transform: &Mat4) -> bool {
        self.ragdoll.as_ref().is_some_and(|ragdoll| ragdoll.is_due(transform))
    }

    /// Whether its ragdoll holds the pose, so the clip and its IK wait.
    pub(crate) fn ragdoll_holds(&self) -> bool {
        self.ragdoll.as_ref().is_some_and(RagdollDriver::is_active)
    }

    /// Its pose, as of its last evaluation.
    pub fn pose(&self) -> &CharacterPose {
        &self.pose
    }

    /// Starts the clip now: at `ticks` on the entity's clock, with the entity at `base`.
    pub(crate) fn start_at(&mut self, ticks: f64, base: Mat4) {
        self.start = ticks;
        self.base = base;
        self.drawn = None;
        self.lap = 0;
    }

    /// Takes over another player's start, for a new version of the character under a clip that
    /// keeps playing.
    pub(crate) fn continue_from(&mut self, other: &Self) {
        self.start = other.start;
        self.base = other.base;
        self.root_motion = other.root_motion;
        self.lap = other.lap;
        self.springs_on = other.springs_on;
        match (&mut self.springs, &other.springs) {
            (Some(springs), Some(old)) if self.pose.compatible_with(&other.pose) => {
                springs.continue_from(old)
            }
            (springs, _) if !other.springs_on => *springs = None,
            _ => {}
        }
        self.teleports = other.teleports;
    }

    /// How many times the character has jumped rather than moved: a loop of a clip with root motion
    /// on whose lap really moves its root, which starts its motion over and resets its springs.
    /// [`GraphPlayer::teleports`](sapphire_anim::GraphPlayer::teleports) says the same of a graph.
    pub(crate) fn teleports(&self) -> u32 {
        self.teleports
    }

    /// The right hand's joint in the character's space, as its pose has it now. `None` for a rig
    /// without one.
    pub fn right_hand(&self) -> Option<Mat4> {
        self.joints.right_hand().and_then(|joint| self.joint(joint))
    }

    /// The joint `joint` in the character's space, as its pose has it now: where a part worn on it sits
    /// (M6 W19b). `None` for a joint its skeleton lacks.
    pub fn joint(&self, joint: usize) -> Option<Mat4> {
        self.pose.model().get(joint).copied().map(Mat4::from)
    }

    /// Poses it at `position` of `clip`, in the clip's own ticks, as `stand` says, into `render` and `figure`: for
    /// a stand that plays apart from any entity's clock, as a cut-in's does (M5 L10). Its springs run each call.
    /// Nothing happens unless it [`Self::fits`]. Allocates nothing.
    pub(crate) fn pose_at(
        &mut self,
        clip: &ArchivedClip,
        position: f32,
        stand: StandFrame,
        render: &mut RenderPose,
        figure: &mut Figure,
    ) {
        let StandFrame { ticks, world_from_model, substeps, clearance, schedule, search, entry, wind } =
            stand;
        if !self.fits(clip, render) {
            return;
        }
        self.pose.sample(clip, position);
        self.pose.finish();
        *figure = self.joints.moving(&self.pose);
        if let Some(springs) = &mut self.springs {
            springs.set_substeps(substeps);
            springs.set_clearance_interval(clearance);
            springs.set_clearance_schedule(schedule);
            springs.set_clearance_search(search);
            springs.set_entry(entry);
            let frame = SpringFrame {
                world_from_model: Affine3A::from_mat4(world_from_model),
                ticks,
                pose_moved: true,
                active: true,
                wind,
            };
            springs.update(&mut self.pose, &frame);
        }
        self.pose.write_palette(&mut render.palette);
        render.morph_weights.copy_from_slice(self.pose.weights());
    }

    /// Where joint `joint` is in the character's space, as its pose has it now.
    pub(crate) fn joint_position(&self, joint: usize) -> Option<Vec3> {
        self.pose.model().get(joint).map(|joint| Vec3::from(joint.translation))
    }

    /// How many joints its pose has.
    pub(crate) fn joint_count(&self) -> usize {
        self.pose.joint_count()
    }

    /// Whether it can play `clip` into `render`. Neither holds for a moment when a new version of
    /// the character or the clip lands before the others: the character keeps the pose it has until
    /// they fit.
    pub(crate) fn fits(&self, clip: &ArchivedClip, render: &RenderPose) -> bool {
        clip.joint_count.to_native() as usize == self.pose.joint_count()
            && render.palette.len() == self.pose.palette_len()
            && render.morph_weights.len() == self.pose.weights().len()
    }

    /// The lighting/capsule shape of the same pose published with `render_pose`.
    pub(crate) fn render_figure(&self) -> Figure {
        self.joints.moving(&self.pose)
    }

    /// What the character's pose looks like now, in the shape its [`RenderPose`] takes.
    pub(crate) fn render_pose(&self) -> RenderPose {
        let mut palette = vec![Affine3A::IDENTITY; self.pose.palette_len()];
        self.pose.write_palette(&mut palette);
        RenderPose { palette, morph_weights: self.pose.weights().to_vec() }
    }

    /// Where `clip` is at `ticks` on the entity's clock, in the clip's own ticks, and how many times
    /// it has come round by then: looping, so it wraps at the clip's end. A clip of no ticks is a
    /// held pose.
    fn position(&self, clip: &ArchivedClip, ticks: f64) -> (f32, i64) {
        let end = f64::from(clip.ticks.to_native());
        if end <= 0.0 {
            return (0.0, 0);
        }
        let position = (ticks - self.start) * f64::from(clip.rate.to_native()) / f64::from(TICK_HZ);
        (position.rem_euclid(end) as f32, position.div_euclid(end) as i64)
    }

    /// The position to evaluate at `ticks` for `clip` at `version`, with the character at
    /// `transform`, or `None` if that is what the character already draws, so nothing need move. A
    /// loop's first frame teleports the character back to where the clip started, if root motion moved
    /// it, so its springs and its IK start over.
    pub(crate) fn next_position(
        &mut self,
        clip: &ArchivedClip,
        version: u32,
        ticks: f64,
        transform: Mat4,
    ) -> Option<f32> {
        let (position, lap) = self.position(clip, ticks);
        if lap != self.lap {
            self.lap = lap;
            // Not while a ragdoll holds the pose: the clip's laps run on under it, and a lying body's
            // springs would start over on each.
            if self.root_motion && loop_teleports(clip) && !self.ragdoll_holds() {
                self.teleports += 1;
                if let Some(springs) = &mut self.springs {
                    springs.reset();
                }
                if let Some(ik) = &mut self.ik {
                    ik.reset();
                }
            }
        }
        let drawing = Some((position.to_bits(), version));
        let solve = self.ik.as_mut().is_some_and(|ik| ik.wants_evaluation(ticks, transform));
        if self.drawn == drawing && !solve {
            return None;
        }
        self.drawn = drawing;
        Some(position)
    }

    /// Whether its springs run this frame, for a character `view` sees or doesn't.
    pub(crate) fn springs_run(
        &mut self,
        view: &SpringView,
        transform: &RenderTransform,
        figure: &Figure,
        key: SpringKey,
    ) -> bool {
        // A clip plays on a look-dev scene's character, which is never thinned.
        self.springs.as_mut().is_some_and(|springs| view.decide(springs, transform, figure, key, true))
    }

    /// Whether running springs have anything to do at `ticks` in air `wind` on a frame whose pose didn't
    /// move.
    pub(crate) fn springs_due(&mut self, ticks: f64, transform: &RenderTransform, wind: Vec3) -> bool {
        self.springs
            .as_mut()
            .is_some_and(|springs| springs.schedule(ticks, &Affine3A::from_mat4(transform.0), wind))
    }

    /// The air its springs lean into this frame where `view` sees it (M6 Y3, [`SpringView::air`]): zero
    /// without springs.
    pub(crate) fn springs_air(
        &self,
        view: &SpringView,
        transform: &RenderTransform,
        figure: &Figure,
    ) -> Vec3 {
        self.springs_air_at(&view.air, &transform.0, figure)
    }

    /// The same in `air`, for a stand no view decides (a cut-in's).
    pub(crate) fn springs_air_at(&self, air: &SpringAir, transform: &Mat4, figure: &Figure) -> Vec3 {
        self.springs.as_ref().map_or(Vec3::ZERO, |springs| air.on(springs, transform, figure))
    }

    /// How many sub-steps a tick its springs run: `None` without any.
    #[cfg(test)]
    pub(crate) fn spring_substeps(&self) -> Option<Substeps> {
        self.springs.as_ref().map(SpringBones::substeps)
    }

    /// Its springs, for tests that look at their tails.
    #[cfg(test)]
    pub(crate) fn springs(&self) -> Option<&SpringBones> {
        self.springs.as_ref()
    }
}

/// One character's work this frame: its player and everything that follows the skeleton.
pub(crate) struct Evaluation<'a> {
    pub(crate) player: Mut<'a, ClipPlayer>,
    pub(crate) render: Mut<'a, RenderPose>,
    pub(crate) figure: Mut<'a, Figure>,
    pub(crate) rig: Mut<'a, CharacterLightRig>,
    pub(crate) transform: Mut<'a, RenderTransform>,
    /// Where to evaluate the clip: `None` on a frame only the springs have work in.
    pub(crate) position: Option<f32>,
    /// The time this frame draws on the entity's clock, in ticks.
    pub(crate) ticks: f64,
    /// Whether its springs run this frame ([`ClipPlayer::springs_run`]).
    pub(crate) springs_run: bool,
    /// Whether its springs lie on the ground under its feet ([`SpringView::floor`]).
    pub(crate) floor: bool,
    /// The air its springs lean into ([`ClipPlayer::springs_air`], M6 Y3).
    pub(crate) wind: Vec3,
    /// What its springs did.
    pub(crate) spring_work: SpringWork,
    pub(crate) spring_time: Duration,
    /// How its ragdoll steps, and the stage's ragdolls against the tier's cap (M6 A10).
    pub(crate) ragdoll_quality: RagdollQuality,
    pub(crate) ragdoll_slots: &'a mut RagdollSlots,
    /// What its ragdoll did.
    pub(crate) ragdoll_work: RagdollWork,
    pub(crate) ragdoll_time: Duration,
}

impl Evaluation<'_> {
    /// Samples `clip`, or steps the ragdoll that holds the pose instead, finishes the pose, runs the
    /// springs and hands it over. Allocates nothing.
    pub(crate) fn run(&mut self, clip: &ArchivedClip) {
        let player = &mut *self.player;
        let mut moved = false;
        let was_held = player.ragdoll_holds();
        let mut position = self.position;
        let drawn = player.drawn.map(|(position, _)| f32::from_bits(position));
        let place = |at| {
            let root = root_motion(clip, at).map_or(Mat4::IDENTITY, |root| root.to_mat4());
            RenderTransform(player.base * root)
        };
        // A new drop inherits this sample's travel. Once it starts, leave the fall in control.
        if !was_held
            && player.root_motion
            && let Some(at) = position
        {
            self.transform.set_if_neq(place(at));
        }
        if let Some(ragdoll) = player.ragdoll.as_mut().filter(|ragdoll| ragdoll.is_due(&self.transform.0)) {
            let started = Stopwatch::start();
            let (wrote, work) = ragdoll.frame(
                &mut player.pose,
                clip,
                self.position.or(drawn),
                self.ticks,
                &self.transform.0,
                self.ragdoll_quality,
                self.ragdoll_slots,
            );
            self.ragdoll_work = work;
            self.ragdoll_time = started.elapsed();
            if wrote {
                player.pose.finish();
                let figure = player.joints.moving(&player.pose);
                *self.figure = figure;
                self.rig.head = figure.head;
                moved = true;
            }
        }
        let held = player.ragdoll_holds();
        if was_held && !held {
            // A lost fall last wrote the pose even when the clip's cached sample hasn't moved.
            position = position.or(drawn);
            if player.root_motion
                && let Some(at) = position
            {
                self.transform.set_if_neq(place(at));
            }
        }
        if let Some(ragdoll) = player.ragdoll.as_mut() {
            ragdoll.note_place(self.ticks, &self.transform.0);
        }
        if let Some(position) = position.filter(|_| !held) {
            moved = true;
            player.pose.sample(clip, position);
            if let Some(ik) = &mut player.ik {
                ik.solve(&mut player.pose, self.transform.0);
            }
            player.pose.finish();
            let figure = player.joints.moving(&player.pose);
            *self.figure = figure;
            self.rig.head = figure.head;
        }
        if let Some(springs) = &mut player.springs {
            let started = Stopwatch::start();
            // On the ground its IK's feet stand on, while they show at all (M5 C2).
            let due = moved || springs.is_due(self.ticks, &Affine3A::from_mat4(self.transform.0), self.wind);
            if self.springs_run && due && springs.pace() != SpringPace::Wait {
                let ik = player.ik.as_ref().filter(|ik| self.floor && ik.feet_weight() > 0.0);
                springs.set_floor(ik.and_then(|ik| ik.spring_floor(&mut player.pose, self.transform.0)));
            }
            let frame = SpringFrame {
                world_from_model: Affine3A::from_mat4(self.transform.0),
                ticks: self.ticks,
                pose_moved: moved,
                active: self.springs_run,
                wind: self.wind,
            };
            self.spring_work = springs.update(&mut player.pose, &frame);
            self.spring_time = started.elapsed();
        }
        if moved || self.spring_work.wrote_pose {
            let render = &mut *self.render;
            player.pose.write_palette(&mut render.palette);
            render.morph_weights.copy_from_slice(player.pose.weights());
        }
    }
}

#[cfg(test)]
mod schedule_tests {
    use super::*;

    /// A cut-in's stand enters settled on every tier, whatever the fight's entry, and solves its clearance
    /// as close as its camera stands (M6 J1).
    #[test]
    fn a_stand_enters_settled_on_every_tier() {
        for tier in [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh, TierId::MobileLow] {
            let mut quality = spring_quality(tier);
            for entry in [SpringEntry::Seed, SpringEntry::Chain, SpringEntry::Settle] {
                quality.entry = entry;
                let stand = StandFrame::new(3.0, Mat4::IDENTITY, &quality, 2.5);
                assert_eq!(stand.entry, SpringEntry::Settle, "{tier:?} {entry:?}");
                assert_eq!(stand.clearance, quality.clearance.interval_at(2.5));
                assert_eq!(stand.substeps, quality.substeps);
            }
        }
    }

    const TIERS: [StaggerQuality; 2] = [StaggerQuality::DESKTOP_HIGH, StaggerQuality::LIGHT];

    fn party(count: u32) -> Vec<SpringKey> {
        (0..count)
            .map(|place| match place % 3 {
                0 => SpringKey::new(SpringRole::Party, place),
                1 => SpringKey::new(SpringRole::Enemy, place),
                _ => SpringKey::new(SpringRole::Ambient, place),
            })
            .collect()
    }

    fn schedule(frame: u64, stagger: StaggerQuality, keys: &[SpringKey]) -> SpringSchedule {
        let mut schedule = SpringSchedule::new(frame, stagger);
        for &key in keys {
            schedule.enter(key);
        }
        schedule
    }

    /// The rotation is the keys', never the order they came in: entered forwards, backwards and shuffled,
    /// every frame gives everyone the same pace, the lead included wherever it's entered.
    #[test]
    fn the_rotation_is_the_same_in_any_order_of_entry() {
        for stagger in TIERS {
            for count in [1, 2, 3, 5, 8, 40] {
                let keys = party(count);
                let mut backwards = keys.clone();
                backwards.reverse();
                backwards.push(SpringKey::LEAD);
                let mut shuffled = keys.clone();
                for at in 0..shuffled.len() {
                    let other = (at * 7 + 3) % shuffled.len();
                    shuffled.swap(at, other);
                }
                shuffled.insert(shuffled.len() / 2, SpringKey::LEAD);
                for frame in 0..24 {
                    let [a, b, c] = [&keys, &backwards, &shuffled].map(|keys| schedule(frame, stagger, keys));
                    for &key in keys.iter().chain([&SpringKey::LEAD]) {
                        assert_eq!(a.pace(key), b.pace(key), "{count} at {frame}: {key:?}");
                        assert_eq!(a.pace(key), c.pace(key), "{count} at {frame}: {key:?}");
                    }
                }
            }
        }
    }

    /// The character on field steps every frame, however many others there are; the others step the
    /// tier's share a frame, and none waits longer than the tier's longest wait.
    #[test]
    fn the_lead_steps_every_frame_and_nobody_waits_past_the_bound() {
        for stagger in TIERS {
            for count in 1..=MAX_TAKING_TURNS as u32 {
                let keys = party(count);
                let mut waited = vec![0_u32; keys.len()];
                for frame in 0..120 {
                    let schedule = schedule(frame, stagger, &keys);
                    assert_eq!(schedule.pace(SpringKey::LEAD), Some(SpringPace::Lead));
                    let mut stepping = 0;
                    for (key, waited) in keys.iter().zip(&mut waited) {
                        match schedule.pace(*key) {
                            Some(SpringPace::Step) => {
                                stepping += 1;
                                *waited = 0;
                            }
                            Some(SpringPace::Wait) => *waited += 1,
                            other => panic!("{key:?} is {other:?}"),
                        }
                        assert!(
                            *waited < stagger.longest_wait,
                            "{count} with {stagger:?}: {key:?} waited {waited} frames at {frame}"
                        );
                    }
                    assert_eq!(stepping, stagger.stepping(count).min(count), "{count} at {frame}");
                }
            }
        }
    }

    /// A swap changes who steps at once: the new character on field leads from the frame it swaps, and
    /// the old one takes its place in the rotation.
    #[test]
    fn a_swap_changes_who_leads_at_once() {
        let [first, second, third] = [0, 1, 2].map(|place| SpringKey::new(SpringRole::Party, place));
        for frame in 0..6 {
            // Before the swap the first is on field; after, the second.
            let before = schedule(frame, StaggerQuality::LIGHT, &[SpringKey::LEAD, second, third]);
            assert_eq!(before.pace(SpringKey::LEAD), Some(SpringPace::Lead));
            let after = schedule(frame, StaggerQuality::LIGHT, &[first, SpringKey::LEAD, third]);
            assert_eq!(after.pace(SpringKey::LEAD), Some(SpringPace::Lead), "the new lead at {frame}");
            assert!(matches!(after.pace(first), Some(SpringPace::Step | SpringPace::Wait)));
        }
    }

    /// Past the rotation's room the least important sleep, whatever order they came in, and someone the
    /// frame never entered steps every frame, as everyone did before turns.
    #[test]
    fn past_its_room_the_least_important_sleep() {
        let keys = party(MAX_TAKING_TURNS as u32 + 4);
        let mut sorted = keys.clone();
        sorted.sort();
        let mut reversed = keys.clone();
        reversed.reverse();
        for keys in [&keys, &reversed] {
            let schedule = schedule(0, StaggerQuality::DESKTOP_HIGH, keys);
            for (rank, key) in sorted.iter().enumerate() {
                assert_eq!(schedule.pace(*key).is_none(), rank >= MAX_TAKING_TURNS, "{key:?}");
            }
        }
        let unentered = SpringKey::new(SpringRole::Enemy, 99);
        assert_eq!(schedule(0, StaggerQuality::LIGHT, &party(3)).pace(unentered), Some(SpringPace::Step));
        assert_eq!(schedule(5, StaggerQuality::LIGHT, &[]).pace(unentered), Some(SpringPace::Step));
    }
}
