//! A character's frame, in order: the one module every character on the stage goes through, whoever poses it.
//!
//! What poses a character is one of four sources: a graph ([`crate::anim_graph`]), a clip
//! ([`crate::animate`]), a body the simulation solved
//! ([`FixedBodyRenderer`](crate::anim_graph::FixedBodyRenderer)) and a cut-in's stand (`ClipPlayer::pose_at`).
//! What follows a pose is the same for all of them, and is here once.
//!
//! # The order
//!
//! 1. **Pose.** The source moves the joints: it plays or samples, then solves IK over that, and a ragdoll that
//!    holds the character writes over both. IK comes first because a ragdoll starts from, and is driven toward,
//!    the pose that would have been drawn.
//! 2. **Finish** ([`finish()`]). The rig's constraints and the model pose, which turn helper joints after
//!    whatever moved the joints they follow. Then the [`Figure`](crate::scene::Figure) and the light rig's head,
//!    read off the body before anything hangs from it. Then the springs, which hang from the finished body and lie
//!    on the ground under its feet. The palette and the morphs come last, since springs move joints.
//!
//! A source never draws. It moves joints and fills a [`FinishInput`]: what [`finish()`] can't see for itself, as
//! plain values. So a finish can run in the job that posed the character, or later, once something else has moved
//! the pose again.
//!
//! What a source draws with, [`Drawn`], is touched only when something moved: extraction watches it, and a pose
//! marked changed is sent and skinned again.

mod finish;

pub use finish::Drawn;
pub(crate) use finish::{BodyParts, FinishInput, PoseChange, finish};
