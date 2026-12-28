//! One effect of a library, still at a time (M6 T14): what the editor's effects pane shows on the look-dev stage
//! and what `sapphire_sandbox --look-dev <shot> --effect <name>@<seconds>` captures, by the one stand
//! ([`crate::lookdev::LookDevDesc::effect`]).
//!
//! - **What it plays:** [`EffectAt`] names a library (as a value: an edit reaches it with no cook), an effect of it,
//!   a place in front of the character ([`EffectPlace`]) and a time, in ticks of the fixed step. The effect is
//!   spawned at tick 0 on the world's clock in a world of its own, seeded as the `--vfx` shows are, and stepped
//!   tick by tick to the time, the same steps however the time was reached: a time earlier than the one it's at
//!   starts the world over and steps again from 0, so a scrub back draws what playing forward to it draws.
//! - **A trail** is swung as `--vfx arc`'s blade swings, over the character, for its first sixth of a second.
//! - **It stands still:** a scene's ticks don't move it, nor a frame's interpolation; only a new time does. The
//!   town stands still at its hour as the look-dev stage does, so a frame of it is a capture's.
//! - **It costs** a step a tick moved over, on the thread that sets it, and nothing a frame but a copy of its
//!   frame's effects into the packet. Its world is made once for a budget: another library (an edit), effect or
//!   place starts the same world over, so a drag's frames allocate no particle pool.
//! - **What it draws is counted** by the renderer, as every frame's effects are (`VfxRenderStats`, M6 B5's pixels
//!   among them), so the pane's numbers are the bench's.

use std::sync::Arc;

use sapphire_math::Vec3;
use sapphire_render::VfxFrame;
use sapphire_vfx::{
    EffectHandle, EffectId, EffectLibrary, OwnerId, OwnerSteps, Placement, VfxBudget, VfxWorld,
};

use super::{
    Blade, CARD_SPOT, DUST_SPOT, LANDING_TURN, SAMPLES_PER_TICK, SEED, SWING_TICKS, eased, facing_camera,
    on_ground,
};

/// A tick of the fixed step, seconds: what [`EffectAt::ticks`] counts.
pub const TICK_SECONDS: f32 = 1.0 / 60.0;

/// The longest time an effect is shown at: a minute of ticks, past any effect's life a person would loop.
pub const MAX_TICKS: u32 = 60 * 60;

/// Where in front of the character an effect plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EffectPlace {
    /// On the paving beside it, at the dust's spot: dust, decals, shockwaves. Turned by `LANDING_TURN` (π) about
    /// Y, as the stage's own landings are: the camera stands on +Z looking along -Z, so what an effect puts ahead of
    /// it (the scorch's decal, 1.35 m) lands further into the shot, not below its lower edge. The spot sits at the
    /// hero shot's lower edge, so an effect centred on it (a ring, a dome, a telegraph's apex) shows only its far
    /// half there; the wide shot frames it whole. Moving the spot is left for a later package: the look-dev dust
    /// shots share it.
    #[default]
    Ground,
    /// At the height of its blade's hits, turned toward the camera's side: sparks, bursts, cards.
    Hit,
}

impl EffectPlace {
    pub const ALL: [Self; 2] = [Self::Ground, Self::Hit];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Ground => "ground",
            Self::Hit => "hit",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|place| place.name() == name)
    }

    /// Its placement: on the ground facing up and away from the camera, or at the hit facing the camera's side.
    fn placement(self) -> Placement {
        let place = match self {
            Self::Ground => on_ground(Vec3::new(DUST_SPOT.x, 0.0, DUST_SPOT.z), LANDING_TURN, Vec3::Y),
            Self::Hit => facing_camera(CARD_SPOT),
        };
        // A target beam reaches over the character's shoulder as in the sandbox beam show.
        // Local endpoints still follow the effect's own transform.
        place.with_target(super::ARC_TO)
    }
}

/// One effect of a library at a time: what a look-dev stage shows of it. Two are equal when their libraries are
/// the same `Arc` or equal values: a caller that keeps one `Arc` until the library changes (the editor makes one a
/// document revision) is compared by a pointer each frame, and field by field only once an edit has made a new one.
#[derive(Clone, Debug)]
pub struct EffectAt {
    pub library: Arc<EffectLibrary>,
    /// The effect, by its name in `library`.
    pub effect: String,
    pub place: EffectPlace,
    /// Ticks of the fixed step since it was spawned, at most [`MAX_TICKS`].
    pub ticks: u32,
}

impl PartialEq for EffectAt {
    fn eq(&self, other: &Self) -> bool {
        (self.effect.as_str(), self.place, self.ticks) == (other.effect.as_str(), other.place, other.ticks)
            && (Arc::ptr_eq(&self.library, &other.library) || self.library == other.library)
    }
}

impl EffectAt {
    /// Ticks for `seconds`, to the nearest tick, or why not: a time from 0 to [`MAX_TICKS`]' minute.
    pub fn ticks_of(seconds: f32) -> Result<u32, String> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(format!("a time is seconds from 0, not {seconds}"));
        }
        let ticks = (seconds / TICK_SECONDS).round();
        if ticks > MAX_TICKS as f32 {
            return Err(format!("a time is at most {} s, not {seconds}", MAX_TICKS as f32 * TICK_SECONDS));
        }
        Ok(ticks as u32)
    }
}

/// An [`EffectAt`] playing: its world, stepped to its time within a tier's budget, and the frame it draws there.
#[derive(Clone, Debug)]
pub(crate) struct EffectPlayer {
    shown: EffectAt,
    budget: VfxBudget,
    world: VfxWorld,
    effect: EffectId,
    handle: Option<EffectHandle>,
    /// The ticks stepped since it was spawned.
    stepped: u32,
    trail: bool,
    frame: VfxFrame,
}

impl EffectPlayer {
    /// `shown` within `budget`, stepped to its time. Fails on an effect `shown`'s library doesn't have.
    pub(crate) fn new(shown: EffectAt, budget: VfxBudget) -> Result<Self, String> {
        let effect = shown.library.find(&shown.effect).ok_or_else(|| no_effect(&shown.effect))?;
        let trail = shown.library.effect(effect).is_some_and(|effect| effect.trail.is_some());
        let world = VfxWorld::new(EffectLibrary::clone(&shown.library), budget, SEED);
        let ticks = shown.ticks;
        let mut player = Self {
            shown,
            budget,
            world,
            effect,
            handle: None,
            stepped: 0,
            trail,
            frame: VfxFrame::default(),
        };
        player.start();
        player.step_to(ticks);
        Ok(player)
    }

    /// Shows `shown` within `budget`: the same library, effect and budget at a later time steps on from where it
    /// is; anything else, an earlier time or another place included, starts over from 0, in the same world unless
    /// the budget changed (a fresh world's pools are the budget's). Fails, keeping what it shows, on an effect the
    /// library doesn't have.
    pub(crate) fn show(&mut self, shown: EffectAt, budget: VfxBudget) -> Result<(), String> {
        let same = self.same_library(&shown.library);
        if budget != self.budget || !same || shown.effect != self.shown.effect {
            let effect = shown.library.find(&shown.effect).ok_or_else(|| no_effect(&shown.effect))?;
            // Rebuild the pools while preserving the library's sheet bindings.
            self.world.set_budget(budget);
            self.budget = budget;
            self.trail = shown.library.effect(effect).is_some_and(|effect| effect.trail.is_some());
            self.effect = effect;
            if !same {
                self.world.set_library(EffectLibrary::clone(&shown.library));
            }
            let ticks = shown.ticks;
            self.shown = shown;
            self.start();
            self.step_to(ticks);
            return Ok(());
        }
        let back = shown.ticks.min(MAX_TICKS) < self.stepped || shown.place != self.shown.place;
        (self.shown.place, self.shown.ticks) = (shown.place, shown.ticks);
        if back {
            self.start();
        }
        self.step_to(shown.ticks);
        Ok(())
    }

    pub(crate) fn same_library(&self, library: &Arc<EffectLibrary>) -> bool {
        Arc::ptr_eq(library, &self.shown.library) || *library == self.shown.library
    }

    pub(crate) fn library(&self) -> &EffectLibrary {
        &self.shown.library
    }

    pub(crate) fn set_sheets(&mut self, sheets: &[(sapphire_assets::AssetId, sapphire_render::VfxSheet)]) {
        self.world.set_sheets(sheets);
        // This frame may be held indefinitely without another step.
        self.write();
    }

    /// The frame's effects at its time, which the tests compare; a frame packet takes them by [`Self::copy_into`].
    #[cfg(test)]
    pub(crate) const fn frame(&self) -> &VfxFrame {
        &self.frame
    }

    /// Its world from the start: the effect spawned at its place, nothing stepped. A wrapping stateless emitter's box
    /// (M6 N8b) is centred on that place, where the camera's eye centres it in a zone, so it plays where the effect is
    /// shown rather than about the origin (M6 N12). At the ground spot half the box is under the paving, and a box
    /// wider than the shot shows only its middle.
    fn start(&mut self) {
        self.world.start_over();
        let placement = self.shown.place.placement();
        self.world.set_wrap_center(placement.position);
        self.handle = self.world.spawn(self.effect, OwnerId::WORLD, placement);
        if let Some(handle) = self.handle {
            // The character's feet are on the paving at the world's origin.
            self.world.set_ground(handle, 0.0);
        }
        self.stepped = 0;
    }

    /// Steps on to `ticks`, then writes the frame there.
    fn step_to(&mut self, ticks: u32) {
        let ticks = ticks.min(MAX_TICKS);
        while self.stepped < ticks {
            self.world.advance(&OwnerSteps { world: TICK_SECONDS, owners: &[] });
            self.stepped += 1;
            self.swing();
        }
        self.write();
    }

    /// This tick's samples of the blade a trail follows, as `--vfx arc` takes them, and its end.
    fn swing(&mut self) {
        let Some(handle) = self.handle.filter(|_| self.trail) else { return };
        let tick = self.stepped;
        if tick as f32 > SWING_TICKS {
            return;
        }
        for sample in 1..=SAMPLES_PER_TICK {
            let share = sample as f32 / SAMPLES_PER_TICK as f32;
            let swing = (tick as f32 - 1.0 + share) / SWING_TICKS;
            let (base, tip) = Blade::ATTACKER.sockets(eased(swing));
            self.world.sample_trail(handle, base, tip, TICK_SECONDS * (1.0 - share));
        }
        if tick as f32 >= SWING_TICKS {
            self.world.stop(handle);
        }
    }

    /// Whether its library has an emitter in banded light (M6 N5): what a scene declares for it beside
    /// [`Self::declares`]' kinds, so the pane's first banded effect builds nothing on its frame.
    pub(crate) fn has_banded(&self) -> bool {
        self.shown.library.has_banded()
    }

    /// Whether its library has mesh particles in banded light (M6 N7): the meshes' banded variant, declared as
    /// [`Self::has_banded`] is.
    pub(crate) fn has_banded_meshes(&self) -> bool {
        self.shown.library.has_banded_meshes()
    }

    /// Whether its library has a strip in banded light (M6 N6b), declared as [`Self::has_banded`] is.
    pub(crate) fn has_banded_strips(&self) -> bool {
        self.shown.library.has_banded_strips()
    }

    fn write(&mut self) {
        self.world.write_frame(&mut self.frame, 1.0);
    }

    /// Copies the frame's effects at its time into `frame`, keeping its vectors' capacity: a frame packet's, each
    /// frame drawn. Allocates nothing once `frame` has held as much.
    pub(crate) fn copy_into(&self, frame: &mut VfxFrame) {
        let VfxFrame {
            sprites,
            ribbon_points,
            meshes,
            mesh_particles,
            decals,
            distortions,
            lights,
            sprite_bends,
            stateless_emitters,
            stateless,
            effects,
            owners,
            appended_from,
            stats,
        } = &self.frame;
        frame.sprites.clone_from(sprites);
        frame.ribbon_points.clone_from(ribbon_points);
        frame.meshes.clone_from(meshes);
        frame.mesh_particles.clone_from(mesh_particles);
        frame.decals.clone_from(decals);
        frame.distortions.clone_from(distortions);
        frame.lights.clone_from(lights);
        frame.sprite_bends.clone_from(sprite_bends);
        frame.stateless_emitters.clone_from(stateless_emitters);
        frame.stateless.clone_from(stateless);
        frame.effects.clone_from(effects);
        frame.owners.clone_from(owners);
        frame.appended_from = *appended_from;
        frame.stats = *stats;
    }

    /// Whether its library plays effect meshes, decals, bends or stateless particles (M6 N8b): what a scene
    /// declares for it, whichever of the library's effects it shows, so picking another builds nothing.
    pub(crate) fn declares(&self) -> (bool, bool, bool, bool) {
        let library = &self.shown.library;
        (library.has_meshes(), library.has_decals(), library.has_distortion(), library.has_stateless())
    }
}

fn no_effect(name: &str) -> String {
    format!("the library has no effect called {name:?}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shipped() -> Arc<EffectLibrary> {
        Arc::new(EffectLibrary::default_effects())
    }

    fn at(effect: &str, ticks: u32) -> EffectAt {
        EffectAt { library: shipped(), effect: effect.to_owned(), place: EffectPlace::Hit, ticks }
    }

    /// A time reached by stepping on, by starting over, and by a scrub back and forth draws the same frame.
    #[test]
    fn a_time_draws_one_frame_however_it_was_reached() {
        for effect in ["hit_spark", "dust_puff", "sword_trail", "shock_ring", "scorch_mark", "spark_burst"] {
            let budget = VfxBudget::DESKTOP_HIGH;
            let fresh = EffectPlayer::new(at(effect, 8), budget).expect("shipped");
            let mut player = EffectPlayer::new(at(effect, 0), budget).expect("shipped");
            for ticks in [5, 33, 3, 8] {
                player.show(at(effect, ticks), budget).expect("shipped");
            }
            assert_eq!(player.frame(), fresh.frame(), "{effect}");
            assert!(!fresh.frame().is_empty(), "{effect} draws at 8 ticks");
        }
    }

    /// Another library (an edit) and another effect, shown in the world already made, draw what a fresh one does.
    #[test]
    fn another_library_or_effect_draws_what_a_fresh_world_does() {
        let budget = VfxBudget::DESKTOP_HIGH;
        let mut player = EffectPlayer::new(at("hit_spark", 8), budget).expect("shipped");
        // The motes, which live past 8 ticks (the flash doesn't), are bigger.
        let shipped = include_str!("../../../sapphire_vfx/default_effects.ron");
        let text =
            shipped.replacen("size: [(0.0, 0.009), (1.0, 0.004)]", "size: [(0.0, 0.03), (1.0, 0.004)]", 1);
        assert_ne!(text, shipped, "the motes' size is where it was");
        let edited = Arc::new(EffectLibrary::from_ron(&text).expect("an edit"));
        let edit = |effect: &str, ticks| EffectAt { library: Arc::clone(&edited), ..at(effect, ticks) };
        for (shown, name) in [
            (edit("hit_spark", 8), "edited"),
            (edit("scorch_mark", 12), "another effect"),
            (at("sword_trail", 6), "back"),
        ] {
            player.show(shown.clone(), budget).expect("shown");
            let fresh = EffectPlayer::new(shown, budget).expect("shown");
            assert_eq!(player.frame(), fresh.frame(), "{name}");
        }
        assert_ne!(
            EffectPlayer::new(edit("hit_spark", 8), budget).expect("edited").frame(),
            EffectPlayer::new(at("hit_spark", 8), budget).expect("shipped").frame(),
            "the edit draws"
        );
    }

    /// A wrapping stateless emitter (the shipped motes) plays its box about the place it's shown at, at either
    /// place, and its instance plays there too (M6 N12).
    #[test]
    fn a_wrapping_stateless_emitter_wraps_about_its_place() {
        for place in EffectPlace::ALL {
            let shown = EffectAt { place, ..at("drift_motes", 30) };
            let player = EffectPlayer::new(shown, VfxBudget::DESKTOP_HIGH).expect("shipped");
            let instance = player.frame().stateless.first().copied().expect("the motes play");
            let there = place.placement().position;
            assert_eq!(instance.wrap_center(), there, "{place:?}");
            assert_eq!(instance.position(), there, "{place:?}");
        }
    }

    #[test]
    fn target_and_local_beams_keep_their_distinct_ends_on_each_budget() {
        use sapphire_vfx::{BeamEnd, Render};
        let library = shipped();
        let mut arc = library.effect(library.find("arc_beam").unwrap()).unwrap().clone();
        let Render::Beam { to, .. } = &mut arc.emitters[1].render else { panic!("a beam") };
        *to = BeamEnd::Local(Vec3::X.to_array());
        let shown =
            EffectAt { library: Arc::new(EffectLibrary::new(vec![arc]).unwrap()), ..at("arc_beam", 3) };
        let mut player = EffectPlayer::new(shown.clone(), VfxBudget::DESKTOP_HIGH).unwrap();
        for budget in [VfxBudget::DESKTOP_HIGH, VfxBudget::MOBILE_LOW] {
            player.show(shown.clone(), budget).unwrap();
            let place = shown.place.placement();
            let ends: Vec<_> =
                player.frame().ribbon_points.iter().filter(|p| p.ends).map(|p| p.base).collect();
            assert!(ends.contains(&place.target.unwrap()));
            assert!(ends.contains(&(place.position + place.rotation * Vec3::X)));
        }
    }

    /// A trail is swung and drawn mid-swing, and fades once its blade has gone by.
    #[test]
    fn a_trail_swings() {
        let budget = VfxBudget::DESKTOP_HIGH;
        let player = EffectPlayer::new(at("sword_trail", 6), budget).expect("shipped");
        assert_eq!(player.frame().stats.ribbons, 1);
        let player = EffectPlayer::new(at("sword_trail", 50), budget).expect("shipped");
        assert!(player.frame().ribbon_points.is_empty(), "gone by 50 ticks");
    }

    /// An effect the library doesn't have is refused, keeping what shows; another tier's budget starts over.
    #[test]
    fn a_missing_effect_is_refused_and_a_budget_starts_over() {
        assert!(EffectPlayer::new(at("nothing", 0), VfxBudget::DESKTOP_HIGH).is_err());
        let mut player = EffectPlayer::new(at("hit_spark", 10), VfxBudget::DESKTOP_HIGH).expect("shipped");
        let frame = player.frame().clone();
        assert!(player.show(at("nothing", 10), VfxBudget::DESKTOP_HIGH).is_err());
        assert_eq!(player.frame(), &frame);
        player.show(at("hit_spark", 10), VfxBudget::MOBILE_LOW).expect("shipped");
        let fresh = EffectPlayer::new(at("hit_spark", 10), VfxBudget::MOBILE_LOW).expect("shipped");
        assert_eq!(player.frame(), fresh.frame());
    }

    #[test]
    fn a_time_is_ticks_within_a_minute() {
        assert_eq!(EffectAt::ticks_of(0.5), Ok(30));
        assert_eq!(EffectAt::ticks_of(0.0), Ok(0));
        for wrong in [-0.1, f32::NAN, 61.0] {
            assert!(EffectAt::ticks_of(wrong).is_err(), "{wrong}");
        }
        for place in EffectPlace::ALL {
            assert_eq!(EffectPlace::from_name(place.name()), Some(place));
        }
    }
}
