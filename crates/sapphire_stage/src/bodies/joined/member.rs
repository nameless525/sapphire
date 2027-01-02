//! One who's joined with others: what their own job leaves for the group's, and what they keep of a group they've left.

use std::sync::Arc;

use bevy_ecs::change_detection::Tick;
use sapphire_anim::sole_stands;
use sapphire_body::{AnchorId, Body, Frame, SegmentId};
use sapphire_interaction::{Kept, Torn, Who};
use sapphire_math::{Mat4, Vec3};

use crate::bodies::drawn::Drawn;
use crate::bodies::finish::{FinishInput, FinishWork, PoseChange, finish};
use crate::bodies::graph::GraphDriver;
use sapphire_ground::Ground;

/// A frame a segment, each in its parent's and the pelvis's in the character's own space.
type Segments = [Frame; SegmentId::COUNT];

/// How many parts a group's clock has to a tick.
const SUBTICKS: f64 = 16_384_000.0;

/// What a character has of being in a group. None for one who's in none and was in none lately, as nearly everybody is.
///
/// It's for one body in one group, so nobody gets it by a copy: a copied driver, or one made for a new version of the
/// mesh, has none, and whoever it was made from is out of their group.
#[derive(Debug, Default)]
pub(in crate::bodies) struct Membership(Option<Box<Member>>);

impl Clone for Membership {
    fn clone(&self) -> Self {
        Self(None)
    }
}

#[derive(Debug)]
struct Member {
    who: Who,
    /// Since when they've had their mesh.
    mesh_since: Option<Tick>,
    /// Their mesh's body at the size they're drawn. All that's below is at that size.
    body: Arc<Body>,
    /// Whether a group has them this frame. So [`Joins`](super::Joins) says as a frame settles, and nobody else.
    is_in: bool,
    /// How they were drawn in the group they've left, while that fades.
    kept: Option<Kept>,
    /// What the graph and IK gave last, without what's kept: that's laid on it anew each time, or it would add up.
    own: Segments,
    /// The same with it, for the group, and how much each sole stands.
    clip: Segments,
    stands: [f32; 4],
    /// Whether the group hasn't had that yet.
    is_new: bool,
    /// Whether the graph jumped since the group last had them.
    has_jumped: bool,
    /// When what's kept was last laid on, and when the group last had them, in subticks of their own clock.
    laid_at: u64,
    posed_at: Option<u64>,
    /// What their job says of this frame's finish, which is the group's to do.
    owed: Option<FinishInput>,
    /// The last such, for a frame without one.
    last: FinishInput,
}

pub(super) fn subticks(ticks: f64) -> u64 {
    // Whole up to a hundred days of play, and at 0 for what's no time.
    (ticks * SUBTICKS) as u64
}

impl Membership {
    fn member(&mut self) -> Option<&mut Member> {
        self.0.as_deref_mut()
    }

    pub(in crate::bodies) fn who(&self) -> Option<Who> {
        Some(self.0.as_ref()?.who)
    }

    /// Since when they had had their mesh as they came.
    pub(super) fn mesh_since(&self) -> Option<Tick> {
        self.0.as_ref()?.mesh_since
    }

    /// Where a member stands by their `root`: None if that draws them at another size than their body's.
    pub(super) fn placed(&self, root: &Mat4) -> Option<Frame> {
        self.0.as_ref()?.body.placed(root)
    }

    /// Their body, and where they stand by their `root`, as [`Self::placed`].
    pub(super) fn stands_at(&self, root: &Mat4) -> Option<(&Arc<Body>, Frame)> {
        let body = &self.0.as_ref()?.body;
        Some((body, body.placed(root)?))
    }

    /// Whether a group has them this frame.
    pub(in crate::bodies) fn is_in(&self) -> bool {
        self.0.as_ref().is_some_and(|member| member.is_in)
    }

    /// The graph starts somewhere else than where it was: nothing is left of how they were drawn there.
    pub(in crate::bodies) fn jump(&mut self) {
        if let Some(member) = self.member() {
            member.has_jumped = true;
            member.kept = None;
        }
    }

    /// Leaves this frame's finish to their group. False for whoever is in none, whose own job goes on to it.
    pub(in crate::bodies) fn leave_finish(&mut self, input: FinishInput) -> bool {
        let Some(member) = self.member().filter(|member| member.is_in) else { return false };
        (member.owed, member.last) = (Some(input), input);
        true
    }

    /// A group has them this frame, or none does.
    pub(super) fn settle(&mut self, is_in: bool) {
        if let Some(member) = self.member() {
            (member.is_in, member.owed) = (is_in, None);
        }
    }

    /// Takes what's left of how they were drawn in the group they're out of.
    pub(super) fn keep(&mut self, kept: Kept) {
        if let Some(member) = self.member() {
            member.laid_at = member.posed_at.take().unwrap_or(member.laid_at);
            member.kept = Some(kept);
        }
    }
}

impl GraphDriver {
    /// The body `made` for this character's mesh at the size that `root` draws them. None if that's no one size.
    /// Allocates for whoever isn't drawn as they were made, the first time, whether they're taken then or wait.
    pub(super) fn body_as_drawn(&mut self, made: &Arc<Body>, root: &Mat4) -> Option<Arc<Body>> {
        let (_, size) = Frame::and_size(root)?;
        let fits = |body: &&Arc<Body>| body.placed(&Mat4::from_scale(Vec3::splat(size))).is_some();
        let had = self.membership.0.as_ref().map(|member| &member.body);
        let there = had.into_iter().chain([made]).chain(&self.sized_body).find(fits);
        if let Some(there) = there {
            return Some(Arc::clone(there));
        }
        self.sized_body = made.at_size(size).map(Arc::new);
        self.sized_body.clone()
    }

    /// Makes this character ready to be in a group with `body`, their mesh's at their size. The group's first frame has
    /// the pose drawn last, if the graph has nothing newer by then.
    pub(super) fn make_member(&mut self, who: Who, body: &Arc<Body>, mesh_since: Option<Tick>) {
        if let Some(springs) = &mut self.springs {
            springs.make_room_for_others();
        }
        if let Some(member) = self.membership.member().filter(|member| Arc::ptr_eq(&member.body, body)) {
            // It may still have something of an earlier group. Its clock begins anew.
            (member.who, member.mesh_since) = (who, mesh_since);
            (member.posed_at, member.is_new, member.has_jumped) = (None, true, false);
            return;
        }
        let place = self.posed.map_or(Mat4::IDENTITY, |posed| posed.root);
        // One of another size is still drawn away from its clip. What's in the joints has that in it, and what
        // the graph gave hasn't.
        let grown = self.membership.member().and_then(|member| {
            let by = body.size() / member.body.size();
            let own = member.own.map(|frame| Frame { translation: frame.translation * by, ..frame });
            Some((member.kept.take()?.at_size(by), own, member.laid_at))
        });
        let (kept, own, laid_at) = match grown {
            Some((kept, own, laid_at)) => (Some(kept), own, laid_at),
            None => (None, body.segments_from_joints(self.player.pose().locals()), 0),
        };
        let clip = body.segments_from_joints(self.player.pose().locals());
        let ticks = self.posed.map_or(0.0, |posed| posed.ticks);
        let still = FinishInput {
            pose: PoseChange::None,
            travel: Vec3::ZERO,
            springs_ticks: ticks,
            springs_run: false,
            wind: Vec3::ZERO,
            on_ground: false,
            torso_contact: false,
        };
        let stands = self.stands(body, &clip, &place);
        self.membership.0 = Some(Box::new(Member {
            who,
            mesh_since,
            body: Arc::clone(body),
            is_in: false,
            kept,
            own,
            clip,
            stands,
            is_new: true,
            has_jumped: false,
            laid_at,
            posed_at: None,
            owed: None,
            last: still,
        }));
    }

    /// Whether they can be in a group: not a body that the simulation solved, which it reads its hits from.
    pub(super) fn may_join(&self) -> bool {
        !self.player.pose().shows_a_solved_body()
    }

    /// Why whoever is in a group can't be solved with it this frame, now that everyone's posed.
    pub(super) fn leaves_now(&mut self) -> Option<Torn> {
        let may_join = self.may_join();
        let member = self.membership.member()?;
        if std::mem::take(&mut member.has_jumped) {
            return Some(Torn::Moved);
        }
        (!may_join).then_some(Torn::Forced)
    }

    /// After the graph and IK, before a ragdoll: lays on what's left of a group they were in, and reads the pose for
    /// the one they're in now. `evaluated` says whether the graph moved, and the answer whether anything did. While a
    /// fall `waits` to start, nothing fades, so that it starts from the pose drawn. Nobody else has anything to do
    /// here.
    pub(in crate::bodies) fn join_pose(
        &mut self,
        evaluated: bool,
        ticks: f64,
        place: &Mat4,
        waits: bool,
    ) -> bool {
        let Some(member) = self.membership.member() else { return evaluated };
        if !member.is_in && member.kept.is_none() {
            self.membership.0 = None;
            return evaluated;
        }
        if evaluated {
            member.own = member.body.segments_from_joints(self.player.pose().locals());
        }
        let now = subticks(ticks);
        let span = if waits { 0 } else { now.saturating_sub(member.laid_at) };
        member.laid_at = now;
        let mut moved = evaluated;
        // On a clock that stands still the joints have it already.
        if let Some(kept) = member.kept.as_mut().filter(|_| evaluated || span > 0) {
            member.clip = member.own;
            if !kept.lay_on(&member.body, &mut member.clip, span) {
                member.kept = None;
            }
            member.body.joints_from_segments(&member.clip, self.player.pose_mut().locals_mut());
            moved = true;
        } else if evaluated {
            member.clip = member.own;
        }
        if moved && member.is_in {
            member.is_new = true;
            let (body, clip) = (Arc::clone(&member.body), member.clip);
            let stands = self.stands(&body, &clip, place);
            if let Some(member) = self.membership.member() {
                member.stands = stands;
            }
        }
        moved
    }

    /// How much each sole stands, the left heel and ball and then the right, for a body at `place`: by the ground
    /// that IK has the foot on, and without IK by the floor that the clip was made on. Nothing stands in the air.
    pub(super) fn stands(&self, body: &Body, segments: &Segments, place: &Mat4) -> [f32; 4] {
        if !self.grounded {
            return [0.0; 4];
        }
        let Some(place) = body.placed(place) else { return [0.0; 4] };
        let model = Body::in_model(segments);
        let feet = self.ik.as_ref().and_then(|ik| ik.feet());
        std::array::from_fn(|sole| {
            let Some(anchor) = AnchorId::named(SOLES[sole]).and_then(|id| body.anchor(id)) else {
                return 0.0;
            };
            let (segment, point) = (anchor.segment.index(), Vec3::from_array(anchor.point));
            // The skin may be thinner than the shoe, so it's the way it has risen since rest that counts.
            let at_rest = body.rest()[segment].point(point).y;
            let at = model[segment].point(point) - Vec3::Y * at_rest;
            match feet {
                Some(feet) => feet.stands(sole / 2, place.point(at), at.y),
                None => sole_stands(at.y),
            }
        })
    }
}

/// As [`Group::pose`](sapphire_interaction::Group::pose) takes them.
pub(super) const SOLES: [&str; 4] = ["heel_l", "ball_l", "heel_r", "ball_r"];

/// What a group is told of a member: their segments and how much their soles stand if those are new, and how many
/// subticks have gone by for them.
pub(super) type Told<'a> = (Option<(&'a Segments, [f32; 4])>, u64);

impl Membership {
    /// What their group is told of them at `ticks`. A clip is told once.
    pub(super) fn tell(&mut self, ticks: Option<f64>) -> Option<Told<'_>> {
        let member = self.member()?;
        // Whoever has no clock this frame keeps the time they had, if they had any.
        let now = ticks.map(subticks).or(member.posed_at);
        let span = now.zip(member.posed_at).map_or(0, |(now, then)| now.saturating_sub(then));
        member.posed_at = now;
        let is_new = std::mem::take(&mut member.is_new);
        Some((is_new.then_some((&member.clip, member.stands)), span))
    }
}

impl GraphDriver {
    /// Puts a member where the group has them now. They're finished after.
    pub(super) fn take_drawn(&mut self, segments: &Segments) {
        let Some(member) = self.membership.member() else { return };
        member.body.joints_from_segments(segments, self.player.pose_mut().locals_mut());
        // Whoever's own source has nothing new is moved by the others all the same. Their hair is where it was.
        let input = member.owed.get_or_insert(FinishInput { pose: PoseChange::None, ..member.last });
        if input.pose == PoseChange::None {
            input.pose = PoseChange::Carried;
        }
    }

    /// Finishes a member's frame at `root`: nothing if neither their own source nor their group had anything to do.
    pub(super) fn finish_member(
        &mut self,
        drawn: &mut Drawn<'_>,
        (root, is_off_screen): (&Mat4, bool),
        ground: &Ground,
    ) -> Option<FinishWork> {
        let mut input = self.membership.member()?.owed.take()?;
        input.springs_run &= !is_off_screen;
        Some(finish(self.body(), drawn, root, &input, ground))
    }
}
