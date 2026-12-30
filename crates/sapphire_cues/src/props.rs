//! What a fight's props sound like (M7 D3b): crates, barrels and baskets that are knocked, that land, and that slide or
//! roll.
//!
//! **A knock and a landing** are cues of the simulation's, [`PROP_HIT`](sapphire_gameplay::PROP_HIT) and
//! [`PROP_LANDED`](sapphire_gameplay::PROP_LANDED), each with a row in the table. They sound where the cue says it
//! happened, by what the prop is made of ([`SURFACE`](sapphire_audio::SURFACE)) and how hard it was ([`MOMENTUM`]). A
//! stack that falls sends dozens in a second, and few of them are let through ([`Knocks`]).
//!
//! **Sliding and rolling** go on, so they're loops ([`PROP_SCRAPE`], [`PROP_ROLL`]) that follow the prop
//! ([`PropRubs`]), and only the loudest few are heard.
//!
//! **Only what's on stage sounds.** A prop of a zone the stage isn't showing is somewhere nobody sees.

use sapphire_audio::{Emitter, EmitterId, ParameterValue};
use sapphire_core::Name;
use sapphire_gameplay::{Prop, PropId};
use sapphire_math::Vec3;

use crate::CueDispatcher;

/// The parameter that says how hard or how loud, in kg·m/s: what a blow or a landing gave a prop, or a prop's mass times
/// how fast it slides or rolls.
pub const MOMENTUM: Name = Name::new("momentum");
/// How fast a prop slides or rolls over what it lies on, in m/s.
pub const SPEED: Name = Name::new("speed");

/// The cue of a prop that slides, looped on it for as long as it does.
pub const PROP_SCRAPE: &str = "prop_scrape";
/// The cue of one that rolls.
pub const PROP_ROLL: &str = "prop_roll";

/// A prop on stage, for whoever hears it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeardProp {
    /// What it's made of, as its zone's document says. With none its cue plays its default.
    pub surface: Option<Name>,
}

/// One prop knocks once in this many ticks, 0.15 s: closer together two are one noise.
const EACH: u64 = 9;
/// Unless the next is this many times as hard. A crate that comes down on an edge falls flat a moment later, and it's the
/// second that's heard.
const HARDER: f32 = 2.0;
/// And all of them together this often in [`TOGETHER_TICKS`], 0.1 s, but for one that's [`HARDER`] than any of those: a
/// swordsman's own blow is heard over the pile that rattles behind them.
const TOGETHER: usize = 4;
const TOGETHER_TICKS: u64 = 6;
/// As many as are let through in [`EACH`] ticks. Harder and harder ones can be more, and then the first is forgotten early.
const HEARD: usize = TOGETHER * EACH.div_ceil(TOGETHER_TICKS) as usize;

#[derive(Clone, Copy, Debug)]
struct Knock {
    prop: PropId,
    tick: u64,
    momentum: f32,
}

/// The knocks and landings let through of late. It goes by the simulation's ticks, and a step tells of its hardest first,
/// so which are heard doesn't depend on the frame rate.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Knocks {
    heard: [Option<Knock>; HEARD],
    /// Where the next goes, over the oldest.
    next: usize,
}

impl Knocks {
    /// Whether this one is heard, which is noted if so.
    pub(crate) fn lets(&mut self, prop: PropId, tick: u64, momentum: f32) -> bool {
        let within =
            |ticks| self.heard.iter().flatten().filter(move |knock| tick.saturating_sub(knock.tick) < ticks);
        let far_harder = within(TOGETHER_TICKS).all(|knock| momentum >= HARDER * knock.momentum);
        if (within(TOGETHER_TICKS).count() >= TOGETHER && !far_harder)
            || within(EACH).any(|knock| knock.prop == prop && momentum < HARDER * knock.momentum)
        {
            return false;
        }
        self.heard[self.next] = Some(Knock { prop, tick, momentum });
        self.next = (self.next + 1) % HEARD;
        true
    }
}

/// How many props' sliding and rolling is heard at once.
pub const MAX_RUBS: usize = 2;
/// The first of their emitter IDs: over any actor's ([`emitter_of`](crate::emitter_of)), and under a zone's ambience's.
const FIRST_EMITTER: u32 = 0x9000_0000;
const EMITTERS: u32 = 0x1000_0000;
/// The least that's heard, in kg·m/s: a small crate pushed at a crawl.
const LEAST: f32 = 6.0;
/// How many times as loud another has to be to take the place of one that's heard, so that two alike don't take turns.
const LOUDER: f32 = 1.5;
/// How many ticks one that has stopped keeps its place, silent. A crate that's shoved along hops now and then, and its
/// scrape would start over each time.
const LINGERS: u32 = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Slides,
    Rolls,
}

/// One that's heard.
#[derive(Clone, Copy, Debug)]
struct Rub {
    prop: PropId,
    way: Way,
    at: Vec3,
    mass: f32,
    speed: f32,
    surface: Option<Name>,
    /// How many ticks it has been still.
    still: u32,
    /// Its loop has been asked for.
    started: bool,
}

impl Rub {
    fn momentum(&self) -> f32 {
        self.mass * self.speed
    }

    fn emitter(&self) -> EmitterId {
        let own = self.prop.serial().wrapping_mul(2).wrapping_add(u32::from(self.way == Way::Rolls));
        EmitterId(FIRST_EMITTER + own % EMITTERS)
    }
}

/// How fast `prop` goes this way over what it lies on.
fn speed_of(prop: &Prop, way: Way) -> f32 {
    match way {
        Way::Slides => prop.slides,
        Way::Rolls => prop.rolls,
    }
}

/// Which props are heard sliding and rolling.
#[derive(Clone, Copy, Debug, Default)]
pub struct PropRubs {
    heard: [Option<Rub>; MAX_RUBS],
}

impl PropRubs {
    /// After a step: listens to `props`, those on stage, has `cues` start the loop of each that's newly heard, and adds the
    /// emitters of all that are to `emitters`. A loop ends when its emitter isn't there any more. Allocates nothing where
    /// `emitters` has room for [`MAX_RUBS`].
    pub fn step<'a>(
        &mut self,
        props: impl Iterator<Item = &'a Prop> + Clone,
        surface_of: impl Fn(&Prop) -> Option<Name>,
        cues: &mut CueDispatcher,
        emitters: &mut Vec<Emitter>,
    ) {
        for slot in &mut self.heard {
            let Some(rub) = slot else { continue };
            let Some(prop) = props.clone().find(|prop| prop.id == rub.prop) else {
                *slot = None;
                continue;
            };
            (rub.at, rub.speed) = (prop.now.position, speed_of(prop, rub.way));
            rub.still = if rub.speed > 0.0 { 0 } else { rub.still + 1 };
            if rub.still > LINGERS {
                *slot = None;
            }
        }
        for prop in props {
            for way in [Way::Slides, Way::Rolls] {
                let speed = speed_of(prop, way);
                let momentum = prop.mass * speed;
                let known = |rub: &Rub| rub.prop == prop.id && rub.way == way;
                if momentum < LEAST || self.heard.iter().flatten().any(known) {
                    continue;
                }
                // The place nobody has, or the quietest one's.
                let quietest = self.heard.iter_mut().min_by(|a, b| {
                    let loud = |rub: &Option<Rub>| rub.map_or(-1.0, |rub| rub.momentum());
                    loud(a).total_cmp(&loud(b))
                });
                let Some(place) = quietest else { continue };
                if place.is_some_and(|rub| momentum < LOUDER * rub.momentum()) {
                    continue;
                }
                *place = Some(Rub {
                    prop: prop.id,
                    way,
                    at: prop.now.position,
                    mass: prop.mass,
                    speed,
                    surface: surface_of(prop),
                    still: 0,
                    started: false,
                });
            }
        }
        for rub in self.heard.iter_mut().flatten() {
            if !std::mem::replace(&mut rub.started, true) {
                let cue = Name::new(if rub.way == Way::Slides { PROP_SCRAPE } else { PROP_ROLL });
                cues.fire_on_emitter(cue, rub.emitter(), rub.surface);
            }
            let mut emitter = Emitter::new(rub.emitter(), rub.at, false);
            emitter.parameters = emitter
                .parameters
                .with(MOMENTUM, ParameterValue::Number(rub.momentum()))
                .with(SPEED, ParameterValue::Number(rub.speed));
            emitters.push(emitter);
        }
    }
}

#[cfg(test)]
mod tests {
    use sapphire_gameplay::{PropDesc, SimConfig, Simulation};
    use sapphire_physics::Shape;

    use super::*;

    fn ids<const N: usize>() -> [PropId; N] {
        let mut sim = Simulation::new(SimConfig::default());
        let desc = PropDesc::new(Shape::Sphere { radius: 0.2 }, Vec3::ZERO, 10.0);
        std::array::from_fn(|_| sim.add_prop(&desc).expect("there's room"))
    }

    #[test]
    fn one_prop_knocks_once_in_a_while_unless_the_next_is_far_harder() {
        let [a, b] = ids();
        let mut knocks = Knocks::default();
        assert!(knocks.lets(a, 100, 50.0));
        assert!(!knocks.lets(a, 100, 60.0), "in the same step");
        assert!(!knocks.lets(a, 108, 90.0));
        assert!(knocks.lets(b, 108, 1.0), "another's");
        assert!(knocks.lets(a, 108, 100.0), "as it falls flat");
        assert!(!knocks.lets(a, 116, 100.0));
        assert!(knocks.lets(a, 117, 100.0));
    }

    /// Four faint ones don't keep a hard one from being heard, and as many alike do.
    #[test]
    fn four_faint_knocks_dont_drown_a_hard_one() {
        let ids: [PropId; 12] = ids();
        let mut knocks = Knocks::default();
        assert!(ids[..4].iter().zip(100..).all(|(&id, tick)| knocks.lets(id, tick, 20.0)));
        assert!(!knocks.lets(ids[4], 104, 39.0));
        assert!(knocks.lets(ids[5], 104, 300.0));
        assert!(!knocks.lets(ids[6], 104, 300.0), "now that's what there is to beat");
        assert!(!knocks.lets(ids[5], 105, 500.0), "the same prop's");
        // Ever harder, which is more than there's room to remember: the loudest is still there.
        let mut knocks = Knocks::default();
        assert!(ids.iter().enumerate().all(|(at, &id)| knocks.lets(id, 200, 2.0_f32.powi(at as i32))));
        assert!(!knocks.lets(ids[0], 201, 2000.0));
    }

    /// A hundred crates that land all the time are heard no more often than four in a tenth of a second.
    #[test]
    fn however_many_land_few_are_heard() {
        let ids: [PropId; 100] = ids();
        let mut knocks = Knocks::default();
        let mut heard = Vec::new();
        for tick in 0..60_u64 {
            // Each step's hardest first.
            let some = ids.iter().cycle().skip(tick as usize * 7).take(8);
            heard.extend(some.filter(|&&id| knocks.lets(id, tick, 50.0)).map(|_| tick));
        }
        assert_eq!(heard.len(), 40);
        for from in 0..60 {
            let window = from..from + TOGETHER_TICKS;
            assert!(heard.iter().filter(|tick| window.contains(tick)).count() <= TOGETHER, "from {from}");
        }
    }
}
