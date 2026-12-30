//! Whose spring bones run this frame, and how: the view, the tier and the frame's turns (M2 N5, M5 C2).
//!
//! - **Out of sight is asleep.** Springs sleep off screen and past the tier's distance ([`SpringView`]), and
//!   coming back starts from the pose.
//! - **Sharing the budget** (M5 C2): a frame with several characters enters each in its [`SpringView`]
//!   by a [`SpringKey`], its role and place. The one on field steps every frame; the others take turns
//!   in a fixed rotation by the frame's count, as many a frame as the tier's [`StaggerQuality`] says, and
//!   wait between ([`SpringPace`]). A scene with one character schedules it as before.
//! - **A floor** (M5 C2): a character with IK lays its springs and cloth on the ground its feet's probes
//!   find, under the lower foot (`IkDriver::spring_floor`), while it's grounded and its feet show.
//!   No ground found, or no IK, is no floor. `--spring-floor off` leaves it out.

use sapphire_anim::{SPRING_TICK_HZ, SpringBones, SpringPace, StaggerQuality, Substeps};
use sapphire_math::{Frustum, Mat4, Sphere, Vec3};
use sapphire_render::quality::TierId;
use sapphire_render::{CameraData, WindField};
use sapphire_time::TICK_HZ;

use crate::bodies::SpringTurn;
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

/// How a tier runs springs.
pub fn spring_quality(tier: TierId) -> SpringQuality {
    match tier {
        TierId::DesktopHigh => SpringQuality::DESKTOP_HIGH,
        TierId::DesktopLow => SpringQuality::DESKTOP_LOW,
        TierId::MobileHigh => SpringQuality::MOBILE,
        TierId::MobileLow => SpringQuality::MOBILE_LOW,
    }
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

    /// Puts the character `key` names into this frame's rotation. Enter every character with springs
    /// before deciding any; the order doesn't matter.
    pub fn enter(&mut self, key: SpringKey) {
        self.schedule.enter(key);
    }

    /// What `springs` do this frame, for the character `key` names, standing at `root` as `figure` says, whose
    /// animation level lets them run or not (`level`). Asked once a character a frame: asking takes its turn.
    /// The air is the frame's at the middle of its body ([`SpringAir`]), sampled only for springs with a chain
    /// that leans into it (M6 Y3).
    pub(crate) fn turn(
        &self,
        springs: &mut SpringBones,
        root: &Mat4,
        figure: &Figure,
        key: SpringKey,
        level: bool,
    ) -> SpringTurn {
        let run = self.decide(springs, root, figure, key, level);
        let wind = if run { self.air.on(springs, root, figure) } else { Vec3::ZERO };
        SpringTurn { run, floor: self.floor, wind }
    }

    /// Whether `springs` run this frame, for the character `key` names standing at `root` as
    /// `figure` says, at the tier's substeps and entry and, by its distance, the tier's clearance interval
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
    fn decide(
        &self,
        springs: &mut SpringBones,
        root: &Mat4,
        figure: &Figure,
        key: SpringKey,
        level: bool,
    ) -> bool {
        springs.set_substeps(self.substeps());
        springs.set_entry(self.quality.entry);
        let center = root.transform_point3((figure.head + figure.feet) * 0.5);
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

#[cfg(test)]
mod schedule_tests {
    use super::*;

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
