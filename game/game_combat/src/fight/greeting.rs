//! A hand for whoever comes up to one of a zone's people who greets ([`Scene::greeter_near`]).
//!
//! If the player stands still in front of them for half a second, they're offered it: once, until they've gone away
//! again. As soon as they do anything else it's let go of. The game has no action to ask with, so standing there is
//! asking. The right hand is the blade's, too, so that's put away until they've gone or fight.
//!
//! It reads the simulation and tells it nothing: a run is the same with it or without.

use std::ops::RangeInclusive;

use sapphire_ecs::prelude::Entity;
use sapphire_gameplay::{ActorView, GroundMode};
use sapphire_math::Vec3;
use sapphire_stage::scene::joined::{HoldError, HoldKey, Source};
use sapphire_stage::scene::{Greeter, Scene};

use crate::LOG_TARGET;

/// How far apart the two stand, in metres between their feet: nearer, they'd have no room for their arms. From farther
/// off the heroine's hand has more than 1.2 arm's lengths to go, and they'd bend to reach.
const APART: RangeInclusive<f32> = 0.5..=0.85;

/// From how far off the player has gone away: past [`APART`], so that whoever sways on its edge isn't greeted twice.
const GONE: f32 = 2.0;

/// The cosine of how far either may face past the other: 30°.
const FACING: f32 = 0.866;

/// For how many ticks the player stands there first.
const STANDS: u32 = 30;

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
        APART.contains(&apart) && to.dot(self.faces) >= facing && -to.dot(greeter.faces) >= facing
    }
}

/// How far a greeting has come.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hand {
    /// It's not offered yet: for how many ticks they've stood there.
    Waits(u32),
    Offered,
    /// They've had it, or can't. The blade stays away if it was, as long as they don't act.
    Over {
        unarmed: bool,
    },
}

/// What a step has the scene do.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Asks {
    Nothing,
    Offer(Greeter),
    LetGo,
}

/// The player's greeting by whoever is near, from step to step.
#[derive(Debug)]
pub(super) struct Greeting {
    by: Option<Entity>,
    hand: Hand,
    hold: Option<HoldKey>,
}

impl Default for Greeting {
    fn default() -> Self {
        Self { by: None, hand: Hand::Waits(0), hold: None }
    }
}

impl Greeting {
    /// One whose hand is offered.
    #[cfg(test)]
    pub(super) fn offered() -> Self {
        Self { hand: Hand::Offered, ..Self::default() }
    }

    /// Whether the player's right hand is empty for it.
    pub(super) fn is_unarmed(&self) -> bool {
        matches!(self.hand, Hand::Offered | Hand::Over { unarmed: true })
    }

    /// Follows a step of the simulation, in which `player` was as `guest` says.
    pub(super) fn follow(&mut self, player: Entity, guest: &Guest, scene: &mut Scene) {
        match self.step(guest, scene.greeter_near(guest.at, GONE)) {
            Asks::Nothing => {}
            Asks::LetGo => {
                // One that's over already, as after a trip, isn't there to let go of.
                self.hold.take().map(|hold| scene.let_go(hold));
            }
            Asks::Offer(greeter) => match scene.hold(greeter.hold, &[greeter.who, player], Source::Runtime) {
                Ok(hold) => self.hold = Some(hold),
                // The next step asks again.
                Err(HoldError::NotNow(_)) => self.hand = Hand::Waits(STANDS),
                Err(HoldError::Never(error)) => {
                    tracing::warn!(target: LOG_TARGET, hold = %greeter.hold, %error, "nobody's greeted");
                    self.hand = Hand::Over { unarmed: false };
                }
            },
        }
    }

    fn step(&mut self, guest: &Guest, near: Option<Greeter>) -> Asks {
        let by = near.map(|greeter| greeter.who);
        if by != self.by {
            let had = std::mem::replace(&mut self.hand, Hand::Waits(0));
            self.by = by;
            return if had == Hand::Offered { Asks::LetGo } else { Asks::Nothing };
        }
        match self.hand {
            Hand::Waits(stood) => {
                let before = near.filter(|greeter| guest.stands && guest.is_before(greeter));
                self.hand = match before {
                    Some(greeter) if stood + 1 >= STANDS => {
                        self.hand = Hand::Offered;
                        return Asks::Offer(greeter);
                    }
                    Some(_) => Hand::Waits(stood + 1),
                    None => Hand::Waits(0),
                };
                Asks::Nothing
            }
            Hand::Offered if !guest.stands => {
                self.hand = Hand::Over { unarmed: !guest.acts };
                Asks::LetGo
            }
            Hand::Over { unarmed: true } if guest.acts => {
                self.hand = Hand::Over { unarmed: false };
                Asks::Nothing
            }
            Hand::Offered | Hand::Over { .. } => Asks::Nothing,
        }
    }
}

#[cfg(test)]
mod tests {
    use sapphire_core::Name;

    use super::*;

    /// A porter who faces +Z.
    fn porter() -> Greeter {
        Greeter { who: Entity::PLACEHOLDER, hold: Name::new("handshake"), at: Vec3::X, faces: Vec3::Z }
    }

    /// The player `apart` in front of them and `turned` past facing them, in degrees.
    fn guest(apart: f32, turned: f32) -> Guest {
        let faces = Vec3::new(turned.to_radians().sin(), 0.0, -turned.to_radians().cos());
        Guest { at: Vec3::X + Vec3::Z * apart, faces, stands: true, acts: false }
    }

    fn near(guest: &Guest) -> Option<Greeter> {
        Some(porter()).filter(|porter| porter.at.distance(guest.at) <= GONE)
    }

    /// How many steps of `guest` it takes until something's asked, and what, in five seconds at most.
    fn until(greeting: &mut Greeting, guest: Guest) -> Option<(u32, Asks)> {
        (1..=300).find_map(|tick| match greeting.step(&guest, near(&guest)) {
            Asks::Nothing => None,
            asks => Some((tick, asks)),
        })
    }

    /// Half a second after the player has come up to them, and not again until they've been away.
    #[test]
    fn the_porter_offers_a_hand_once_an_approach() {
        let mut greeting = Greeting::default();
        let (here, walks) = (guest(0.7, 0.0), Guest { stands: false, ..guest(0.7, 0.0) });
        for _ in 0..2 {
            assert_eq!(until(&mut greeting, walks), None, "nobody who walks by");
            assert_eq!(until(&mut greeting, here), Some((STANDS, Asks::Offer(porter()))));
            assert_eq!(until(&mut greeting, here), None, "it's held");
            assert_eq!(greeting.step(&walks, near(&walks)), Asks::LetGo);
            assert_eq!(until(&mut greeting, here), None, "they've had it");
            assert_eq!(until(&mut greeting, guest(GONE - 0.1, 0.0)), None);
            assert_eq!(until(&mut greeting, here), None, "that wasn't away");
            let away = guest(GONE + 0.1, 0.0);
            assert_eq!(until(&mut greeting, away), None);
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
            assert_eq!(until(&mut Greeting::default(), guest).is_some(), is_offered, "{guest:?}");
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
            until(&mut greeting, here).expect("offered");
            assert!(greeting.is_unarmed());
            assert_eq!(greeting.step(&leaves, near(&leaves)), Asks::LetGo);
            assert_eq!(greeting.is_unarmed(), is_unarmed, "{leaves:?}");
            greeting.step(&acts, near(&acts));
            assert!(!greeting.is_unarmed(), "whoever fights has their blade");
        }
    }
}
