//! How long a hand takes to its place, and from where it comes: from in front of the skin, and not along it.
//!
//! The solver takes a hand the straight way, and stops it at whoever is in between. So while a hold comes in, its goal lies
//! out in front of the place, along the surface's normal. The more the hold weighs the nearer it comes, and at its full
//! weight it's there. A hand to somebody's back goes past their side that way, and an arm leaves it as it came.
//!
//! **How far out is settled once, as the ramp begins,** and hangs on the weight alone from then on. Taken from where the hand
//! is by now, each frame's answer would change the next one's goal, and 30 frames a second would come out otherwise than 144.

use sapphire_contact::{ContactKey, ContactSet, ContactSpec, DEFAULT_RAMP_TICKS, Row};

/// How far out a hand comes from at most, in metres. About as deep as a trunk with an arm before it, which is what a hand has
/// to get round.
const MOST_OUT: f32 = 0.3;
/// How much of the hand's way that may be at most, so one that has 10 cm to go doesn't set out backwards.
const SHARE_OF_WAY: f32 = 0.5;

/// A hand is meant to move 25 mm a tick at most, 1.5 m a second. At the middle of its ramp it's faster than on average, by
/// the factor. Where it goes a long way or round a curve that's too little: one that comes from the hip was seen at 34 mm.
const PACE: f32 = 0.025;
const PEAK: f32 = 1.4;
/// The farthest a hand goes, in metres: an arm and a lean. What's farther away stays out of reach, and doesn't make the
/// ramp longer.
pub(crate) const REACH: f32 = 2.0;

/// How much farther away the place may get while a hand lets go of it, in metres. More than anybody sways or steps.
const OFF: f32 = 0.25;

/// How many ticks a contact takes to come in or to let go, whose ends are `way` metres apart in the clips.
pub(crate) fn ramp_ticks(asked: u16, way: f32) -> u16 {
    let ticks = (PEAK * way.min(REACH) / PACE).ceil() as u16;
    ticks.max(asked).max(DEFAULT_RAMP_TICKS)
}

/// How far out a hand comes from that has so long a way to its place, in metres.
pub(crate) fn out_of(way: f32) -> f32 {
    MOST_OUT.min(way * SHARE_OF_WAY)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// It's on its way in.
    Comes,
    /// It has been at its full weight. What's asked of it may become more now, and the hand stays where it is.
    There,
    /// It lets go. Its ends were so far apart in the clips as that began, in millimetres.
    Goes { from: u16 },
}

/// What was settled for one contact, for as long as it's listed.
#[derive(Clone, Copy, Debug)]
struct Approach {
    key: ContactKey,
    /// How far out it begins or ends, in metres.
    out: f32,
    phase: Phase,
}

/// How each of a group's contacts comes and goes.
#[derive(Debug)]
pub(crate) struct Approaches(Vec<Approach>);

impl Approaches {
    pub(crate) fn with_room(contacts: usize) -> Self {
        Self(Vec::with_capacity(contacts))
    }

    /// After a tick that changed what's in force from `before` to `rows`: settles from how far `out` each comes that begins,
    /// and goes that begins to let go. One that goes on under another number goes on here too.
    ///
    /// Gives those that let go of somebody who goes away. They're to be gone at once: the weight that's left takes a share of
    /// the way to the place, and where that grows faster than the weight fades the hand goes after them, farther and farther
    /// out.
    pub(crate) fn step(
        &mut self,
        [before, rows]: [&[Row]; 2],
        far: impl Fn(&ContactSpec) -> f32,
        out: impl Fn(&ContactSpec) -> f32,
    ) -> [Option<ContactKey>; ContactSet::MAX_ROWS] {
        let mut run_off = [None; ContactSet::MAX_ROWS];
        self.0.retain(|approach| before.iter().any(|row| row.key() == approach.key));
        for (row, run_off) in rows.iter().zip(&mut run_off) {
            let former = before.iter().find(|former| row.goes_on_from(former));
            let known = former.and_then(|former| self.0.iter_mut().find(|known| known.key == former.key()));
            let spec = row.contact().spec();
            let Some(approach) = known else {
                self.0.push(Approach { key: row.key(), out: out(spec), phase: Phase::Comes });
                continue;
            };
            approach.key = row.key();
            let was_full = approach.phase == Phase::There || former.is_some_and(is_full);
            if !row.is_leaving() {
                approach.phase = if was_full { Phase::There } else { Phase::Comes };
                continue;
            }
            if was_full {
                approach.out = out(spec);
            }
            let far = far(spec);
            if let Phase::Goes { from } = approach.phase {
                *run_off = (far > f32::from(from) / 1000.0 + OFF).then_some(row.key());
            } else {
                approach.phase = Phase::Goes { from: (far * 1000.0) as u16 };
            }
        }
        run_off
    }

    /// How far out from its place a contact's goal is while it weighs `weight`, in metres.
    pub(crate) fn out(&self, row: &Row, weight: f32) -> f32 {
        let full = row.contact().spec().weight.share();
        let approach =
            self.0.iter().find(|approach| approach.key == row.key() && approach.phase != Phase::There);
        approach.map_or(0.0, |approach| {
            let there = if weight < full { weight / full } else { 1.0 };
            approach.out * (1.0 - there * there)
        })
    }
}

fn is_full(row: &Row) -> bool {
    !row.is_leaving() && row.weight() == row.contact().spec().weight
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ramp_is_never_under_nine_ticks_nor_under_what_is_asked_and_no_longer_than_an_arms_reach() {
        // 0.15 m take 8.4 ticks, and 0.17 m 9.52.
        for (asked, way, ticks) in
            [(0, 0.0, 9), (0, 0.15, 9), (0, 0.17, 10), (30, 0.17, 30), (0, 2.0, 112), (0, 50.0, 112)]
        {
            assert_eq!(ramp_ticks(asked, way), ticks, "{asked} asked for {way} m");
        }
    }
}
