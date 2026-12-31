//! From where a hand comes to its place: from in front of the skin, and not along it.
//!
//! The solver takes a hand the straight way, and stops it at whoever is in between. So while a hold comes in, its goal lies
//! out in front of the place, along the surface's normal. The more the hold weighs the nearer it comes, and at its full
//! weight it's there. A hand to somebody's back goes past their side that way, and an arm leaves it as it came.
//!
//! **How far out is settled once, as the ramp begins,** and hangs on the weight alone from then on. Taken from where the hand
//! is by now, each frame's answer would change the next one's goal, and 30 frames a second would come out otherwise than 144.

use sapphire_contact::{ContactKey, ContactSpec, Row};

/// How far out a hand comes from at most, in metres. About as deep as a trunk with an arm before it, which is what a hand has
/// to get round.
const MOST_OUT: f32 = 0.3;
/// How much of the hand's way that may be at most, so one that has 10 cm to go doesn't set out backwards.
const SHARE_OF_WAY: f32 = 0.5;

/// How far out a hand comes from that has so long a way to its place, in metres.
pub(crate) fn out_of(way: f32) -> f32 {
    MOST_OUT.min(way * SHARE_OF_WAY)
}

/// What was settled for one contact, for as long as it's listed.
#[derive(Clone, Copy, Debug)]
struct Approach {
    key: ContactKey,
    /// How far out it begins or ends, in metres.
    out: f32,
    /// Whether it has been at its full weight, and hasn't begun to let go since. What's asked of it may become more then,
    /// and the hand stays where it is.
    is_there: bool,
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
    pub(crate) fn step(&mut self, [before, rows]: [&[Row]; 2], out: impl Fn(&ContactSpec) -> f32) {
        self.0.retain(|approach| before.iter().any(|row| row.key() == approach.key));
        for row in rows {
            let former = before.iter().find(|former| is_former(former, row));
            let known = former.and_then(|former| self.0.iter_mut().find(|known| known.key == former.key()));
            let spec = row.contact().spec();
            let Some(approach) = known else {
                self.0.push(Approach { key: row.key(), out: out(spec), is_there: false });
                continue;
            };
            approach.key = row.key();
            if !row.is_leaving() {
                approach.is_there |= former.is_some_and(is_full);
            } else if std::mem::take(&mut approach.is_there) || former.is_some_and(is_full) {
                approach.out = out(spec);
            }
        }
    }

    /// How far out from its place a contact's goal is while it weighs `weight`, in metres.
    pub(crate) fn out(&self, row: &Row, weight: f32) -> f32 {
        let full = row.contact().spec().weight.share();
        let approach = self.0.iter().find(|approach| approach.key == row.key() && !approach.is_there);
        approach.map_or(0.0, |approach| {
            let there = if weight < full { weight / full } else { 1.0 };
            approach.out * (1.0 - there * there)
        })
    }
}

fn is_full(row: &Row) -> bool {
    !row.is_leaving() && row.weight() == row.contact().spec().weight
}

/// Whether `former` is what `row` was in the tick before, perhaps under another number.
pub(crate) fn is_former(former: &Row, row: &Row) -> bool {
    former.key() == row.key() || Some(former.key()) == row.took_over()
}
