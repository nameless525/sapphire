//! Characters who take hold of each other. **One call begins a hold and another ends it** ([`Groups::hold`],
//! [`Groups::let_go`]), and [`HoldEvent`]s say what becomes of it. Whoever is in one is posed with the others in a group:
//! that asks `sapphire_contact` which contacts are in force and `sapphire_contact_solver` for the poses, and judges the
//! answer.
//!
//! # Owns
//!
//! - **A hold's life** ([`Hold`], [`HoldKey`]): when it's asked for, which goes before which, when it's tried again and
//!   what its asker is told. Its rules are a table on the page of `holds`.
//! - **Who is in which group** ([`Groups`], [`Who`]). Nobody asks for a group: whoever is in a hold is in one, and nobody is
//!   in two.
//! - **A group's time.** It moves as far as the longest that a member's own clock did, in whole ticks of
//!   [`GroupClock`](sapphire_contact::GroupClock).
//! - **How long a hand takes** to its place and back, and from where it comes.
//! - **What an answer means:** who waits, what's let go, what's met, and who's torn out. Its rules are a table on the page
//!   of `judge`.
//! - **What's drawn** of each member ([`Group::drawn`]), how fast that may change, and what somebody who leaves takes along
//!   ([`Kept`]).
//! - **What a frame did,** in numbers ([`GroupCounts`]), and where its contacts are drawn ([`Group::touches`]). It logs and
//!   draws none of it.
//!
//! # Does not own
//!
//! - **Which contacts are in force and how firm.** The group's `ContactSet` alone says. The group keeps the rows of one
//!   tick more, to blend their weights, and a few notes a contact: since when it's open, why it was let go, and from how far
//!   out it came.
//! - **Poses from clips, roots, joints and the ground:** the stage's. It gives each member's segments
//!   ([`Group::pose`]) and writes what's drawn back to the joints.
//! - **Which walls and things are in the way:** the stage's too. It looks for them where everybody is ([`Group::whereabouts`])
//!   and tells the group ([`Group::stand_among`]), which keeps everybody out of them.
//! - **Why people hold each other,** and which holds there are by name. The game and scenes ask for them.
//! - **What a hit is worth as a blow:** the game's. How somebody gives way to one: `sapphire_response`'s ([`Groups::strike`]).
//!
//! # A frame
//!
//! ```text
//!  the game and scenes   Groups::hold, let_go, tear, strike
//!  the stage   settle    who has left is drawn on from where they were (Kept)
//!              pose      each member's clip, then Group::pose
//!              look      what's in the way, if that's new: Group::stand_among
//!              solve     Group::solve, in jobs or one after the other:
//!                          1 place   everybody in the group's own frame
//!                          2 run     the ticks owed: what the holds ask for, which contacts hold, and how firm
//!                          3 pose    one solve, for the moment drawn, that goes on from the last
//!                          4 judge   who's in, what's met, what's let go from the next tick on
//!                          5 show    each member's pose against their own root
//!                          6 respond what blows add to that, for whoever isn't home from one
//!              finish    Group::drawn to the joints
//!              count     Groups::take_counts, if anybody reads them
//!              close     who has let go leaves; events
//! ```
//!
//! **Contacts tick, and the pose is solved once a frame.** So a group's contacts are the same at any frame rate until
//! something hangs on the pose: a hold that stays open, a bad solve, somebody who waits to come in. Those are judged once a
//! frame and counted in ticks. The simulation reads none of it ([`HoldEvent`] says what that means for a writer).
//!
//! **If nobody has a new pose, moves or has time go by, nothing runs:** a paused game's group stays as it is, to the bit.
//! If only time goes by, there's no solve either once every weight is where it's going and nobody waits. What comes to stand
//! in somebody's way has everybody posed again.
//! Every member says each frame where it stands. One whose clip has nothing new goes on with its last pose there: what holds
//! them still moves their arms, so they're to be drawn as well.
//!
//! **A solve goes on from the last answer,** which is kept a member, against their clip. It begins at the clip for whoever
//! has just come in. If a limb went through somebody in it, whose limb it was goes on from before that. **Whoever's
//! clip is cut to another place is to be [torn out](Groups::tear):** nothing in the poses tells a cut from a fast move, and
//! what the last answer added to the old clip would be laid on the new one.
//!
//! **What's drawn is the answer, and nobody jumps,** since a solve takes nobody farther than 50 mm a tick beyond what their
//! clip does ([`Offset::MOST_WAY`](sapphire_body::Offset::MOST_WAY)). That's a way that a body can go, past whoever is in
//! between, and it's by time: a hold closes in as many ticks at 30 frames a second as at 144. Only what no solve did fades
//! like a [`Kept`]: a try moves somebody new as far as it takes, and those within a metre of them, who make room; and
//! a hold's next try may begin at the clips again.
//!
//! **A hand comes to its place from in front of the skin** and leaves it that way, so it gets round somebody
//! (`approach`). Bodies keep out of each other all the while, but for a ghost, of whom nobody does.
//!
//! **A blow is laid on the answer and never in it** (`push`): what's solved, judged and gone on from is how everybody would
//! stand if nobody had been hit. So contacts are the same with blows as without, and once a blow is over what's drawn is the
//! answer again, to the bit. Meanwhile a contact between two members holds their bodies together too, and what's left open is
//! closed by a solve of its own (`repair`).
//!
//! # Coming and going
//!
//! - **Whoever a hold names** joins the group that the others are in, or a new one. They're drawn as their clip has them
//!   until a solve with them is good. They're tried on five ticks in a row, each time from where the last try stopped. Then
//!   they wait and are tried again, and the others go on without them: in the frame of a bad try there's a second solve, so
//!   nobody sees it.
//! - **Whoever no hold names any more** is out once the last hand on them has let go, at its own pace. Until then a new hold
//!   finds them there, and the hands turn round.
//! - **[`Groups::tear`]** takes them out at once, and ends their holds. What held them sees a *ghost* with their last pose
//!   while it lets go, for as long as its hands need, 18 ticks at most.
//! - **A group ends** with its last member. Whoever can't be read for a quarter of a second, or is over 256 m from most
//!   others for as long, is torn out of it, and the others stay.
//!
//! # Use
//!
//! ```
//! use std::sync::Arc;
//!
//! use sapphire_body::{AnchorId, Body, Frame};
//! use sapphire_contact::{ContactKind, Source};
//! use sapphire_interaction::{Groups, Hold, HoldContact, HoldKey, NoHold, Who, Work};
//!
//! /// Has two people shake hands, until somebody lets go of it. Each is there with their mesh's own [`Body`].
//! fn shake_hands(groups: &mut Groups, two: [(Who, &Arc<Body>); 2]) -> Result<HoldKey, NoHold> {
//!     let palm = AnchorId::named("palm_r").expect("everybody has one");
//!     let hands = HoldContact {
//!         from: (0, palm),
//!         to: (1, palm),
//!         kind: ContactKind::Grip,
//!         facing: true,
//!         slide: 0.0,
//!         comes: 18,
//!         goes: 18,
//!         required: true,
//!     };
//!     let handshake = Hold::new(2, vec![hands]).expect("it's a hold");
//!     groups.hold(&handshake, &two, Source::Authored)
//! }
//!
//! /// One frame of the stage. `clip` gives a member's place and segments, and `draw` takes them.
//! fn frame(
//!     groups: &mut Groups,
//!     work: &mut Work,
//!     clip: impl Fn(u64) -> (Frame, [Frame; 19]),
//!     mut draw: impl FnMut(u64, &[Frame; 19]),
//! ) {
//!     groups.settle(16_384_000, |_who, _kept| { /* lay it on their next poses */ });
//!     for group in groups.groups() {
//!         let members: Vec<_> = group.members().collect();
//!         for &(member, who) in &members {
//!             let (root, segments) = clip(who.number);
//!             // They stand on both feet, and a tick has gone by.
//!             group.pose(member, root, Some((&segments, [1.0; 4])), 16_384_000);
//!         }
//!         group.solve(work);
//!         // A group at rest is drawn as it was.
//!         if group.is_drawn_anew() {
//!             for (member, who) in members {
//!                 // Whoever was lost in this very solve has nothing to be drawn.
//!                 if let Some(segments) = group.drawn(member) {
//!                     draw(who.number, segments);
//!                 }
//!             }
//!         }
//!     }
//!     groups.close();
//!     for event in groups.hold_events() {
//!         let _ = (event.hold, event.what);
//!     }
//! }
//! ```
//!
//! [`Work`] is made once a job, for the same [`GroupSize`] as the groups. After that a frame allocates nothing, and
//! [`Groups::hold`] does.
//!
//! # Not built yet
//!
//! No grip breaks from a pull, and nobody goes limp.

#![forbid(unsafe_code)]

mod approach;
mod counts;
mod event;
mod goals;
mod group;
mod groups;
mod hold;
mod holds;
mod judge;
mod leave;
mod push;
mod repair;
mod touch;
mod walk;

#[cfg(test)]
mod tests;

pub use counts::{GroupCounts, SolveCounts, SolveFor};
pub use event::{Ending, GroupEvent, HoldEvent, HoldNews, NoHold, What, Who, Why};
pub use group::{Group, Whereabouts, Work};
pub use groups::{Caps, GroupSize, Groups};
pub use hold::{Hold, HoldContact, HoldFault, HoldKey};
pub use leave::{Kept, Torn};
pub use sapphire_contact_solver::{Obstacle, Solid};
pub use touch::{Touch, TouchState};
