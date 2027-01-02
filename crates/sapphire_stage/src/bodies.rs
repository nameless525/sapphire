//! A character's frame, in order: the one module every character on the stage goes through, whoever poses it.
//!
//! What poses a character is one of four sources: a graph ([`GraphDriver`]), a clip ([`ClipPlayer`]), a body the
//! simulation solved ([`FixedBodyRenderer`]) and a cut-in's stand (`ClipPlayer::pose_at`). What follows a pose is
//! the same for all of them, and is here once.
//!
//! # The order
//!
//! 1. **List** ([`List`]). Where each character stands, whether it's posed and in how much detail, and the
//!    ragdolls asked for. The stage's own characters, the show's and the crowd each list, and only then does any of
//!    them pose, so no one's root or level hangs on what was already posed this frame. The camera's place of the
//!    frame before is what levels see from, and the crowd steps aside from where the player was drawn then, since
//!    both are placed once everyone's posed.
//! 2. **Pose.** Whoever poses a character first asks whether its springs run ([`SpringTurn`]), since that hangs on
//!    where and how it's listed in the end. Then the source moves the joints: it plays or samples, then solves IK
//!    over that, and a ragdoll that holds the character writes over both. IK comes first because a ragdoll starts
//!    from, and is driven toward, the pose that would have been drawn.
//! 3. **Finish** ([`finish()`](finish::finish)). The rig's constraints and the model pose, which turn helper
//!    joints after whatever moved the joints they follow. Then the [`Figure`](crate::scene::Figure) and the light
//!    rig's head, read off the body before anything hangs from it. Then the springs, which hang from the finished
//!    body and lie on the ground under its feet. The palette and the morphs come last, since springs move joints.
//! 4. **Read** ([`Finished`]). Footsteps, a blade in a hand, the frame's counts.
//!
//! One character's pose, ragdoll and finish run in one job, but for whoever is joined with others. The types hold the
//! rest of the order: the list is a [`List`] while passes list, a [`Posing`] while they pose, a [`Posed`] once every
//! pass has, and finishing that gives the [`Finished`], which what reads a drawn pose asks for.
//!
//! A source never draws. It moves joints and fills a [`FinishInput`](finish::FinishInput): what
//! [`finish()`](finish::finish) can't see for itself, as plain values. So a finish can run in the job that posed
//! the character, or later, once something else has moved the pose again.
//!
//! What a source leaves out of it is its choice. A clip's hair and a stand's aren't kept off the torso as the head
//! comes down to the ground, as a graph's and a solved body's are: they show what was authored, or a close-up.
//!
//! What a source draws with, [`Drawn`], is touched only when something moved: extraction watches it, and a pose
//! marked changed is sent and skinned again.
//!
//! # Characters joined together
//!
//! They come in at two places, both in [`Scene::pose_frame`](crate::scene::Scene::pose_frame), and `joined` is
//! the one module that knows of them:
//!
//! - **Settle**, between the last list and the first pose: who joins and who leaves. Everyone's place and pace is
//!   on the list by then and nobody has moved, so a group is paced as one.
//! - **Solve**, between the last pose and the read, in [`Posed::finish`]: a group moves its members' poses together.
//!
//! So a member's job poses it and stops there, leaving its [`FinishInput`](finish::FinishInput) with the character.
//! After that a group is solved, every member's joints are put where they're drawn, and
//! [`finish()`](finish::finish) runs on each. A job does so for one group after the other, and whoever is in none is
//! finished in their own job as ever.
//!
//! A pose that its group alone moved is [`PoseChange::Carried`](finish::PoseChange): all follows it as it does any
//! other, but its springs still have their own last result in the joints, and don't take that for the clip's.
//!
//! # Who may move a pose
//!
//! Only this module. What plays on a character is private to it, and so is the inside of a [`RenderPose`]: others
//! ask by a method that says what for ([`GraphDriver::set_hits`], [`GraphDriver::replace_graph`]). A group says how its
//! members are posed, and `joined` puts it into their joints: a group is asked for a pose nowhere else.
//!
//! And a listed character's [`RenderTransform`](crate::extract::RenderTransform) is written off its line. The one
//! place a pose moves a listed root is a clip whose ragdoll was lost in the air, which is handed back within the
//! frame to where its clip has got to.
//!
//! The types don't stop everything. Both are components, so whoever has the [`World`](sapphire_ecs::prelude::World)
//! can put a whole [`RenderPose`] or another transform in their place, as what spawns a character does, and
//! whoever has a [`GraphDriver`] can run a second [`GraphEvaluation`] on it. Neither is for a listed character: the
//! first is drawn over by its next pose, or draws it away from its feet, and the second plays its time twice.

mod clip;
mod drawn;
mod finish;
mod graph;
mod joined;
mod list;
mod midway;
mod pose;
mod read;

pub use clip::ClipPlayer;
pub use drawn::{Drawn, RenderPose};
pub use graph::GraphDriver;
#[cfg(all(test, feature = "dev"))]
pub(crate) use joined::tests::two_hold_hands;
pub use joined::{HoldError, Never, NotNow};
pub(crate) use joined::{Joins, MOST_PEOPLE};
pub use list::{List, Listed, Posing, SpringTurn};
pub(crate) use midway::{Midway, assert_settled};
pub(crate) use pose::{ClipEvaluation, Posed, StandFrame};
pub use pose::{FixedBodyRenderer, GraphEvaluation};
pub use read::{Finished, Outcome};

#[cfg(test)]
mod tests;
