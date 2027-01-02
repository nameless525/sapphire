//! Where a group's contacts are drawn, for whoever looks at them: a view, a bench or a test. Nothing here is read by a solve.

use sapphire_body::{Body, Frame, SegmentId};
use sapphire_contact::{ContactKey, ContactLoad, MemberKey, Row};
use sapphire_math::Vec3;

use crate::goals::{self, Figure};
use crate::group::{Group, has_let_go};
use crate::judge::may_open;

/// How a contact stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchState {
    /// Not at its full weight yet, or it has never closed.
    Comes,
    /// At its full weight, and drawn no farther open than looks held.
    Met,
    /// It had closed, and is drawn farther open than that. If the answer has it so too for long enough, it's let go.
    Open,
    /// It's letting go.
    Goes,
}

/// A contact as it's drawn.
#[derive(Clone, Copy, Debug)]
pub struct Touch {
    pub contact: ContactKey,
    /// The places on the two bodies in the world, the one that comes first.
    pub ends: [Vec3; 2],
    /// How far the one that comes is from where it should be, in metres. For one that may slide over the other's skin it's how
    /// far past its room, and nothing says how far off the skin it is within that.
    pub gap: f32,
    pub state: TouchState,
}

impl TouchState {
    fn of(row: &Row, gap: f32, has_met: bool) -> Self {
        let is_open = gap > may_open(row.contact().spec().tolerance);
        if row.is_leaving() {
            Self::Goes
        } else if row.weight() < ContactLoad::FULL || is_open && !has_met {
            Self::Comes
        } else if is_open {
            Self::Open
        } else {
            Self::Met
        }
    }
}

impl Group {
    /// Gives `each` contact that's in force, as [`Self::drawn`] has its two ends: with what a push adds, and at rest too. One
    /// with an end on somebody who isn't drawn here, as who's just been torn out, isn't among them. Allocates nothing.
    pub fn touches(&self, each: impl FnMut(Touch)) {
        let origin = self.origin.unwrap_or_default();
        let mut segments = [[Frame::IDENTITY; SegmentId::COUNT]; MemberKey::SLOTS];
        for (member, _) in self.members() {
            if let (Some(seat), Some(drawn)) = (&self.seats[member.slot()], self.drawn(member)) {
                let (mut pose, root) = (*drawn, seat.given_clip.root);
                let root = Frame { translation: root.translation - origin, ..root };
                pose[0] = root.then(pose[0]);
                segments[member.slot()] = Body::in_model(&pose);
            }
        }
        let figures = std::array::from_fn(|slot| {
            let seat = self.seats[slot].as_ref()?;
            self.drawn(seat.key)?;
            Some(Figure {
                key: seat.key,
                body: &seat.body,
                segments: &segments[slot],
                stands: [0.0; 4],
                lane: 0,
            })
        });
        let touch = |row: &Row| {
            let (ends, gap) = goals::gap(row.contact().spec(), &figures)?;
            let state = TouchState::of(row, gap, self.notes.is_met(row.key()));
            Some(Touch { contact: row.key(), ends: ends.map(|end| origin + end), gap, state })
        };
        self.contacts.rows().iter().filter(|row| !has_let_go(row)).filter_map(touch).for_each(each);
    }
}
