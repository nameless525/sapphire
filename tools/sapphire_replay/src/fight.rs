//! What a run was as a fight, to tell whether two runs were the same one: every cue on its tick, and where everyone
//! stood and every prop lay each second.
//!
//! A checksum answers for the last bit, so a change of tables that nobody could see moves it. A replay's actions
//! are worth keeping while they still give the fight they were recorded for, and that's what [`Fight`] compares.
//! The suite keeps the fight of each replay that reaches its checksums ([`keep`]), and `--update` holds the run on
//! new tables to it ([`kept`]).

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use sapphire_core::Name;
use sapphire_gameplay::replay::{CHECKPOINT_EVERY, ChecksumFile, RecordedTrail};
use sapphire_gameplay::{About, CueEvent, CueFrom, HitCue, Simulation, StateHasher};
use sapphire_playtest::write_artifact;

/// The first line of a kept fight. A new layout is a new number, and then what was kept counts as nothing.
pub const HEADER: &str = "fight 3";

/// How far from where they stood somebody may stand and still be in the same fight, and a prop from where it lay. The
/// walks need this: nine of them have no cue at all, so by cues alone one that stops at a wall it used to climb would
/// pass.
const NEAR: f32 = 0.05;

/// How far a prop may be turned from how it lay, in degrees: about as far as a barrel 20 cm in radius turns while it
/// rolls [`NEAR`]. A crate that was spun and kept its place lies another way.
const TURNED: f32 = 15.0;

/// Where an actor stood.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stand {
    tick: u32,
    actor: u32,
    health: u32,
    position: [f32; 3],
}

/// Where a prop's middle was and how it was turned, in the zone the run was in.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lay {
    tick: u32,
    /// Its [`serial`](sapphire_gameplay::PropId::serial).
    prop: u32,
    position: [f32; 3],
    rotation: [f32; 4],
}

/// A run as a fight.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fight {
    /// Each cue with its tick, as the text [`describe`] gives.
    cues: Vec<(u32, String)>,
    stands: Vec<Stand>,
    lays: Vec<Lay>,
    /// Cues there was no room for, which no list has.
    dropped: u64,
}

/// A cue without where on a body it landed and when within the tick: those move with the last bits. A name is its
/// hash, since a build knows the text of only the names it has met.
fn describe(event: &CueEvent) -> String {
    let from = match event.from {
        CueFrom::Actor(actor) => format!("actor {}", actor.raw()),
        CueFrom::Prop(prop) => format!("prop {}", prop.serial()),
    };
    let hit = |kind: &str, hit: HitCue| {
        format!(
            " {kind} actor {}, hurtbox {}, {:?}, damage {}, poise {}, hitstop {}, {:?}",
            hit.target.raw(),
            hit.hurtbox,
            hit.weight,
            hit.damage,
            hit.poise,
            hit.hitstop,
            hit.outcome
        )
    };
    let about = match event.about {
        About::Nothing => String::new(),
        About::Hit(cue) => hit("hits", cue),
        About::Outcome(cue) => hit("ends", cue),
        About::PropHit(cue) => format!(" by actor {}", cue.by.raw()),
        About::PropLanded(_) => " lands".to_owned(),
    };
    format!("{from}: {:016x}{about}", event.cue.as_u64())
}

/// `cue` with its name's text, if this build knows it.
fn readable(cue: &str) -> String {
    let named = cue.split_once(": ").and_then(|(from, rest)| {
        let hash = u64::from_str_radix(rest.get(..16)?, 16).ok()?;
        Some(format!("{from}: {}{}", Name::from_u64(hash), &rest[16..]))
    });
    named.unwrap_or_else(|| cue.to_owned())
}

impl Fight {
    /// Takes in the step `sim` has just run, the run's `tick`th of `ticks`.
    pub fn after_step(&mut self, sim: &Simulation, tick: u32, ticks: u32) {
        self.cues.extend(sim.cues().map(|event| (tick, describe(&event))));
        self.dropped = sim.stats().cues_dropped;
        if tick.is_multiple_of(CHECKPOINT_EVERY) || tick == ticks {
            self.stands.extend(sim.actors().map(|actor| Stand {
                tick,
                actor: actor.id.raw(),
                health: actor.fighter.health(),
                position: actor.position.to_array(),
            }));
            self.lays.extend(sim.props().iter().map(|prop| Lay {
                tick,
                prop: prop.id.serial(),
                position: prop.now.position.to_array(),
                rotation: prop.now.rotation.to_array(),
            }));
        }
    }

    /// Where `new` first went another way, with what both have there. `None` if it's the same fight.
    #[must_use]
    pub fn first_difference(&self, new: &Self) -> Option<String> {
        let cue = first_other(&self.cues, &new.cues, |old, new| old == new).map(|(old, new)| {
            let tick = [old, new].into_iter().flatten().map(|cue| cue.0).min().expect("one has a cue here");
            let say = |cue: Option<&(u32, String)>| {
                cue.map_or("nothing more".to_owned(), |(tick, cue)| {
                    format!("{} at tick {tick}", readable(cue))
                })
            };
            (tick, format!("it was `{}`, and is `{}`", say(old), say(new)))
        });
        let stand = first_other(&self.stands, &new.stands, Stand::is_near).map(|(old, new)| {
            let tick = [old, new].into_iter().flatten().map(|stand| stand.tick).min();
            let say = |stand: Option<&Stand>| stand.map_or("nobody".to_owned(), Stand::say);
            (tick.expect("one has somebody here"), format!("it was {}, and is {}", say(old), say(new)))
        });
        let lay = first_other(&self.lays, &new.lays, Lay::is_near).map(|(old, new)| {
            let tick = [old, new].into_iter().flatten().map(|lay| lay.tick).min();
            let say = |lay: Option<&Lay>| lay.map_or("no prop".to_owned(), Lay::say);
            let turn = match (old, new) {
                (Some(old), Some(new)) if (old.tick, old.prop) == (new.tick, new.prop) => old.turn_to(new),
                _ => 0.0,
            };
            let turned =
                if is_small(turn) { String::new() } else { format!(", turned by {turn:.0} degrees") };
            (tick.expect("one has a prop here"), format!("it was {}, and is {}{turned}", say(old), say(new)))
        });
        // Of two at one tick it's the first here: a cue is the clearest, and somebody elsewhere says more than a prop.
        let first = [cue, stand, lay].into_iter().flatten().min_by_key(|&(tick, _)| tick);
        match first {
            Some((tick, what)) => Some(format!("first at tick {tick}: {what}")),
            None if self.dropped != new.dropped => {
                Some(format!("{} cues had no room, and {} have none", self.dropped, new.dropped))
            }
            None => None,
        }
    }

    fn to_text(&self, of: &str) -> String {
        let mut text = format!("{HEADER}\n{of}\ndropped {}\n", self.dropped);
        for (tick, cue) in &self.cues {
            let _ = writeln!(text, "cue {tick} {cue}");
        }
        for Stand { tick, actor, health, position: [x, y, z] } in &self.stands {
            let _ = writeln!(text, "stand {tick} {actor} {health} {x} {y} {z}");
        }
        for Lay { tick, prop, position: [x, y, z], rotation: [i, j, k, w] } in &self.lays {
            let _ = writeln!(text, "lay {tick} {prop} {x} {y} {z} {i} {j} {k} {w}");
        }
        text
    }

    /// Reads what [`Self::to_text`] wrote of the same recording. `None` for anything else.
    fn parse(text: &str, of: &str) -> Option<Self> {
        let mut lines = text.lines();
        if lines.next()? != HEADER || lines.next()? != of {
            return None;
        }
        let mut fight =
            Self { dropped: lines.next()?.strip_prefix("dropped ")?.parse().ok()?, ..Self::default() };
        for line in lines {
            if let Some(cue) = line.strip_prefix("cue ") {
                let (tick, cue) = cue.split_once(' ')?;
                fight.cues.push((tick.parse().ok()?, cue.to_owned()));
                continue;
            }
            let (kind, rest) = line.split_once(' ')?;
            let mut fields = rest.split(' ');
            let mut number = || fields.next()?.parse().ok();
            let (tick, id) = (number()?, number()?);
            let health = if kind == "stand" { Some(number()?) } else { None };
            let mut length = || fields.next()?.parse::<f32>().ok();
            let position = [length()?, length()?, length()?];
            match (kind, health) {
                ("stand", Some(health)) => fight.stands.push(Stand { tick, actor: id, health, position }),
                ("lay", _) => {
                    let rotation = [length()?, length()?, length()?, length()?];
                    fight.lays.push(Lay { tick, prop: id, position, rotation });
                }
                _ => return None,
            }
        }
        Some(fight)
    }
}

/// Whether two places are within [`NEAR`].
fn are_near(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum::<f32>() <= NEAR * NEAR
}

/// Whether a turn in degrees is within [`TURNED`]. One that isn't a number is not.
fn is_small(turn: f32) -> bool {
    turn <= TURNED
}

impl Stand {
    fn is_near(&self, other: &Self) -> bool {
        (self.tick, self.actor, self.health) == (other.tick, other.actor, other.health)
            && are_near(self.position, other.position)
    }

    fn say(&self) -> String {
        let Self { actor, health, position: [x, y, z], .. } = self;
        format!("actor {actor} at ({x:.2}, {y:.2}, {z:.2}) with {health} health")
    }
}

impl Lay {
    fn is_near(&self, other: &Self) -> bool {
        (self.tick, self.prop) == (other.tick, other.prop)
            && are_near(self.position, other.position)
            && is_small(self.turn_to(other))
    }

    /// How far it was turned to lie as `other` does, in degrees, about whatever axis. A rotation and its negative are
    /// the same one.
    fn turn_to(&self, other: &Self) -> f32 {
        let dot = self.rotation.iter().zip(other.rotation).map(|(a, b)| a * b).sum::<f32>();
        2.0 * dot.abs().clamp(0.0, 1.0).acos().to_degrees()
    }

    fn say(&self) -> String {
        let Self { prop, position: [x, y, z], .. } = self;
        format!("prop {prop} at ({x:.2}, {y:.2}, {z:.2})")
    }
}

/// The first place where two lists differ, with what each has there.
fn first_other<'a, T>(
    old: &'a [T],
    new: &'a [T],
    same: impl Fn(&T, &T) -> bool,
) -> Option<(Option<&'a T>, Option<&'a T>)> {
    let agree = old.iter().zip(new).take_while(|(old, new)| same(old, new)).count();
    (agree < old.len().max(new.len())).then(|| (old.get(agree), new.get(agree)))
}

/// What a fight was played on and is of: the tables, the recording's whole file and the checksums it reached. So one
/// that another branch or a later run left behind answers for nothing here.
fn recording(tables: u64, file: &[u8], trail: &RecordedTrail) -> String {
    let digest = |bytes: &[u8]| {
        let mut hash = StateHasher::new();
        hash.bytes(bytes);
        hash.finish()
    };
    let mut checksums = ChecksumFile::new("any");
    checksums.set("it", trail.clone());
    format!(
        "on tables {tables:016x}, of file {:016x}, reaching {:016x}",
        digest(file),
        digest(checksums.to_text().as_bytes())
    )
}

fn path(out: &Path, name: &str, extension: &str) -> PathBuf {
    out.join("fights").join(format!("{name}.{extension}"))
}

fn write(path: &Path, text: &str) -> anyhow::Result<()> {
    let dir = path.parent().expect("it's in `fights`");
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    write_artifact(path, text.as_bytes()).with_context(|| format!("writing {}", path.display()))
}

/// Keeps the fight of the replay in `file`, which reached `trail`, its recorded checksums, on `tables`, for a later
/// [`kept`].
pub fn keep(
    out: &Path,
    name: &str,
    tables: u64,
    file: &[u8],
    trail: &RecordedTrail,
    fight: &Fight,
) -> anyhow::Result<()> {
    write(&path(out, name, "txt"), &fight.to_text(&recording(tables, file, trail)))
}

/// The fight [`keep`] kept of just this recording on just the tables it names.
pub fn kept(out: &Path, name: &str, tables: u64, file: &[u8], trail: &RecordedTrail) -> Option<Fight> {
    let text = fs::read_to_string(path(out, name, "txt")).ok()?;
    Fight::parse(&text, &recording(tables, file, trail))
}

/// Writes a fight that went another way beside the one kept, for whoever compares them, and says where.
pub fn write_other(out: &Path, name: &str, fight: &Fight) -> anyhow::Result<PathBuf> {
    let path = path(out, name, "new.txt");
    write(&path, &fight.to_text("another fight"))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HIT: &str =
        "actor 1: 0000000000000007 hits actor 2, hurtbox 0, Light, damage 12, poise 5, hitstop 4, Flinched";

    fn stand(tick: u32, actor: u32) -> Stand {
        Stand { tick, actor, health: 100, position: [1.0, 0.0, 2.5] }
    }

    fn lay(tick: u32, prop: u32) -> Lay {
        Lay { tick, prop, position: [-3.0, 0.4, 6.0], rotation: [0.0, 0.0, 0.0, 1.0] }
    }

    /// `degrees` about the vertical.
    fn about_y(degrees: f32) -> [f32; 4] {
        let (sin, cos) = (degrees.to_radians() / 2.0).sin_cos();
        [0.0, sin, 0.0, cos]
    }

    /// Two cues, and two people and two props for a second.
    fn fight() -> Fight {
        Fight {
            cues: vec![(12, HIT.to_owned()), (30, "actor 2: 0000000000000009".to_owned())],
            stands: vec![stand(60, 1), stand(60, 2)],
            lays: vec![lay(60, 0), lay(60, 7)],
            dropped: 0,
        }
    }

    fn difference(change: impl FnOnce(&mut Fight)) -> Option<String> {
        let mut other = fight();
        change(&mut other);
        fight().first_difference(&other)
    }

    #[track_caller]
    fn differs(change: impl FnOnce(&mut Fight), says: &[&str]) {
        let difference = difference(change).expect("another fight");
        for part in says {
            assert!(difference.contains(part), "{part:?} isn't in {difference:?}");
        }
    }

    #[test]
    fn a_cue_more_or_less_or_elsewhere_is_another_fight() {
        assert_eq!(difference(|_| {}), None);
        differs(|new| new.cues[0].0 = 13, &["first at tick 12", "at tick 12`, and is", "at tick 13`"]);
        differs(
            |new| new.cues[0].1 = HIT.replace("actor 2", "actor 3"),
            &["first at tick 12", "hits actor 2", "hits actor 3"],
        );
        differs(|new| new.cues[0].1 = HIT.replace("damage 12", "damage 13"), &["damage 12", "damage 13"]);
        differs(|new| new.cues[0].1 = HIT.replace("Flinched", "Defeated"), &["Flinched", "Defeated"]);
        differs(|new| new.cues.push((41, HIT.to_owned())), &["first at tick 41", "it was `nothing more`"]);
        differs(|new| new.cues.truncate(1), &["first at tick 30", "is `nothing more`"]);
        differs(|new| new.dropped = 2, &["0 cues had no room, and 2 have none"]);
    }

    #[test]
    fn somebody_elsewhere_or_worse_off_is_another_fight() {
        assert_eq!(difference(|new| new.stands[1].position[0] += 0.04), None);
        differs(
            |new| new.stands[1].position[0] += 0.06,
            &["first at tick 60", "actor 2 at (1.00, 0.00, 2.50) with 100", "(1.06, 0.00, 2.50)"],
        );
        differs(|new| new.stands[0].position[1] = f32::NAN, &["actor 1", "NaN"]);
        differs(|new| new.stands[0].health = 88, &["with 88 health"]);
        differs(|new| new.stands.truncate(1), &["is nobody"]);
        // Of the two, the earlier is said.
        differs(
            |new| {
                new.stands[0].health = 88;
                new.cues.push((90, HIT.to_owned()));
            },
            &["first at tick 60"],
        );
    }

    #[test]
    fn a_prop_elsewhere_is_another_fight() {
        assert_eq!(difference(|new| new.lays[1].position[2] -= 0.04), None);
        differs(
            |new| new.lays[1].position[2] -= 0.06,
            &[
                "first at tick 60",
                "it was prop 7 at (-3.00, 0.40, 6.00), and",
                "is prop 7 at (-3.00, 0.40, 5.94)",
            ],
        );
        differs(|new| new.lays[0].position[1] = f32::NAN, &["prop 0", "NaN"]);
        differs(|new| new.lays[0].prop = 3, &["was prop 0", "is prop 3"]);
        differs(|new| new.lays.truncate(1), &["was prop 7", "is no prop"]);
        // One that has only rolled a little is the same, whichever of its two signs the rotation has.
        assert_eq!(difference(|new| new.lays[1].rotation = about_y(-14.0)), None);
        assert_eq!(difference(|new| new.lays[1].rotation = about_y(374.0)), None);
        let on_the_spot =
            "it was prop 7 at (-3.00, 0.40, 6.00), and is prop 7 at (-3.00, 0.40, 6.00), turned by";
        differs(|new| new.lays[1].rotation = about_y(16.0), &[on_the_spot, "by 16 degrees"]);
        differs(|new| new.lays[1].rotation = about_y(300.0), &[on_the_spot, "by 60 degrees"]);
        differs(|new| new.lays[1].rotation[2] = f32::NAN, &[on_the_spot]);
        // At one tick, somebody elsewhere is said first.
        differs(
            |new| {
                new.lays[0].position[0] += 1.0;
                new.stands[1].position[0] += 1.0;
            },
            &["it was actor 2"],
        );
    }

    #[test]
    fn a_fight_is_kept_for_its_own_recording_alone() {
        let text = fight().to_text("of 1");
        assert_eq!(Fight::parse(&text, "of 1"), Some(fight()));
        assert_eq!(Fight::parse(&text, "of 2"), None);
        assert_eq!(Fight::parse(&text.replace("fight 3", "fight 2"), "of 1"), None);
        assert_eq!(Fight::parse(&text[..text.len() - 6], "of 1"), None, "cut short");
    }
}
