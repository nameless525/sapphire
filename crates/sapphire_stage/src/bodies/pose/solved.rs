//! The pose of a body the simulation solved: it presents the simulation's constrained body and layers cosmetic
//! springs over it. No graph, IK or ragdoll moves it, and what the simulation reads its hits from may not be
//! moved here either, which [`FixedBodyRenderer::publish`] asserts.

use sapphire_anim::graph::BodyReadSpan;
use sapphire_anim::{BodySample, ClipSource, FaceLayer};
use sapphire_gameplay::{ActorId, Simulation};
use sapphire_math::{Affine3A, Mat4};
use sapphire_time::SUBTICKS_PER_TICK;

use crate::anim_graph::ClipTable;
use crate::animate::{SpringKey, SpringView};
use crate::bodies::drawn::Drawn;
use crate::bodies::finish::{FinishInput, PoseChange, finish};
use crate::bodies::graph::GraphDriver;
use crate::bodies::read::Outcome;

/// A render consumer of an authoritative simulation body.
pub struct FixedBodyRenderer {
    sample: BodySample,
    staged: Option<Mat4>,
    source_revision: u64,
    character_versions: Option<(u32, u32, u32)>,
    ready: bool,
    last_pose: Option<((u64, u64, f32), f32)>,
    /// What the eyes showed over the last published pose (`GraphPlayer::published_eyes`).
    last_eyes: Option<[u32; 3]>,
    impact_release: Option<(f32, f64)>,
    last_generation: Option<u32>,
    reset_springs: bool,
    cosmetic_morph: Option<usize>,
}

impl FixedBodyRenderer {
    /// Duration of the impact release on each actor's own clock.
    pub const IMPACT_RELEASE_TICKS: u64 = 2;

    pub(in crate::bodies) fn bind_simulation(
        driver: &mut GraphDriver,
        clips: &ClipTable<'_>,
        versions: Option<(u32, u32, u32)>,
        sample: BodySample,
    ) -> Result<Self, String> {
        let cosmetic_morph = Self::check_cosmetics(driver, &sample, clips)?;
        if !sample.bind_presentation(driver.player.pose_mut()) {
            return Err("the simulation body's cooked layout or rest morphs differ from Stage".to_owned());
        }
        Ok(Self::new(sample, clips.version(), versions, cosmetic_morph))
    }

    fn check_cosmetics(
        driver: &GraphDriver,
        sample: &BodySample,
        clips: &impl ClipSource,
    ) -> Result<Option<usize>, String> {
        if let Some((writer, joint)) =
            driver.springs.as_ref().and_then(|springs| springs.protected_write(sample.protected_joints()))
        {
            let name = sample.joint_names().get(joint).map_or("out of range", String::as_str);
            return Err(format!("fixed body {writer} would change protected joint {name} ({joint})"));
        }
        let Some((name, slot)) = driver.springs.as_ref().and_then(sapphire_anim::SpringBones::underarm_morph)
        else {
            return Ok(None);
        };
        let (names, _) = sample.morphs();
        if names.and_then(|names| names.get(slot)).map(String::as_str) != Some(name)
            || driver.player.pose().rest_weights().get(slot).map(|value| value.to_bits()) != Some(0)
        {
            return Err(format!("the underarm clearance morph {name} ({slot}) is not a matching zero slot"));
        }
        for id in driver.player.clips_in_use() {
            let clip =
                clips.clip(id).ok_or_else(|| format!("missing clip {id} while binding underarm morph"))?;
            if clip.weights.iter().any(|track| track.target.to_native() as usize == slot) {
                return Err(format!("clip {id} authors the cosmetic underarm morph {name} ({slot})"));
            }
        }
        Ok(Some(slot))
    }

    fn new(
        sample: BodySample,
        source_revision: u64,
        character_versions: Option<(u32, u32, u32)>,
        cosmetic_morph: Option<usize>,
    ) -> Self {
        Self {
            sample,
            staged: None,
            source_revision,
            character_versions,
            ready: false,
            last_pose: None,
            last_eyes: None,
            impact_release: None,
            last_generation: None,
            reset_springs: false,
            cosmetic_morph,
        }
    }

    pub fn read_simulation(&mut self, simulation: &Simulation, actor: ActorId, alpha: f32) -> bool {
        self.impact_release = None;
        self.ready = simulation.read_body(actor, alpha, &mut self.sample);
        self.ready
    }

    /// Publishes the exact resolved contact sample through the existing presentation path.
    pub fn read_impact(&mut self, sample: &BodySample) -> bool {
        self.impact_release = None;
        self.ready = self.sample.copy_from_sample(sample);
        self.ready
    }

    /// Applies the bounded two-owner-tick release on the live presentation sample.
    pub fn release_impact(&mut self, held: &BodySample, origin: &BodySample) {
        let (Some(live), Some(hold), Some(base)) = (self.sample.span(), held.span(), origin.span()) else {
            return;
        };
        let live_ticks = body_ticks(live);
        let start = base.before.owner_now.as_subticks() as f64 / f64::from(SUBTICKS_PER_TICK);
        let elapsed = ((live_ticks - start) / Self::IMPACT_RELEASE_TICKS as f64).clamp(0.0, 1.0);
        let retained = 1.0 - elapsed * elapsed * (3.0 - 2.0 * elapsed);
        if retained > 0.0 && self.sample.apply_impact_residual(held, origin, retained as f32) {
            let spring_ticks = live_ticks - retained * (start - body_ticks(hold));
            self.impact_release = Some((retained as f32, spring_ticks));
        }
    }

    pub fn discontinuity(&mut self) {
        self.ready = false;
        self.impact_release = None;
        self.last_pose = None;
        self.last_eyes = None;
        self.last_generation = None;
        self.reset_springs = true;
    }

    /// Set or release the timeline's world-space presentation root, leaving the sampled body unchanged.
    pub fn stage_at(&mut self, root: Option<Mat4>) {
        self.staged = root;
    }

    pub fn root(&self) -> Option<Mat4> {
        self.ready.then(|| self.staged.unwrap_or_else(|| Mat4::from(self.sample.root().affine())))
    }

    pub fn check_source(&self, clips: &ClipTable<'_>, versions: Option<(u32, u32, u32)>) {
        assert_eq!(clips.version(), self.source_revision, "fixed body clip binding changed");
        assert_eq!(versions, self.character_versions, "fixed body rig binding changed");
    }

    /// Shows the body read for this frame, standing at `root`, with its springs over it.
    pub fn publish(
        &mut self,
        driver: &mut GraphDriver,
        drawn: &mut Drawn<'_>,
        root: Mat4,
        view: &SpringView,
        key: SpringKey,
    ) -> Outcome {
        assert!(self.ready, "presenting requires a body read");
        driver.grounded = self.sample.grounded();
        let span = self.sample.span().expect("read a stamped body");
        let reset = std::mem::take(&mut self.reset_springs)
            || self.last_generation.is_some_and(|before| before != span.after.generation);
        if reset {
            self.last_pose = None;
            if let Some(springs) = &mut driver.springs {
                springs.reset();
            }
        }
        self.last_generation = Some(span.after.generation);
        let retained = self.impact_release.map_or(0.0, |(retained, _)| retained);
        let pose_key = self.sample.pose_key().map(|key| (key, retained));
        // The eyes go over the published body on its owner's clock (M6 A22), as the face does.
        let body_now = body_ticks(span);
        let share = if driver.owner.is_some_and(|(_, defeated)| defeated) {
            0.0
        } else {
            driver.face.as_ref().map_or(1.0, FaceLayer::look_kept)
        };
        driver.player.set_eyes_share(share);
        let eyes = driver.player.published_eyes(body_now);
        let pose_moved = pose_key != self.last_pose || eyes != self.last_eyes;
        if pose_moved {
            assert!(self.sample.publish_to(driver.player.pose_mut()), "fixed body rig binding changed");
            driver.player.turn_published_eyes(body_now);
        }
        self.last_pose = pose_key;
        self.last_eyes = eyes;
        let ticks = self.impact_release.map_or_else(|| body_now, |(_, ticks)| ticks);
        // Judged by the body as presented this frame, which is solved already.
        let figure = if pose_moved { driver.render_figure() } else { *drawn.figure };
        let springs = driver.spring_turn(view, &root, &figure, key);
        let grounded = self.sample.grounded();
        let input = FinishInput {
            pose: if pose_moved { PoseChange::Whole } else { PoseChange::None },
            springs_root: Affine3A::from_mat4(root),
            springs_ticks: ticks,
            springs_run: springs.run,
            // The air on the body as presented, as every other character's (M6 Y3): springs are presentation.
            wind: springs.wind,
            floor: (springs.floor && grounded).then_some(root),
            torso_contact: grounded,
        };
        let done = finish(driver.body(), drawn, &input);
        assert!(
            self.sample.protected_matches_with_morph(driver.player.pose(), self.cosmetic_morph),
            "cosmetics changed the authoritative contact body"
        );
        driver.posed = true;
        Outcome {
            evaluated: pose_moved,
            springs: done.springs,
            spring_time: done.spring_time,
            ..Outcome::default()
        }
    }
}

fn body_ticks(span: BodyReadSpan) -> f64 {
    let after = span.after.owner_now.as_subticks();
    let before = span.before.owner_now.as_subticks();
    let behind = (1.0 - f64::from(span.fraction)) * (after - before) as f64;
    after as f64 / f64::from(SUBTICKS_PER_TICK) - behind / f64::from(SUBTICKS_PER_TICK)
}
