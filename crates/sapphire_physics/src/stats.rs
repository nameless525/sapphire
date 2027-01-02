//! What the world has done since it last reported (rule R9).

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// §3.2's physics budget for one fixed step on Desktop-Low, in microseconds.
pub const STEP_BUDGET_DESKTOP_LOW_US: f32 = 700.0;
/// §3.2's physics budget for one fixed step on Mobile-Low, in microseconds.
pub const STEP_BUDGET_MOBILE_LOW_US: f32 = 1200.0;

/// The world's size and the work it has done since [`take_stats`] was last called. Counts, not
/// time: this crate reads no clock (rule R2), so whoever runs the fixed step times it against
/// [`STEP_BUDGET_DESKTOP_LOW_US`] or [`STEP_BUDGET_MOBILE_LOW_US`].
///
/// [`take_stats`]: crate::PhysicsWorld::take_stats
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PhysicsStats {
    /// Static colliders in the world.
    pub statics: u32,
    /// Kinematic bodies in the world.
    pub bodies: u32,
    /// Calls to `move_and_collide`.
    pub moves: u32,
    /// Sweeps those moves made.
    pub move_sweeps: u32,
    /// Surfaces those moves hit.
    pub move_hits: u32,
    /// Moves that began by pushing a body out of something.
    pub overlaps_resolved: u32,
    /// Moves whose pushes ended with the body still in something: non-zero means a body is squeezed, or
    /// held in another by a wall.
    pub overlaps_unresolved: u32,
    /// Ray casts.
    pub ray_casts: u32,
    /// Shape casts, single and all-hits.
    pub shape_casts: u32,
    /// Overlap queries.
    pub overlap_queries: u32,
    /// Penetration queries.
    pub penetration_queries: u32,
    /// Colliders tested past the broadphase and their groups, and each triangle of theirs that a shape met: the closest
    /// thing to a cost. The triangles Jolt tries and doesn't meet aren't told.
    pub narrow_tests: u32,
    /// Results that didn't fit the buffers callers gave. Non-zero means a query lost hits.
    pub results_dropped: u32,
    /// Rigid bodies in the world.
    pub rigid_bodies: u32,
    /// Of those, the ones awake.
    pub rigid_awake: u32,
    /// Steps that dropped contacts between rigid bodies which didn't fit the world's limits. Jolt says that some were, not
    /// how many.
    pub rigid_steps_overflowed: u32,
}

/// What the last step of a solver worked on, a world's or a figure's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SolverCounts {
    /// Bodies awake now. In a world the characters that move are among them, two for each.
    pub awake: u32,
    /// Pairs of bodies near enough to touch. There may be more than [`RigidLimits::pairs`](crate::RigidLimits::pairs) or
    /// [`FigureRoom::pairs`](crate::dynamics::FigureRoom::pairs), which don't limit them by themselves.
    pub pairs: u32,
    /// Pairs of surfaces near enough for a contact, of which a pair of bodies may have several. At most
    /// [`RigidLimits::contacts`](crate::RigidLimits::contacts) or
    /// [`FigureRoom::contacts`](crate::dynamics::FigureRoom::contacts).
    pub contacts: u32,
}

#[derive(Debug, Default)]
pub(crate) struct Counters {
    pub(crate) moves: AtomicU32,
    pub(crate) move_sweeps: AtomicU32,
    pub(crate) move_hits: AtomicU32,
    pub(crate) overlaps_resolved: AtomicU32,
    pub(crate) overlaps_unresolved: AtomicU32,
    pub(crate) ray_casts: AtomicU32,
    pub(crate) shape_casts: AtomicU32,
    pub(crate) overlap_queries: AtomicU32,
    pub(crate) penetration_queries: AtomicU32,
    pub(crate) narrow_tests: AtomicU32,
    pub(crate) results_dropped: AtomicU32,
    pub(crate) rigid_steps_overflowed: AtomicU32,
}

impl Counters {
    pub(crate) fn add(counter: &AtomicU32, amount: u32) {
        counter.fetch_add(amount, Relaxed);
    }

    /// Every counter, named by destructuring so a new one can't be left out.
    fn all(&self) -> [&AtomicU32; 12] {
        let Self {
            moves,
            move_sweeps,
            move_hits,
            overlaps_resolved,
            overlaps_unresolved,
            ray_casts,
            shape_casts,
            overlap_queries,
            penetration_queries,
            narrow_tests,
            results_dropped,
            rigid_steps_overflowed,
        } = self;
        [
            moves,
            move_sweeps,
            move_hits,
            overlaps_resolved,
            overlaps_unresolved,
            ray_casts,
            shape_casts,
            overlap_queries,
            penetration_queries,
            narrow_tests,
            results_dropped,
            rigid_steps_overflowed,
        ]
    }

    /// Every count as it stands, for [`Self::restore`].
    pub(crate) fn snapshot(&self) -> [u32; 12] {
        self.all().map(|counter| counter.load(Relaxed))
    }

    /// Puts back what [`Self::snapshot`] saw.
    pub(crate) fn restore(&self, saved: [u32; 12]) {
        for (counter, value) in self.all().into_iter().zip(saved) {
            counter.store(value, Relaxed);
        }
    }

    pub(crate) fn take(&self, statics: u32, bodies: u32, rigid: (u32, u32)) -> PhysicsStats {
        let take = |counter: &AtomicU32| counter.swap(0, Relaxed);
        PhysicsStats {
            statics,
            bodies,
            moves: take(&self.moves),
            move_sweeps: take(&self.move_sweeps),
            move_hits: take(&self.move_hits),
            overlaps_resolved: take(&self.overlaps_resolved),
            overlaps_unresolved: take(&self.overlaps_unresolved),
            ray_casts: take(&self.ray_casts),
            shape_casts: take(&self.shape_casts),
            overlap_queries: take(&self.overlap_queries),
            penetration_queries: take(&self.penetration_queries),
            narrow_tests: take(&self.narrow_tests),
            results_dropped: take(&self.results_dropped),
            rigid_bodies: rigid.0,
            rigid_awake: rigid.1,
            rigid_steps_overflowed: take(&self.rigid_steps_overflowed),
        }
    }
}
