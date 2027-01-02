//! Who of the fight holds whom from one frame to the next, and who has no blade drawn for it.
//!
//! A timeline says which of its roles hold each other at its playhead ([`TimelinePlayer::holds`]), and the fight who plays
//! them ([`fighter_of_role`]). Once a frame, before anybody is listed, a [`HoldKeeper`] is told what the last frame's playhead
//! wants: so a hold begins and ends a frame after the timeline has it do so. With no timeline nobody is wanted, so the end,
//! a skip and a restart let everybody go.
//!
//! The player's greeting is a wish of its own ([`super::greeting`]).
//!
//! **Blades:** whoever's right hand a timeline's hold needs has no blade drawn for as long as it's wanted, the player or a foe.
//! It would lie through the other. A weapon that's part of a foe's mesh can't be put away.
//!
//! [`TimelinePlayer::holds`]: sapphire_sequencer::TimelinePlayer::holds

use sapphire_core::Name;
use sapphire_ecs::prelude::*;
use sapphire_sequencer::HoldCue;
use sapphire_stage::RenderMesh;
use sapphire_stage::scene::Scene;
use sapphire_stage::scene::joined::{HoldKeeper, Source, WantedHold, Wish};
use sapphire_timeline::{MAX_HOLD_PEOPLE, MAX_HOLDS_ON};

use super::FightShow;
use crate::LOG_TARGET;
use crate::arena::ArenaActors;
use crate::timeline::fighter_of_role;

/// The timeline's holds, from frame to frame.
#[derive(Debug)]
pub(super) struct Holding {
    keeper: HoldKeeper,
    /// The timeline of which it was said that nobody plays a role, by its number.
    incomplete: Option<u32>,
}

impl Default for Holding {
    fn default() -> Self {
        Self { keeper: HoldKeeper::new(Source::Authored), incomplete: None }
    }
}

/// A hold of the timeline's, with its people.
#[derive(Clone, Copy, Debug)]
struct Cast {
    hold: Name,
    who: [Entity; MAX_HOLD_PEOPLE],
    people: usize,
    number: u64,
}

impl Cast {
    const NOBODY: Self =
        Self { hold: Name::new(""), who: [Entity::PLACEHOLDER; MAX_HOLD_PEOPLE], people: 0, number: 0 };

    /// None if nobody plays one of its roles. `timeline` is the number of the one playing, as the same hold in the next one is
    /// another.
    fn of(cue: HoldCue<'_>, timeline: u32, arena: &ArenaActors) -> Option<Self> {
        let number = u64::from(timeline) << 32 | u64::from(cue.from.to_bits());
        let mut cast = Self { hold: cue.hold, number, ..Self::NOBODY };
        for role in cue.who() {
            *cast.who.get_mut(cast.people)? = arena.entity(fighter_of_role(role, arena)?);
            cast.people += 1;
        }
        Some(cast)
    }

    fn wanted(&self) -> WantedHold<'_> {
        WantedHold { hold: self.hold, who: &self.who[..self.people], number: self.number }
    }
}

impl FightShow {
    /// Every hold is over, as a run starts over or the fight is in another zone. Whoever greeted the player isn't there any
    /// more. A timeline that goes on has its people hold each other anew.
    pub(super) fn forget_hands(&mut self) {
        self.greeting.forget();
        self.holding.keeper.forget();
    }

    /// Has everybody's hands do what the greeting and the timeline want of them, and puts blades away for it or gives them
    /// back. Once a frame, between frames.
    pub(super) fn follow_hands(&mut self, scene: &mut Scene) {
        self.greeting.carry_out(scene.character(), scene);

        let mut cast = [Cast::NOBODY; MAX_HOLDS_ON];
        let mut count = 0;
        if let (Some(show), Some(arena)) = (&self.timeline, &self.arena) {
            for cue in show.holds() {
                let Some(one) = Cast::of(cue, self.timeline_generation, arena) else {
                    if self.holding.incomplete.replace(self.timeline_generation)
                        != Some(self.timeline_generation)
                    {
                        tracing::warn!(target: LOG_TARGET, hold = %cue.hold, "nobody plays a role of a timeline's hold");
                    }
                    continue;
                };
                if let Some(place) = cast.get_mut(count) {
                    *place = one;
                    count += 1;
                }
            }
        }
        let wanted = cast.each_ref().map(Cast::wanted);
        let wanted = &wanted[..count];
        let wishes = self.holding.keeper.follow(wanted, scene);

        let needs_hand = |scene: &Scene, who: Entity| {
            let comes = wanted.iter().zip(&*wishes).filter(|(_, wish)| !matches!(wish, Wish::Never(_)));
            comes.into_iter().any(|(wanted, _)| {
                let place = wanted.who.iter().position(|person| *person == who);
                place.is_some_and(|place| scene.hold_book().has_right_hand(wanted.hold, place))
            })
        };
        let is_unarmed = self.greeting.is_unarmed() || needs_hand(scene, scene.character());
        self.put_blade_away(scene, is_unarmed);
        for warrior in &mut self.warriors {
            let Some(blade) = warrior.blade else { continue };
            let is_drawn = scene.world().entity(blade).contains::<RenderMesh>();
            if needs_hand(scene, warrior.body) {
                if is_drawn {
                    scene.world_mut().entity_mut(blade).remove::<RenderMesh>();
                    warrior.is_unarmed = true;
                }
            } else if std::mem::take(&mut warrior.is_unarmed)
                && let Some(mesh) = self.stocks.get(warrior.kind).and_then(|stock| stock.meshes.blade)
            {
                scene.world_mut().entity_mut(blade).insert(RenderMesh(mesh));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use sapphire_anim::Clip;
    use sapphire_gameplay::{Simulation, TickActions};
    use sapphire_math::{Mat4, Vec2, Vec3};
    use sapphire_render::MeshHandle;
    use sapphire_sequencer::Origin;
    use sapphire_stage::anim_graph::ClipTable;
    use sapphire_stage::bodies::RenderPose;
    use sapphire_stage::scene::Greeter;
    use sapphire_stage::scene::joined::{Ending, HoldNews};
    use sapphire_timeline::{Timeline, TimelineDocument};

    use super::super::greeting::Greeting;
    use super::super::scene_tests::{GRAPH_CLIP, Staged, clip, driver_of, fighting_on, graph, with_body};
    use super::*;

    const FRAME: f32 = 1.0 / 60.0;
    /// The heroine and a warrior stand face to face and shake hands from half a second on.
    const MEETING: &str = r#"characters: [
        (role: "hero", plays: [(row: "strike", from: 0.0, to: 3.0)], places: [(at: 0.0, position: (0.0, 0.0, 0.0))]),
        (role: "foe", places: [(at: 0.0, position: (0.0, 0.0, 0.6), yaw_degrees: 180.0)]),
    ], holds: [(hold: "handshake", who: ["hero", "foe"], from: 0.5, to: 1.5)]"#;

    fn cooked(what: &str) -> Arc<Timeline> {
        let text = format!(
            r#"(type: "sapphire::timeline::TimelineDocument", version: 5, data: (length: 3.0, clock: Real, {what}))"#
        );
        Arc::new(TimelineDocument::from_ron(&text).expect("it reads").cook().expect("it cooks"))
    }

    /// A fight of two who have bodies, each with a blade.
    struct Two<'a> {
        stage: Staged,
        table: ClipTable<'a>,
    }

    impl<'a> Two<'a> {
        fn new(clip: &'a [u8]) -> Self {
            let clip = Clip::read(clip).expect("a valid clip");
            let table = ClipTable::new(0, [(GRAPH_CLIP, Some(clip))].into_iter());
            let body = Arc::new(with_body().1);
            let driver = || driver_of(&table, &graph()).with_mesh_body(Some(body.clone()));
            let scenario = crate::arena::FIGHT_SCENARIO;
            let (mut stage, mut sim, cast): (_, Simulation, _) =
                fighting_on(driver().with_right_hand(1), driver(), scenario);
            stage.spawn_blade(MeshHandle::from_raw(9), Mat4::IDENTITY);
            sim.step(&TickActions::NEUTRAL);
            stage.follow_simulation(&sim, &cast);
            let mut two = Self { stage, table };
            two.frame();
            two
        }

        /// One frame as the fight has it.
        fn frame(&mut self) {
            self.stage.show.follow_hands(&mut self.stage.scene);
            self.stage.drive_arena_camera(FRAME, Vec2::ZERO, 0.0);
            self.stage.animate_fighters(&self.table, &self.table, 1.0);
            self.stage.frame_packet(1.0, Some((640, 360)));
            self.stage.end_frame();
        }

        fn frames(&mut self, seconds: f32) {
            (0..(seconds / FRAME).round() as usize).for_each(|_| self.frame());
        }

        /// Whether each of them has a blade drawn.
        fn blades(&self) -> [bool; 2] {
            let show = &self.stage.show;
            let blades = [show.blade.map(|held| held.entity), show.warriors[0].blade];
            blades.map(|blade| self.stage.world().entity(blade.expect("a blade")).contains::<RenderMesh>())
        }

        fn ended(&self) -> Option<Ending> {
            self.stage.hold_events().iter().find_map(|event| match event.what {
                HoldNews::Ended(how) => Some(how),
                _ => None,
            })
        }

        /// How the timeline's holds stand now.
        fn wishes(&mut self) -> Vec<Wish> {
            let who = [self.stage.character(), self.stage.show.warriors[0].body];
            let number = u64::from(self.stage.show.timeline_generation) << 32 | u64::from(0.5_f32.to_bits());
            let hold = WantedHold { hold: Name::new("handshake"), who: &who, number };
            self.stage.show.holding.keeper.follow(&[hold], &mut self.stage.scene).to_vec()
        }

        fn hips(&self) -> Mat4 {
            let pose = self.stage.world().get::<RenderPose>(self.stage.character()).expect("posed");
            Mat4::from(pose.palette()[2])
        }
    }

    fn turning() -> Vec<u8> {
        clip().to_cooked().expect("cooked").to_vec()
    }

    /// From just after the timeline has them hold each other until just after it doesn't. Neither has a blade drawn meanwhile.
    #[test]
    fn a_timelines_two_take_hands_and_let_go() {
        let clip = turning();
        let mut two = Two::new(&clip);
        two.stage.show.play_timeline(cooked(MEETING), Origin::default());
        two.frames(0.45);
        assert_eq!(two.blades(), [true; 2]);
        two.frames(0.1);
        assert_eq!(two.blades(), [false; 2]);
        for _ in 0..50 {
            two.frame();
            assert_eq!(two.ended(), None);
        }
        assert_eq!(two.wishes(), [Wish::On]);
        let ended: Vec<_> = (0..20).filter_map(|_| (two.frame(), two.ended()).1).collect();
        assert_eq!(ended, [Ending::LetGo]);
        assert_eq!(two.blades(), [true; 2]);
    }

    /// So does a run that starts over, and another timeline.
    #[test]
    fn a_skip_lets_go() {
        let clip = turning();
        let mut two = Two::new(&clip);
        for skips in [true, false] {
            two.stage.show.play_timeline(cooked(MEETING), Origin::default());
            two.frames(1.0);
            assert_eq!((two.wishes(), two.blades()), (vec![Wish::On], [false; 2]));
            if skips {
                two.stage.show.skip_timeline().expect("it can be skipped");
            } else {
                let empty = r#"characters: [(role: "hero")]"#;
                two.stage.show.play_timeline(cooked(empty), Origin::default());
            }
            let ended: Vec<_> = (0..3).filter_map(|_| (two.frame(), two.ended()).1).collect();
            assert_eq!(ended.len(), 1, "{ended:?}");
            assert_eq!(two.blades(), [true; 2]);
            two.frames(1.0);
        }
    }

    /// A run that starts over has nobody hold on, and its own timelines have their holds.
    #[test]
    fn a_run_that_starts_over_lets_go() {
        use sapphire_gameplay::replay::{SCENARIOS, find_scenario};
        let clip = turning();
        let mut two = Two::new(&clip);
        two.stage.show.play_timeline(cooked(MEETING), Origin::default());
        two.frames(1.0);
        assert_eq!(two.blades(), [false; 2]);
        let scenario = find_scenario(&SCENARIOS, crate::arena::FIGHT_SCENARIO).expect("listed");
        let (mut sim, cast) = scenario.start(scenario.config).expect("it starts");
        sim.step(&TickActions::NEUTRAL);
        two.stage.follow_simulation(&sim, &cast);
        two.frame();
        assert_eq!(two.blades(), [true; 2]);
        two.stage.show.play_timeline(cooked(MEETING), Origin::default());
        two.frames(1.0);
        assert_eq!((two.wishes(), two.blades()), (vec![Wish::On], [false; 2]));
    }

    /// A trip to another zone ends every hold and says so to nobody, and a timeline goes on through it. Its two hold each
    /// other there as well, until it has them let go.
    #[test]
    fn a_timeline_that_goes_on_in_another_zone_has_its_holds_again() {
        let clip = turning();
        let mut two = Two::new(&clip);
        two.stage.show.play_timeline(cooked(MEETING), Origin::default());
        two.frames(0.8);
        // Ends them as an arrival does.
        two.stage.scene.start_run_over();
        two.stage.show.forget_hands();
        two.frames(0.5);
        assert_eq!((two.ended(), two.blades()), (None, [false; 2]));
        let ended: Vec<_> = (0..20).filter_map(|_| (two.frame(), two.ended()).1).collect();
        assert_eq!(ended, [Ending::LetGo], "they held each other there");
        assert_eq!(two.blades(), [true; 2]);
    }

    /// A hold that's there as the scene begins waits until the scene has stood its two where they meet, or they'd take hands
    /// where they are and be torn apart.
    #[test]
    fn a_hold_from_the_beginning_waits_for_its_places() {
        let clip = turning();
        let mut two = Two::new(&clip);
        two.stage
            .show
            .play_timeline(cooked(&MEETING.replacen("from: 0.5", "from: 0.0", 1)), Origin::default());
        for _ in 0..60 {
            two.frame();
            assert_eq!(two.ended(), None);
        }
        assert_eq!(two.blades(), [false; 2]);
    }

    /// Nobody puts a blade away for a hold that can't be had.
    #[test]
    fn a_blade_stays_for_a_hold_that_never_comes() {
        let clip = turning();
        let mut two = Two::new(&clip);
        // The foe's mesh has no body.
        let warrior = two.stage.show.warriors[0].body;
        let driver = driver_of(&two.table, &graph());
        two.stage.world_mut().entity_mut(warrior).insert(driver);
        two.stage.show.play_timeline(cooked(MEETING), Origin::default());
        for _ in 0..80 {
            two.frame();
            assert!(two.blades() == [true; 2]);
        }
        assert!(matches!(two.wishes()[..], [Wish::Never(_)]), "{:?}", two.wishes());
    }

    /// A scene that begins where its two stand, or has them stay, tears nobody out. One that puts somebody elsewhere does.
    #[test]
    fn whoever_is_put_elsewhere_lets_go() {
        let clip = turning();
        let mut two = Two::new(&clip);
        let moves = MEETING.replacen(
            "places: [(at: 0.0, position: (0.0, 0.0, 0.0))]",
            "places: [(at: 0.0, position: (0.0, 0.0, 0.0)), (at: 1.0, position: (0.1, 0.0, 0.0)), \
             (at: 1.2, position: (4.0, 0.0, 0.0), ease: Cut)]",
            1,
        );
        two.stage.show.play_timeline(cooked(&moves), Origin::default());
        two.frames(1.15);
        assert_eq!(two.wishes(), [Wish::On]);
        let ended: Vec<_> = (0..6).filter_map(|_| (two.frame(), two.ended()).1).collect();
        assert_eq!(ended, [Ending::Left]);
    }

    /// The player is given one hand by whoever greets them. If it's torn away they aren't offered another for it.
    #[test]
    fn a_greetings_hand_that_is_torn_away_was_the_only_one() {
        let clip = turning();
        let mut two = Two::new(&clip);
        let stand = |two: &mut Two<'_>, fighter: usize, z: f32, yaw: f32| {
            let placed = sapphire_sequencer::Placed { position: Vec3::Z * z, yaw };
            two.stage.show.arena.as_mut().expect("an arena").stage_at(fighter, Some(placed), 1.0);
        };
        stand(&mut two, 0, 0.0, 0.0);
        stand(&mut two, 1, 0.6, std::f32::consts::PI);
        two.frames(0.1);
        let who = two.stage.show.warriors[0].body;
        let hold = Name::new("handshake");
        let greeter = Greeter { who, hold, apart: (0.5, 0.85), at: Vec3::Z * 0.6, faces: Vec3::NEG_Z };
        two.stage.show.greeting = Greeting::offered(greeter);
        two.frames(0.5);
        assert_eq!((two.ended(), two.blades()), (None, [false, true]));
        stand(&mut two, 0, -3.0, 0.0);
        let ended: Vec<_> = (0..3).filter_map(|_| (two.frame(), two.ended()).1).collect();
        assert_eq!(ended, [Ending::Left]);
        stand(&mut two, 0, 0.0, 0.0);
        for _ in 0..40 {
            two.frame();
            assert!(two.stage.hold_events().is_empty());
        }
        assert_eq!(two.blades(), [false, true], "it's away until they've gone");
    }

    /// The same row at the same place of the next timeline begins anew, out of the pose that it's in.
    #[test]
    fn the_same_row_again_blends() {
        let clip = turning();
        let mut two = Two::new(&clip);
        let row = r#"characters: [(role: "hero", plays: [(row: "strike", from: 0.0, to: 1.0)])]"#;
        let far = |one: Mat4, other: Mat4| one.x_axis.distance(other.x_axis);
        two.stage.show.play_timeline(cooked(row), Origin::default());
        two.frame();
        two.frames(0.1);
        let begun = two.hips();
        two.frames(0.7);
        let turned = two.hips();
        assert!(far(begun, turned) > 0.5);
        two.stage.show.play_timeline(cooked(row), Origin::default());
        two.frame();
        assert!(far(two.hips(), turned) < 0.5 * far(begun, turned), "no jump");
        two.frames(0.1);
        assert!(far(two.hips(), begun) < 0.5 * far(begun, turned), "and then it's the row's");
    }

    /// A role that nobody plays: the others' holds are still theirs, and it isn't asked for.
    #[test]
    fn a_hold_of_somebody_who_isnt_there_is_left_out() {
        let clip = turning();
        let mut two = Two::new(&clip);
        let more = MEETING.replacen(
            "holds: [",
            r#"holds: [(hold: "handshake", who: ["boss-captain", "hero"], from: 0.4, to: 1.5), "#,
            1,
        );
        let more = more.replacen("characters: [", r#"characters: [(role: "boss-captain"),"#, 1);
        two.stage.show.play_timeline(cooked(&more), Origin::default());
        two.frames(1.0);
        assert_eq!(two.wishes(), [Wish::On]);
        assert!(two.stage.show.holding.incomplete.is_some());
    }

    #[test]
    fn following_hands_allocates_nothing() {
        let clip = turning();
        let mut two = Two::new(&clip);
        two.stage.show.play_timeline(cooked(MEETING), Origin::default());
        two.frames(1.0);
        let Staged { scene, show, .. } = &mut two.stage;
        let ((), heap) = sapphire_core::alloc::count_in_scope(|| show.follow_hands(scene));
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(heap.allocations, 0);
        }
    }

    /// A fight starts over within a step, which may not allocate.
    #[test]
    fn forgetting_hands_allocates_nothing() {
        let clip = turning();
        let mut two = Two::new(&clip);
        two.stage.show.play_timeline(cooked(MEETING), Origin::default());
        two.frames(1.0);
        assert_eq!(two.wishes(), [Wish::On]);
        let show = &mut two.stage.show;
        let ((), heap) = sapphire_core::alloc::count_in_scope(|| show.forget_hands());
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(heap.allocations, 0);
        }
    }
}
