//! A hand for whoever comes up to one of a zone's people who greets ([`Scene::greeter_near`]).
//!
//! If the player stands still in front of them for half a second, they're offered it: once, until they've gone away
//! again. Both let go after two seconds, or as soon as the player does anything else. The game has no action to ask with,
//! so standing there is asking. The blade is put away until they've gone or fight: it's in the hand that's shaken, and at
//! arm's length it would lie through whoever greets.
//!
//! How near they stand for it is the hold's own ([`Greeter::apart`]). How long it lasts and how soon it's offered again is
//! for here to say, as only a greeting has either.
//!
//! It reads the simulation and tells it nothing: a run is the same with it or without. **Each step decides**
//! ([`Greeting::follow`]), and the next frame has it done by a [`HoldKeeper`] ([`Greeting::carry_out`]): a hold is begun and
//! ended between frames, and beginning one allocates, which no step may.

use sapphire_ecs::prelude::Entity;
use sapphire_gameplay::{ActorView, GroundMode};
use sapphire_math::Vec3;
use sapphire_stage::scene::joined::{HoldKeeper, Source, WantedHold, Wish};
use sapphire_stage::scene::{Greeter, Scene};

/// From how far off the player has gone away: past where anybody is greeted from, so that whoever sways on that edge isn't
/// greeted twice.
const GONE: f32 = 2.0;

/// The cosine of how far either may face past the other: 30°.
const FACING: f32 = 0.866;

/// For how many ticks the player stands there first.
const STANDS: u32 = 30;

/// For how many ticks the hand is offered. Two that meet halfway need a third of a second of it, and one that goes all of
/// the way to a shoulder up to a second. Counted from the offer, so that it also ends if they never meet, or are torn apart.
const LASTS: u32 = 140;

/// Slower than this, in m/s, is standing.
const STILL: f32 = 0.05;

/// The player in one step, as a greeting looks at them.
#[derive(Clone, Copy, Debug)]
pub(super) struct Guest {
    at: Vec3,
    /// Which way they face on the ground.
    faces: Vec3,
    stands: bool,
    /// They make a move, are hit or play in a scene.
    acts: bool,
}

impl Guest {
    pub(super) fn of(player: &ActorView, plays_in_a_scene: bool) -> Self {
        let state = &player.controller.state;
        let acts = plays_in_a_scene || player.moves.current.is_some() || player.fighter.is_defeated();
        let is_still = state.mode == GroundMode::Grounded && state.velocity.length_squared() < STILL * STILL;
        let faces = Vec3::new(player.yaw.sin(), 0.0, player.yaw.cos());
        Self { at: player.position, faces, stands: is_still && !acts, acts }
    }

    /// Whether they stand in front of `greeter`, each facing the other.
    fn is_before(&self, greeter: &Greeter) -> bool {
        let to = (greeter.at - self.at).with_y(0.0);
        let apart = to.length();
        let facing = FACING * apart;
        let (least, most) = greeter.apart;
        (least..=most).contains(&apart) && to.dot(self.faces) >= facing && -to.dot(greeter.faces) >= facing
    }
}

/// How far a greeting has come.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hand {
    /// It's not offered yet: for how many ticks they've stood there.
    Waits(u32),
    /// By whom, and for how many ticks.
    Offered(Greeter, u32),
    /// They've had it, or can't. The blade stays away if it was, as long as they stay and don't act.
    Over { unarmed: bool },
}

/// The player's greeting by whoever is near, from step to step.
#[derive(Debug)]
pub(super) struct Greeting {
    by: Option<Entity>,
    hand: Hand,
    keeper: HoldKeeper,
    /// Whether the hand that's offered now was taken and torn away. They aren't given a second one for it.
    is_torn: bool,
}

impl Default for Greeting {
    fn default() -> Self {
        Self { by: None, hand: Hand::Waits(0), keeper: HoldKeeper::new(Source::Runtime), is_torn: false }
    }
}

impl Greeting {
    /// Nobody has greeted anybody, and nobody holds them ([`HoldKeeper::forget`]). It keeps its keeper, as a fight starts
    /// over in a step, which may not allocate.
    pub(super) fn forget(&mut self) {
        self.by = None;
        self.hand = Hand::Waits(0);
        self.is_torn = false;
        self.keeper.forget();
    }

    /// One that `greeter` has just offered.
    #[cfg(test)]
    pub(super) fn offered(greeter: Greeter) -> Self {
        Self { by: Some(greeter.who), hand: Hand::Offered(greeter, 0), ..Self::default() }
    }

    /// One that's over, with the player still there.
    #[cfg(test)]
    pub(super) fn over() -> Self {
        Self { hand: Hand::Over { unarmed: true }, ..Self::default() }
    }

    /// Whether the player's right hand is empty for it.
    pub(super) fn is_unarmed(&self) -> bool {
        matches!(self.hand, Hand::Offered(..) | Hand::Over { unarmed: true })
    }

    /// Follows a step of the simulation, in which the player was as `guest` says.
    pub(super) fn follow(&mut self, guest: &Guest, scene: &Scene) {
        self.step(guest, scene.greeter_near(guest.at, GONE));
    }

    /// Has the scene's `player` in a hold while a hand is offered, and in none otherwise. Once a frame, between frames.
    pub(super) fn carry_out(&mut self, player: Entity, scene: &mut Scene) {
        let Hand::Offered(greeter, _) = self.hand else {
            self.is_torn = false;
            self.keeper.follow(&[], scene);
            return;
        };
        let who = [greeter.who, player];
        let offered = [WantedHold { hold: greeter.hold, who: &who, number: 0 }];
        let wishes = self.keeper.follow(if self.is_torn { &[] } else { &offered }, scene);
        match wishes.first() {
            // The next step offers it again, if they still stand there.
            Some(Wish::Waits(_)) => self.hand = Hand::Waits(STANDS),
            Some(Wish::Never(_)) => self.hand = Hand::Over { unarmed: false },
            Some(Wish::Ended(_)) => self.is_torn = true,
            Some(Wish::On) | None => {}
        }
    }

    fn step(&mut self, guest: &Guest, near: Option<Greeter>) {
        let by = near.map(|greeter| greeter.who);
        if by != self.by {
            (self.by, self.hand) = (by, Hand::Waits(0));
            return;
        }
        self.hand = match self.hand {
            Hand::Waits(stood) => match near.filter(|greeter| guest.stands && guest.is_before(greeter)) {
                Some(greeter) if stood + 1 >= STANDS => Hand::Offered(greeter, 0),
                Some(_) => Hand::Waits(stood + 1),
                None => Hand::Waits(0),
            },
            Hand::Offered(greeter, ticks) if guest.stands && ticks + 1 < LASTS => {
                Hand::Offered(greeter, ticks + 1)
            }
            Hand::Offered(..) => Hand::Over { unarmed: !guest.acts },
            Hand::Over { unarmed } => Hand::Over { unarmed: unarmed && !guest.acts },
        };
    }
}

#[cfg(test)]
mod tests {
    use sapphire_core::Name;

    use super::*;

    /// A porter who faces +Z.
    fn porter() -> Greeter {
        Greeter {
            who: Entity::PLACEHOLDER,
            hold: Name::new("handshake"),
            apart: (0.5, 0.85),
            at: Vec3::X,
            faces: Vec3::Z,
        }
    }

    /// The player `apart` in front of them and `turned` past facing them, in degrees.
    fn guest(apart: f32, turned: f32) -> Guest {
        let faces = Vec3::new(turned.to_radians().sin(), 0.0, -turned.to_radians().cos());
        Guest { at: Vec3::X + Vec3::Z * apart, faces, stands: true, acts: false }
    }

    fn near(guest: &Guest) -> Option<Greeter> {
        Some(porter()).filter(|porter| porter.at.distance(guest.at) <= GONE)
    }

    /// How many steps of `guest` it takes until a hand is offered, or no longer is, in five seconds at most.
    fn until(greeting: &mut Greeting, guest: Guest, is_offered: bool) -> Option<u32> {
        (1..=300).find(|_| {
            greeting.step(&guest, near(&guest));
            matches!(greeting.hand, Hand::Offered(..)) == is_offered
        })
    }

    /// Half a second after the player has come up to them, for as long as it lasts, and not again until they've been away.
    #[test]
    fn the_porter_offers_a_hand_once_an_approach() {
        let mut greeting = Greeting::default();
        let (here, walks) = (guest(0.7, 0.0), Guest { stands: false, ..guest(0.7, 0.0) });
        for _ in 0..2 {
            assert_eq!(until(&mut greeting, walks, true), None, "nobody who walks by");
            assert_eq!(until(&mut greeting, here, true), Some(STANDS));
            assert_eq!(until(&mut greeting, here, false), Some(LASTS), "it ends though they stand there");
            assert_eq!(until(&mut greeting, here, true), None, "they've had it");
            assert!(greeting.is_unarmed(), "no blade lies across the hands as they part");
            assert_eq!(until(&mut greeting, guest(GONE - 0.1, 0.0), true), None);
            assert_eq!(until(&mut greeting, here, true), None, "that wasn't away");
            assert_eq!(until(&mut greeting, guest(GONE + 0.1, 0.0), true), None);
            assert!(!greeting.is_unarmed(), "whoever has gone has their blade");
        }
    }

    /// Whoever is too near, too far or turned away, or whom the porter doesn't face.
    #[test]
    fn whoever_isnt_before_them_is_offered_none() {
        let beside = Guest { at: Vec3::X * 1.7, faces: Vec3::NEG_X, ..guest(0.7, 0.0) };
        for (guest, is_offered) in [
            (guest(0.55, 0.0), true),
            (guest(0.8, 25.0), true),
            (guest(0.8, -25.0), true),
            (guest(0.45, 0.0), false),
            (guest(0.9, 0.0), false),
            (guest(0.7, 35.0), false),
            (guest(0.7, 180.0), false),
            (beside, false),
        ] {
            assert_eq!(until(&mut Greeting::default(), guest, true).is_some(), is_offered, "{guest:?}");
        }
    }

    /// At once, whether they walk, jump or are struck, and also if they're somewhere else at once.
    #[test]
    fn walking_off_lets_go() {
        let here = guest(0.7, 0.0);
        let acts = Guest { stands: false, acts: true, ..here };
        let gone = guest(9.0, 0.0);
        for (leaves, is_unarmed) in [(Guest { stands: false, ..here }, true), (acts, false), (gone, false)] {
            let mut greeting = Greeting::default();
            until(&mut greeting, here, true).expect("offered");
            assert!(greeting.is_unarmed());
            assert_eq!(until(&mut greeting, leaves, false), Some(1));
            assert_eq!(greeting.is_unarmed(), is_unarmed, "{leaves:?}");
            greeting.step(&acts, near(&acts));
            assert!(!greeting.is_unarmed(), "whoever fights has their blade");
        }
    }

    /// From how near is the hold's to say.
    #[test]
    fn a_greeting_goes_by_its_hold() {
        let greeter = Greeter { apart: (0.3, 0.45), ..porter() };
        let is_offered = |apart| {
            let mut greeting = Greeting::default();
            (0..STANDS + 1).for_each(|_| greeting.step(&guest(apart, 0.0), Some(greeter)));
            matches!(greeting.hand, Hand::Offered(..))
        };
        assert_eq!([0.25, 0.4, 0.7].map(is_offered), [false, true, false]);
    }
}
