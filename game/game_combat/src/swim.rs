//! A swimmer as presentation shows it (M6 A19): the bob of the rendered root on the water's waves, and the swim's
//! events for what draws rings on the water (W5).
//!
//! **Presentation only.** The simulation's surface is flat and its swimmer holds its line under it
//! (`sapphire_gameplay`'s controller); nothing here reaches a step or a checksum.
//!
//! - **The bob** ([`bob`]): a fighter swimming at the surface draws raised or lowered by the wave height under it,
//!   capped by the waves' own amplitude, while the simulation's body holds still. The waves come through
//!   [`WaveHeight`]: the stage's [`WaterTwin`] (M6 H1a), the zone's water bodies' waves at the frame's sea share,
//!   as the renderer draws them; an arena with no stage's water to follow has [`FlatWater`], which answers 0
//!   everywhere, so nothing is drawn anywhere but where the body is.
//! - **The events** ([`SwimEvents`]): enters, leaves, dives, surfacings and strokes, with whose they were, where,
//!   and the water's surface there. The first four are the controller's mode changing between the steps the arena
//!   follows, however many a frame has; a stroke is her graph's `swim_stroke` (a stroke clip's `stroke` marker, as
//!   her pose passes it on her own clock). They stay until their reader drains them (W5's rings on the water,
//!   drawn where `surface` says, and its entry, dive and leave splashes and their sounds; only the strokes' and
//!   steps' splashes and sounds go through the cue table, by her graph's events), so a frame of two steps keeps
//!   both steps' and a frame of none adds none. The list holds the newest [`MAX_SWIM_EVENTS`]: while nobody drains
//!   it, each past that drops the oldest, counted. A new run (the arena starting over) starts it empty.

use sapphire_core::Name;
use sapphire_gameplay::{ActorId, TraversalMode};
use sapphire_math::Vec3;
use sapphire_stage::water::WaterTwin;

/// The graph event her stroke clips send at each stroke (her graph's `events`).
pub const SWIM_STROKE: Name = Name::new("swim_stroke");

/// The most swim events kept until drained: past it, the oldest are counted and dropped.
pub const MAX_SWIM_EVENTS: usize = 16;

/// The water's waves as presentation reads them: the stage's [`WaterTwin`] of the GPU's waves (M6 H1a).
pub trait WaveHeight {
    /// The surface's height over its rest at `x`, `z` (metres, in the world), `seconds` into the water's clock.
    fn height(&self, x: f32, z: f32, seconds: f32) -> f32;
    /// The most the surface rises or falls from rest, in metres: the sea state's `max_amplitude`.
    fn max_amplitude(&self) -> f32;
}

/// The zone's water's waves, as the renderer draws them (M6 H1a): what the fight hands its arena.
impl WaveHeight for WaterTwin {
    fn height(&self, x: f32, z: f32, seconds: f32) -> f32 {
        WaterTwin::height(self, x, z, seconds)
    }

    fn max_amplitude(&self) -> f32 {
        WaterTwin::max_amplitude(self)
    }
}

/// Water at rest: every height 0, and no amplitude. What an arena has before it follows a stage's water.
#[derive(Clone, Copy, Debug, Default)]
pub struct FlatWater;

impl WaveHeight for FlatWater {
    fn height(&self, _x: f32, _z: f32, _seconds: f32) -> f32 {
        0.0
    }

    fn max_amplitude(&self) -> f32 {
        0.0
    }
}

/// How far a swimmer at `at` draws over where its body is, `seconds` into the water's clock (the presented world
/// time as the renderer's shaders read it, the clock the waves are drawn on, never an actor's own): the wave height
/// there,
/// capped by the waves' amplitude. Only a swimmer at the surface bobs ([`TraversalMode::Swimming`]): a diver is
/// under the waves, and anyone else isn't in them.
#[must_use]
pub fn bob(waves: &dyn WaveHeight, mode: TraversalMode, at: Vec3, seconds: f32) -> f32 {
    if mode != TraversalMode::Swimming {
        return 0.0;
    }
    let cap = waves.max_amplitude().abs();
    let height = waves.height(at.x, at.z, seconds);
    if height.is_finite() && cap.is_finite() { height.clamp(-cap, cap) } else { 0.0 }
}

/// What happened to a swimmer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwimEventKind {
    /// Into the water, at the surface.
    Enter,
    /// Out of it: onto the ground, over an edge, or by a move.
    Leave,
    /// Under the surface, from it.
    Dive,
    /// Back up to the surface from a dive.
    Surface,
    /// A stroke's sweep, at the surface or under it.
    Stroke,
}

impl SwimEventKind {
    /// The event a change of traversal mode from `was` to `now` makes, if any.
    #[must_use]
    pub const fn of_change(was: TraversalMode, now: TraversalMode) -> Option<Self> {
        use TraversalMode::{Diving, Swimming};
        match (was, now) {
            (Swimming, Diving) => Some(Self::Dive),
            (Diving, Swimming) => Some(Self::Surface),
            (Swimming | Diving, Swimming | Diving) => None,
            (_, Swimming | Diving) => Some(Self::Enter),
            (Swimming | Diving, _) => Some(Self::Leave),
            _ => None,
        }
    }
}

/// One swim event: what, whose, where its body was (a stroke's, its rendered root), and the surface over it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwimEvent {
    /// What happened.
    pub kind: SwimEventKind,
    /// Whose it was.
    pub actor: ActorId,
    /// Where, in the world: the feet, about `swim_line` under the surface at the surface.
    pub at: Vec3,
    /// The height of the water's surface over `at` at rest, in the world, where rings sit: none if `at` is in no
    /// water (a leave out over the side can be).
    pub surface: Option<f32>,
    /// The simulation's tick it happened at (M6 W5): its reader starts its ring that long ago, so events from steps
    /// no frame presented ring as they would have, not all at once. Presentation's alone, in no hash.
    pub tick: u64,
}

/// The swim events kept until their reader drains them: reserved, and never grown past [`MAX_SWIM_EVENTS`].
#[derive(Debug)]
pub struct SwimEvents {
    events: Vec<SwimEvent>,
    dropped: u64,
}

impl Default for SwimEvents {
    fn default() -> Self {
        Self { events: Vec::with_capacity(MAX_SWIM_EVENTS), dropped: 0 }
    }
}

impl SwimEvents {
    /// The events kept since the last drain, in the order they happened.
    #[must_use]
    pub fn events(&self) -> &[SwimEvent] {
        &self.events
    }

    /// How many of the oldest events a full list has dropped, over the arena's life.
    #[must_use]
    pub const fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Keeps `event` until drained, dropping the oldest (and counting it) if the list is full. Allocates nothing.
    pub fn push(&mut self, event: SwimEvent) {
        if self.events.len() == MAX_SWIM_EVENTS {
            self.events.remove(0);
            self.dropped += 1;
        }
        self.events.push(event);
    }

    /// Forgets every event kept, as a new run starts. The count of dropped ones stays.
    pub fn clear(&mut self) {
        self.events.clear();
    }

    /// Takes the events kept since the last drain, oldest first, leaving the list empty. Allocates nothing.
    pub fn drain(&mut self) -> std::vec::Drain<'_, SwimEvent> {
        self.events.drain(..)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_of_mode_is_the_event_it_makes() {
        use TraversalMode::{Climbing, Diving, Gliding, None, Swimming};
        let cases = [
            (None, Swimming, Some(SwimEventKind::Enter)),
            (Gliding, Swimming, Some(SwimEventKind::Enter)),
            (Swimming, Diving, Some(SwimEventKind::Dive)),
            (Diving, Swimming, Some(SwimEventKind::Surface)),
            (Swimming, None, Some(SwimEventKind::Leave)),
            (Diving, None, Some(SwimEventKind::Leave)),
            (Swimming, Swimming, Option::None),
            (None, Climbing, Option::None),
            (Climbing, Gliding, Option::None),
        ];
        for (was, now, kind) in cases {
            assert_eq!(SwimEventKind::of_change(was, now), kind, "{was:?} to {now:?}");
        }
    }

    struct Storm(f32);

    impl WaveHeight for Storm {
        fn height(&self, x: f32, _z: f32, _seconds: f32) -> f32 {
            x
        }

        fn max_amplitude(&self) -> f32 {
            self.0
        }
    }

    #[test]
    fn flat_water_bobs_nobody_and_waves_bob_a_surface_swimmer_within_their_amplitude() {
        let at = Vec3::new(0.2, 0.0, 0.0);
        assert_eq!(bob(&FlatWater, TraversalMode::Swimming, at, 3.0), 0.0);
        assert_eq!(bob(&Storm(0.35), TraversalMode::Swimming, at, 0.0), 0.2);
        assert_eq!(bob(&Storm(0.35), TraversalMode::Swimming, Vec3::new(2.0, 0.0, 0.0), 0.0), 0.35);
        assert_eq!(bob(&Storm(0.35), TraversalMode::Swimming, Vec3::new(-2.0, 0.0, 0.0), 0.0), -0.35);
        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(bob(&Storm(invalid), TraversalMode::Swimming, at, 0.), 0.);
            let bad = Vec3::new(invalid, 0., 0.);
            assert_eq!(bob(&Storm(0.35), TraversalMode::Swimming, bad, 0.), 0.);
        }
        for mode in [TraversalMode::Diving, TraversalMode::None, TraversalMode::Gliding] {
            assert_eq!(bob(&Storm(0.35), mode, at, 0.0), 0.0, "{mode:?}");
        }
    }

    #[test]
    fn a_full_list_drops_the_oldest_and_counts() {
        let mut events = SwimEvents::default();
        let event = SwimEvent {
            kind: SwimEventKind::Stroke,
            actor: ActorId::from_raw(1).expect("not zero"),
            at: Vec3::ZERO,
            surface: Some(1.2),
            tick: 0,
        };
        for at in 0..MAX_SWIM_EVENTS + 2 {
            events.push(SwimEvent { at: Vec3::X * at as f32, ..event });
        }
        assert_eq!((events.events().len(), events.dropped()), (MAX_SWIM_EVENTS, 2));
        assert_eq!(events.events()[0].at, Vec3::X * 2.0, "the two oldest dropped");
        assert_eq!(
            events.events()[MAX_SWIM_EVENTS - 1].at,
            Vec3::X * (MAX_SWIM_EVENTS + 1) as f32,
            "the newest kept"
        );
        assert_eq!(events.drain().count(), MAX_SWIM_EVENTS);
        assert!(events.events().is_empty());
        events.push(event);
        assert_eq!(events.events(), [event], "room again once drained");
    }
}
