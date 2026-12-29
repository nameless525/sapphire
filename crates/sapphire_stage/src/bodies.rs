//! A character's frame, in order: the one module every character on the stage goes through, whoever poses it.
//!
//! What poses a character is one of four sources: a graph ([`GraphDriver`]), a clip ([`ClipPlayer`]), a body the
//! simulation solved ([`FixedBodyRenderer`]) and a cut-in's stand (`ClipPlayer::pose_at`). What follows a pose is
//! the same for all of them, and is here once.
//!
//! # The order
//!
//! 1. **List** ([`List`]). Where each character stands, whether it's posed and in how much detail, whether its
//!    springs run, and the ragdolls asked for. The stage's own characters, the show's and the crowd each list, and
//!    only then does any of them pose, so no one's root, level or turn hangs on what was already posed this frame.
//!    The camera's place of the frame before is what levels see from, and the crowd steps aside from where the
//!    player was drawn then, since both are placed once everyone's posed.
//! 2. **Pose.** The source moves the joints: it plays or samples, then solves IK over that, and a ragdoll that
//!    holds the character writes over both. IK comes first because a ragdoll starts from, and is driven toward,
//!    the pose that would have been drawn.
//! 3. **Finish** ([`finish()`](finish::finish)). The rig's constraints and the model pose, which turn helper
//!    joints after whatever moved the joints they follow. Then the [`Figure`](crate::scene::Figure) and the light
//!    rig's head, read off the body before anything hangs from it. Then the springs, which hang from the finished
//!    body and lie on the ground under its feet. The palette and the morphs come last, since springs move joints.
//!
//! One character's pose, ragdoll and finish run in one job.
//!
//! A source never draws. It moves joints and fills a [`FinishInput`](finish::FinishInput): what
//! [`finish()`](finish::finish) can't see for itself, as plain values. So a finish can run in the job that posed
//! the character, or later, once something else has moved the pose again.
//!
//! What a source draws with, [`Drawn`], is touched only when something moved: extraction watches it, and a pose
//! marked changed is sent and skinned again.
//!
//! # Who may move a pose
//!
//! Only this module. What plays on a character is private to it, and so is the inside of a [`RenderPose`]: others
//! ask by a method that says what for ([`GraphDriver::set_hits`], [`GraphDriver::replace_graph`]).
//!
//! And within a frame only the [`List`] writes a listed character's
//! [`RenderTransform`](crate::extract::RenderTransform). The one place a pose moves a listed root is a clip whose
//! ragdoll was lost in the air, which is handed back within the frame to where its clip has got to.

mod clip;
mod drawn;
mod finish;
mod graph;
mod list;
mod pose;

pub use clip::ClipPlayer;
pub use drawn::{Drawn, RenderPose};
pub use graph::GraphDriver;
pub use list::{List, Listed, SpringTurn};
pub(crate) use pose::{ClipEvaluation, StandFrame};
pub use pose::{FixedBodyRenderer, GraphEvaluation};
