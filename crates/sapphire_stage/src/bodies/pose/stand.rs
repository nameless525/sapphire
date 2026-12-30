//! The pose of a cut-in's stand (M5 L10): a clip at a place in it that the cut-in says, on a clock of its own.
//! Its springs run every call, at settings of its own, since its camera is close and no view shares them out.

use sapphire_anim::{ArchivedClip, ClearanceSchedule, ClearanceSearch, SpringEntry, SpringQuality, Substeps};
use sapphire_ground::Ground;
use sapphire_math::{Mat4, Vec3};

use crate::bodies::clip::ClipPlayer;
use crate::bodies::drawn::Drawn;
use crate::bodies::finish::{FinishInput, PoseChange, finish};

/// Where a stand playing on a clock of its own stands this frame, for [`ClipPlayer::pose_at`] (M5 L10).
#[derive(Clone, Copy, Debug)]
pub(crate) struct StandFrame {
    /// Its clock, in ticks.
    pub(crate) ticks: f64,
    pub(crate) world_from_model: Mat4,
    /// Its springs' sub-steps, and how often their clearance solves (`SpringBones::set_clearance_interval`)
    /// and spreads and searches a solve (`SpringBones::set_clearance_schedule`, M6 J1b;
    /// `SpringBones::set_clearance_search`, M6 J1d).
    pub(crate) substeps: Substeps,
    pub(crate) clearance: Option<u32>,
    pub(crate) schedule: ClearanceSchedule,
    pub(crate) search: ClearanceSearch,
    /// How its springs enter (`SpringBones::set_entry`, M6 J1).
    pub(crate) entry: SpringEntry,
    /// The air it stands in (M6 Y3, [`SpringFrame::wind`](sapphire_anim::SpringFrame::wind)).
    pub(crate) wind: Vec3,
}

impl StandFrame {
    /// A stand at `ticks` of its clock, placed by `world_from_model`, as `quality` runs springs with its
    /// camera `reach` off: the tier's sub-steps and its clearance as close as the camera stands. It enters
    /// settled by solving whatever the tier: its first frame is a close-up of the one character, where a
    /// seeded entry's strands would lie through the shirt until their ticks (M6 J1).
    pub(crate) fn new(ticks: f64, world_from_model: Mat4, quality: &SpringQuality, reach: f32) -> Self {
        Self {
            ticks,
            world_from_model,
            substeps: quality.substeps,
            clearance: quality.clearance.interval_at(reach),
            schedule: quality.clearance.schedule,
            search: quality.clearance.search,
            entry: SpringEntry::Settle,
            wind: Vec3::ZERO,
        }
    }

    /// The same stand in air `wind`.
    pub(crate) fn in_air(self, wind: Vec3) -> Self {
        Self { wind, ..self }
    }
}

impl ClipPlayer {
    /// Poses it at `position` of `clip`, in the clip's own ticks, as `stand` says, into `drawn`: for
    /// a stand that plays apart from any entity's clock, as a cut-in's does (M5 L10). Its springs run each call.
    /// Nothing happens unless it [`Self::fits`]. Allocates nothing.
    pub(crate) fn pose_at(
        &mut self,
        clip: &ArchivedClip,
        position: f32,
        stand: StandFrame,
        drawn: &mut Drawn<'_>,
    ) {
        let StandFrame { ticks, world_from_model, substeps, clearance, schedule, search, entry, wind } =
            stand;
        if !self.fits(clip, &drawn.render) {
            return;
        }
        self.pose.sample(clip, position);
        if let Some(springs) = &mut self.springs {
            springs.set_substeps(substeps);
            springs.set_clearance_interval(clearance);
            springs.set_clearance_schedule(schedule);
            springs.set_clearance_search(search);
            springs.set_entry(entry);
        }
        let input = FinishInput {
            pose: PoseChange::Joints,
            travel: Vec3::ZERO,
            springs_ticks: ticks,
            springs_run: true,
            wind,
            on_ground: false,
            torso_contact: false,
        };
        // Its springs lie on no floor, so it needs no ground.
        finish(self.body(), drawn, &world_from_model, &input, &Ground::default());
    }
}

#[cfg(test)]
mod tests {
    use sapphire_render::quality::TierId;

    use super::*;
    use crate::animate::spring_quality;

    /// A cut-in's stand enters settled on every tier, whatever the fight's entry, and solves its clearance
    /// as close as its camera stands (M6 J1).
    #[test]
    fn a_stand_enters_settled_on_every_tier() {
        for tier in [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh, TierId::MobileLow] {
            let mut quality = spring_quality(tier);
            for entry in [SpringEntry::Seed, SpringEntry::Chain, SpringEntry::Settle] {
                quality.entry = entry;
                let stand = StandFrame::new(3.0, Mat4::IDENTITY, &quality, 2.5);
                assert_eq!(stand.entry, SpringEntry::Settle, "{tier:?} {entry:?}");
                assert_eq!(stand.clearance, quality.clearance.interval_at(2.5));
                assert_eq!(stand.substeps, quality.substeps);
            }
        }
    }
}
