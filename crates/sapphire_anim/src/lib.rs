//! Character animation for presentation.
//!
//! Re-exports the shared CPU pose evaluator and owns the jobs and secondary motion that surround it, and
//! the ragdolls a character falls as ([`ragdoll`], M6 A10) or reels on from a heavy blow (M6 A12).

mod character;
pub mod face;
mod motion;
pub mod ragdoll;
mod springs;

pub use character::{AnimStats, evaluate_all, reuse_list};
pub use face::{FaceClipError, FaceLayer, FaceOrder, Mouth};
pub use motion::{CharacterMotion, CharacterMotionError};
pub use ragdoll::{
    DeathFall, Ragdoll, RagdollError, RagdollGround, RagdollProfile, RagdollQuality, RagdollReactions,
    RagdollShape, RagdollThrow, RagdollWork,
};
pub use sapphire_body_pose::graph::{FixedGraphHistory, GraphStepStamp};
pub use sapphire_body_pose::{
    AimGoal, AnimGraph, ArchivedClip, ArchivedGraphProgram, ArchivedJointTransform, ArchivedRootMotion,
    ArchivedRotationTrack, ArchivedSkeleton, ArchivedVectorRange, ArchivedVectorTrack, ArchivedWeightRange,
    ArchivedWeightTrack, ArmBones, AuthoredFootMotion, Bind, BlendPoint, CLIP_EXTENSION, CharacterIk,
    CharacterPose, Clip, ClipError, ClipSource, CombatInput, CompileError, ConstraintCycle, Constraints,
    DEFAULT_RATE, EyeDrive, EyeRig, FeetInput, FiredEvent, FiredFoot, FootContact, FootGround, FootPlacement,
    FootProbe, FootSettings, GRAPH_EXTENSION, GraphBindError, GraphBinding, GraphError, GraphInput,
    GraphIssue, GraphPlayer, GraphProgram, GraphStats, Grip, GroundHit, Hand, HeldFace, HeldWeapon, HitTaken,
    IkInput, IkRig, Joint, JointMask, JointTransform, KeySpan, LegBones, LimbProbe, LocomotionInput, LookAt,
    LookBones, LookInput, LookSettings, MAX_FIRED_EVENTS, MAX_HITS, MAX_JOINTS, MAX_RATE, MAX_TICKS,
    NO_PARENT, PackedRotation, PackedVector, RangeMap, ReactionInput, RootMotion, RotationTrack,
    SKELETON_EXTENSION, Skeleton, SkeletonError, SolvePose, Target, Transform, TwoBone, TwoBoneGoal,
    VectorRange, VectorTrack, WeaponPlace, WeightRange, WeightTrack, add, aim, blend, blend_weights, graph,
    inertia, key_span, lerp3, local_to_model, make_delta, nlerp, overlay, overlay_weights, palette,
    rest_pose, root_motion, sample, sole_stands, two_bone,
};
pub use sapphire_body_pose::{AuthoredHeadLook, GroundTurn, SolvedBody, graph_foot_contact};
pub use sapphire_body_pose::{BodyRoot, BodySample, BodyStep, BodyStepError, FixedBody, FixedBodyPolicy};
pub use sapphire_body_pose::{BodyTuning, BodyTuningError};
pub use sapphire_body_pose::{GraphSnapshot, LayerTrace, OverrideError, ParameterTrace};
pub use springs::{
    CLOTH_EASE_SECONDS, ClearanceMeasures, ClearanceProfile, ClearanceQuality, ClearanceSchedule,
    ClearanceSearch, ClothError, ClothQuality, ClothSheet, HeroineClearance, LONGEST_STRIDE,
    MAX_CLOTH_ITERATIONS, MAX_WIND_RESPONSE, SPRING_TICK_HZ, SpringBones, SpringCollider, SpringEntry,
    SpringFloor, SpringFrame, SpringPace, SpringQuality, SpringTail, SpringTuning, SpringWork,
    StaggerQuality, Substeps, WindError, WindResponse,
};
