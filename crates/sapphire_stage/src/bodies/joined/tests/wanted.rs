//! Somebody wants holds from frame to frame, and is told how each stands.

use std::sync::{Arc, Mutex};

use sapphire_core::alloc;

use super::*;
use crate::scene::joined::{HoldKeeper, WantedHold, Wish};

const SHOULDER: Name = Name::new("hand_on_shoulder");

impl Stage {
    /// What `keeper` says of handshakes between these people, and then a frame.
    fn wants(&mut self, keeper: &mut HoldKeeper, pairs: &[[usize; 2]]) -> Vec<Wish> {
        let pairs: Vec<_> = pairs.iter().map(|&pair| (pair, 0)).collect();
        self.wants_by_number(keeper, &pairs)
    }

    fn wants_by_number(&mut self, keeper: &mut HoldKeeper, pairs: &[([usize; 2], u64)]) -> Vec<Wish> {
        let wishes = self.ask(keeper, pairs);
        self.frame(1.0);
        wishes
    }

    fn ask(&mut self, keeper: &mut HoldKeeper, pairs: &[([usize; 2], u64)]) -> Vec<Wish> {
        let who: Vec<_> = pairs.iter().map(|(pair, _)| pair.map(|who| self.people[who].entity)).collect();
        let wanted: Vec<_> = pairs
            .iter()
            .zip(&who)
            .map(|(&(_, number), who)| WantedHold { hold: HANDSHAKE, who, number })
            .collect();
        keeper.follow(&wanted, &mut self.scene).to_vec()
    }

    /// Whether these two are out of it once their hands are home, when nobody wants anything: no hold is left that was begun
    /// and forgotten.
    fn is_over(&mut self, keeper: &mut HoldKeeper, two: [usize; 2]) -> bool {
        (0..40).for_each(|_| _ = self.wants(keeper, &[]));
        !two.into_iter().any(|who| self.is_in(who))
    }
}

/// A frame has everybody in it, each in reach of nobody but their own partner.
fn four() -> Stage {
    let mut stage = Stage::pairs(SWAYS, 2);
    stage.frames(3, 1.0);
    stage
}

/// A hold is begun once, lasts while it's wanted, and ends with it. Another number is another hold.
#[test]
fn a_wish_is_answered() {
    let mut stage = Stage::pairs(SWAYS, 1);
    let mut keeper = HoldKeeper::new(Source::Authored);
    assert_eq!(stage.wants(&mut keeper, &[[0, 1]]), [Wish::Waits(NotNow::Midway)], "there was no frame yet");
    for frame in 0..60 {
        assert_eq!(stage.wants(&mut keeper, &[[0, 1]]), [Wish::On], "frame {frame}");
    }
    assert!(stage.hands(0, 1) < 0.005);
    // It's over and begins again within one frame.
    assert_eq!(stage.wants_by_number(&mut keeper, &[([0, 1], 1)]), [Wish::On]);
    let ended = stage.scene.hold_events().iter().filter(|event| event.what == HoldNews::Ended(Ending::LetGo));
    assert_eq!(ended.count(), 1);
    assert!(stage.is_over(&mut keeper, [0, 1]) && stage.hands(0, 1) > 0.1);
    // With a run that starts over every hold is over, and the keeper has to be told.
    assert_eq!(stage.wants(&mut keeper, &[[0, 1]]), [Wish::On]);
    stage.scene.start_run_over();
    keeper.forget();
    assert_eq!(stage.wants(&mut keeper, &[[0, 1]]), [Wish::On]);
    assert!(stage.is_in(0));
}

/// What can't be had is said so for as long as it's wanted, and isn't asked for again, not even if it could be had by then.
#[test]
fn what_never_comes_is_asked_for_once() {
    let mut stage = four();
    let mut keeper = HoldKeeper::new(Source::Authored);
    let who = [0, 1].map(|who| stage.people[who].entity);
    let wave = WantedHold { hold: Name::new("wave"), who: &who, number: 0 };
    let never = [Wish::Never(Never::NoSuchHold)];
    assert_eq!(*keeper.follow(&[wave], &mut stage.scene), never);
    let book = include_str!("../../../../default_holds.ron").replacen("handshake", "wave", 1);
    stage.scene.set_holds(HoldBook::from_ron(&book).expect("a good book"));
    assert_eq!(*keeper.follow(&[wave], &mut stage.scene), never);
    assert_eq!(*keeper.follow(&[], &mut stage.scene), []);
    assert_eq!(*keeper.follow(&[wave], &mut stage.scene), [Wish::On]);
    let all = [who[0]; 7];
    let crowd = WantedHold { hold: wave.hold, who: &all, number: 0 };
    assert_eq!(*keeper.follow(&[crowd], &mut stage.scene), [Wish::Never(Never::WrongPeople)]);
}

/// Somebody in the middle of three holds both of the others' hands, and one of those falls. That hold is over and the other
/// stays. Whoever still wants it is told of the end once, and then waits.
#[test]
fn who_falls_is_out_and_the_rest_hold_on() {
    let mut stage = Stage::pairs(SWAYS, 1);
    stage.spawn(Mat4::from_rotation_translation(Quat::from_rotation_y(PI), Vec3::new(0.5, 0.0, 0.5)), 60.0);
    stage.frames(3, 1.0);
    let mut keeper = HoldKeeper::new(Source::Authored);
    let [a, b, c] = [0, 1, 2].map(|who| stage.people[who].entity);
    let (shake, shoulder) = ([a, b], [c, b]);
    let wanted = [(HANDSHAKE, &shake), (SHOULDER, &shoulder)];
    let wanted = wanted.map(|(hold, who)| WantedHold { hold, who, number: 0 });
    let mut frame = |stage: &mut Stage| {
        let wishes = keeper.follow(&wanted, &mut stage.scene).to_vec();
        stage.frame(1.0);
        wishes
    };
    for _ in 0..60 {
        assert_eq!(frame(&mut stage), [Wish::On; 2]);
    }
    let mut ragdoll = fall();
    ragdoll.ask(Blow::default());
    assert!(ragdoll.take_slot(&mut stage.slots));
    stage.people[2].fall = Some(ragdoll);
    assert_eq!(frame(&mut stage), [Wish::On; 2], "the frame that they fall in");
    assert_eq!(frame(&mut stage), [Wish::On, Wish::Ended(Ending::Left)]);
    for _ in 0..30 {
        assert_eq!(frame(&mut stage), [Wish::On, Wish::Waits(NotNow::NotDrawn)]);
        assert!(stage.hands(0, 1) < 0.01, "{}", stage.hands(0, 1));
    }
    stage.people[2].fall = None;
    frame(&mut stage);
    assert_eq!(frame(&mut stage), [Wish::On; 2], "back on their feet they're held again");
}

/// A chain that's wanted all at once, in an order that would make two groups of it.
#[test]
fn what_joins_a_hold_goes_first() {
    let mut stage = four();
    let mut keeper = HoldKeeper::new(Source::Authored);
    assert_eq!(stage.wants(&mut keeper, &[[0, 1], [2, 3], [1, 2]]), [Wish::On; 3]);
    assert_eq!(stage.groups().groups().len(), 1);
}

/// Somebody is to go over from one group to another. What's wanted of them meanwhile in the old one would keep them there, so
/// it waits behind that, and what shares somebody with it in turn does too.
#[test]
fn nothing_overtakes_whoever_waits() {
    let mut stage = four();
    let mut keeper = HoldKeeper::new(Source::Authored);
    assert_eq!(stage.wants(&mut keeper, &[[0, 1]]), [Wish::On]);
    assert_eq!(stage.wants_by_number(&mut keeper, &[([0, 1], 0), ([2, 3], 1)]), [Wish::On; 2]);
    for _ in 0..30 {
        stage.wants_by_number(&mut keeper, &[([0, 1], 0), ([2, 3], 1)]);
    }
    let wanted = [([0, 1], 0), ([1, 2], 0), ([2, 3], 2)];
    let two = Wish::Waits(NotNow::TwoGroups);
    assert_eq!(stage.wants_by_number(&mut keeper, &wanted), [Wish::On, two, two]);
    let came = (1..60).find(|_| stage.wants_by_number(&mut keeper, &wanted) == [Wish::On; 3]);
    assert!(came.is_some_and(|frames| frames < 40), "{came:?}");
}

/// Somebody lies on the ground as the scene begins. Whoever was to hold them has a hand for the others all the same, in
/// whichever order they're listed, and holds them too once they're up.
#[test]
fn whoever_isnt_drawn_keeps_nobody_waiting() {
    let mut stage = Stage::pairs(SWAYS, 1);
    stage.spawn(Mat4::from_rotation_translation(Quat::from_rotation_y(PI), Vec3::new(0.5, 0.0, 0.5)), 60.0);
    stage.frames(3, 1.0);
    let mut ragdoll = fall();
    ragdoll.ask(Blow::default());
    assert!(ragdoll.take_slot(&mut stage.slots));
    stage.people[2].fall = Some(ragdoll);
    stage.frame(1.0);
    let mut keeper = HoldKeeper::new(Source::Authored);
    let [a, b, c] = [0, 1, 2].map(|who| stage.people[who].entity);
    let (shoulder, shake) = ([c, b], [a, b]);
    let wanted = [(SHOULDER, &shoulder), (HANDSHAKE, &shake)];
    let wanted = wanted.map(|(hold, who)| WantedHold { hold, who, number: 0 });
    for _ in 0..30 {
        let wishes = keeper.follow(&wanted, &mut stage.scene);
        assert_eq!(*wishes, [Wish::Waits(NotNow::NotDrawn), Wish::On]);
        stage.frame(1.0);
    }
    stage.people[2].fall = None;
    stage.frame(1.0);
    assert_eq!(*keeper.follow(&wanted, &mut stage.scene), [Wish::On; 2]);
}

/// Those past what there's room for aren't asked for, and the same hold twice is one.
#[test]
fn there_is_room_for_as_many_as_a_timeline_has() {
    let mut stage = four();
    let mut keeper = HoldKeeper::new(Source::Authored);
    let many: Vec<_> =
        (0..sapphire_timeline::MAX_HOLDS_ON as u64 + 1).map(|number| ([0, 1], number)).collect();
    let wishes = stage.ask(&mut keeper, &many);
    assert_eq!(wishes.len(), sapphire_timeline::MAX_HOLDS_ON);
    assert_eq!(stage.ask(&mut keeper, &[([0, 1], 0), ([0, 1], 0)]), [Wish::On; 2]);
    assert!(stage.is_over(&mut keeper, [0, 1]));
}

/// Whoever has to wait is asked for with every frame, whatever the reason and whatever their size, and that takes nothing
/// from the heap.
#[test]
fn waiting_allocates_nothing() {
    let mut stage = Stage::pairs(SWAYS, 3);
    // Two who are drawn larger than their mesh was made, for whom there's no room on that tier.
    for who in [4, 5] {
        stage.people[who].root *= Mat4::from_scale(Vec3::splat(1.15));
    }
    stage.frames(3, 1.0);
    stage.scene.set_motion_tier(TierId::MobileLow);
    let mut keeper = HoldKeeper::new(Source::Authored);
    let who = [[0, 1], [4, 5]].map(|pair| pair.map(|who| stage.people[who].entity));
    let wanted = who.each_ref().map(|who| WantedHold { hold: HANDSHAKE, who, number: 0 });
    let waits = [Wish::On, Wish::Waits(NotNow::NoRoom)];
    for _ in 0..3 {
        assert_eq!(*keeper.follow(&wanted, &mut stage.scene), waits);
        stage.frame(1.0);
    }
    let (wishes, heap) = alloc::count_in_scope(|| {
        (0..100).filter(|_| *keeper.follow(&wanted, &mut stage.scene) == waits).count()
    });
    assert_eq!(wishes, 100);
    if alloc::PER_THREAD_COUNTS {
        assert_eq!(heap.allocations, 0);
    }
}

/// What's logged, by its message.
#[derive(Clone, Default)]
pub(super) struct Said(Arc<Mutex<Vec<String>>>);

impl Said {
    /// How often something was that begins like this.
    pub(super) fn times(&self, begins: &str) -> usize {
        self.0.lock().unwrap().iter().filter(|said| said.starts_with(begins)).count()
    }
}

impl tracing::field::Visit for Said {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0.lock().unwrap().push(format!("{value:?}"));
        }
    }
}

impl tracing::Subscriber for Said {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.target() == crate::LOG_TARGET
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        event.record(&mut self.clone());
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// A hold that doesn't come is said so once, after a second of the world's time.
#[test]
fn who_waits_for_long_is_said_once() {
    let mut stage = four();
    stage.people[1].pace = AnimPace::Hold { off_screen: true };
    stage.people[1].cut = true;
    let said = Said::default();
    let mut keeper = HoldKeeper::new(Source::Authored);
    let (mut waited, mut counts) = (0, Vec::new());
    tracing::subscriber::with_default(said.clone(), || {
        for _ in 0..150 {
            stage.scene.step();
            let waits = stage.wants(&mut keeper, &[[0, 1]]) == [Wish::Waits(NotNow::NotDrawn)];
            waited = if waits { waited + 1 } else { 0 };
            let count = said.times("a hold still waits");
            counts.push((waited, count));
        }
    });
    assert_eq!(counts.iter().find(|(_, count)| *count == 1), Some(&(61, 1)), "{counts:?}");
    assert_eq!(counts.last().map(|(_, count)| count), Some(&1));
}
