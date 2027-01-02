//! Where the next solve begins: where the last one left a member.
//!
//! A group's tick differs from the one before by a few millimetres of its clips. A solve that goes on from there needs few
//! steps. It also stays with the answer it had, where a hold has several.
//!
//! **It's kept as what the solve added to the target,** and not as places in the group's frame. So it follows the clip, and
//! nothing in it changes when the group's origin moves.
//!
//! **What held comes with it.** How stiff all pulls made each joint: without that a pose that had come to rest sets off
//! again. Which limits and pairs pressed, and how hard: a solve finds that by itself, but in a ring of six at half as many
//! operations more. And the last step, for the next to be judged by.

use sapphire_body::{Body, Frame};

use crate::capsule::Capsule;
use crate::curvature::stiffened;
use crate::figure::{Eases, Figure, Moves, SEGMENTS, Turned};
use crate::maths::Vector;
use crate::pairs::{self, Name, Pairs};
use crate::problem::{Free, Member};
use crate::real::Real;
use crate::rows::{MEMBERS, Rows};
use crate::tuning::{MOST_OBSTACLES, MOST_PUSHES};

/// Where a member's next solve begins: [`Scratch::start`](crate::Scratch::start) gives it after the last, for the caller to
/// keep and to hand in as [`Member::start`](crate::Member::start). It allocates nothing.
///
/// It's that member's own. Others may come, go or change their order meanwhile. It fits the body it was made for and no
/// other, and any target of that body: what the last solve added is laid on whatever the clip does now. Where the clip is cut
/// to somewhere else altogether, or the member is moved, whoever cut or moved it leaves the start out.
#[derive(Clone, Debug)]
pub struct Start {
    /// Its body, by [`shape`].
    shape: u64,
    /// Which of its problem's members it was: how the starts of one solve know each other.
    seat: u8,
    root: Vector<f32>,
    turned: [Turned<f32>; SEGMENTS],
    /// What share of its ease each joint kept under the last pulls.
    kept: Eases<f32>,
    /// The sides on which each joint pressed against its limit, a bit each.
    pressed: [u8; SEGMENTS],
    /// The pairs that pushed: the first `count`.
    pushes: [Pushed; MOST_PUSHES],
    count: u8,
    /// The keys of the obstacles that pushed, in the order they came up.
    obstacles: [Option<u64>; MOST_OBSTACLES],
    /// The last step and how much of it was taken, if there was one.
    last: Option<(Moves<f32>, f32)>,
}

/// A pair that pushed: which of the member's capsules, at which of the pair's places, and how hard.
#[derive(Clone, Copy, Debug)]
struct Pushed {
    own: u8,
    /// Which member's it pushed, and that one's capsule. Past the members the number is an obstacle's in
    /// [`Start::obstacles`].
    other: u8,
    capsule: u8,
    place: u8,
    pull: f32,
}

impl Start {
    /// Where member `m` stands, once a solve has ended.
    pub(crate) fn of<R: Real>(
        m: usize,
        figure: &Figure<R>,
        rows: &Rows<R>,
        pairs: &Pairs<R>,
        last: Option<&(Moves<R>, R)>,
    ) -> Self {
        let eases = stiffened(figure, m, &rows.list);
        let mut kept = Eases { root: 1.0, turns: [1.0; SEGMENTS] };
        if figure.root_moves() {
            kept.root = (eases.root / figure.eases.root).get();
        }
        for s in (0..SEGMENTS).filter(|s| figure.turning >> s & 1 != 0) {
            kept.turns[s] = (eases.turns[s] / figure.eases.turns[s]).get();
        }
        let mut start = Self {
            seat: m as u8,
            kept,
            pressed: rows.pressed(m),
            last: last.map(|(step, taken)| (step.to(), taken.get())),
            ..Self::bare(figure)
        };
        for (pair, place, pull) in rows.pushed() {
            let (member, own) = pairs::whose(pair[0]);
            if member != m {
                continue;
            }
            let (other, capsule) = match pairs::obstacle(pair[1]) {
                None => pairs::whose(pair[1]),
                Some(at) => {
                    let key = pairs.joins.obstacle_key(at);
                    let same = |held: &Option<u64>| held.is_none_or(|held| held == key);
                    let Some(at) = start.obstacles.iter().position(same) else { continue };
                    start.obstacles[at] = Some(key);
                    (MEMBERS + at, 0)
                }
            };
            let [own, other, capsule] = [own, other, capsule].map(|number| number as u8);
            start.push(Pushed { own, other, capsule, place, pull: pull.get() });
        }
        start
    }

    /// One that begins at `pose`, for `body` with its clip at `target`: for somebody who is drawn elsewhere than a solve left
    /// them. Nothing is known of what holds them there, so the first step finds that out. None where a pose isn't one of
    /// that body.
    #[must_use]
    pub fn at(body: &Body, target: &[Frame], pose: &[Frame]) -> Option<Self> {
        let member =
            Member { body, target, free: Free::ALL, solid: true, start: None, pace: None, drawn: None };
        let mut figure = Figure::<f32>::new(&member, target.try_into().ok()?);
        figure.put(pose.try_into().ok()?);
        figure.is_somewhere().then(|| Self::bare(&figure))
    }

    /// Where `figure` stands, and nothing else.
    fn bare<R: Real>(figure: &Figure<R>) -> Self {
        Self {
            shape: shape(figure),
            seat: 0,
            root: figure.root_moved().to(),
            turned: std::array::from_fn(|s| figure.turned(s).to()),
            kept: Eases { root: 1.0, turns: [1.0; SEGMENTS] },
            pressed: [0; SEGMENTS],
            pushes: [Pushed { own: 0, other: 0, capsule: 0, place: 0, pull: 0.0 }; MOST_PUSHES],
            count: 0,
            obstacles: [None; MOST_OBSTACLES],
            last: None,
        }
    }

    /// Keeps `pushed`, or with no room the harder one of it and the softest.
    fn push(&mut self, pushed: Pushed) {
        let count = usize::from(self.count);
        if let Some(free) = self.pushes.get_mut(count) {
            (*free, self.count) = (pushed, self.count + 1);
            return;
        }
        let softest = self.pushes.iter_mut().reduce(|a, b| if b.pull < a.pull { b } else { a });
        if let Some(softest) = softest.filter(|softest| softest.pull < pushed.pull) {
            *softest = pushed;
        }
    }

    /// Whether it's of `figure`'s body.
    pub(crate) fn fits<R: Real>(&self, figure: &Figure<R>) -> bool {
        self.shape == shape(figure)
    }

    pub(crate) fn seat(&self) -> usize {
        usize::from(self.seat)
    }

    pub(crate) fn lay_on<R: Real>(&self, figure: &mut Figure<R>) {
        figure.go_on(self.root.to(), &self.turned.map(Turned::to));
    }

    pub(crate) fn eases<R: Real>(&self) -> Eases<R> {
        Eases { root: R::of(self.kept.root), turns: self.kept.turns.map(R::of) }
    }

    pub(crate) fn last<R: Real>(&self) -> Option<(Moves<R>, R)> {
        self.last.as_ref().map(|(step, taken)| (step.to(), R::of(*taken)))
    }

    pub(crate) fn pressed(&self) -> [u8; SEGMENTS] {
        self.pressed
    }

    /// The pairs that pushed, as the problem names them in which it's member `m` and whoever sat at a seat is `now` there.
    /// Those whose other isn't there any more are gone.
    pub(crate) fn pushed<'a, R: Real>(
        &'a self,
        m: usize,
        now: &'a [Option<usize>; MEMBERS],
        pairs: &'a Pairs<R>,
    ) -> impl Iterator<Item = ([Name; 2], u8, R)> + 'a {
        self.pushes[..usize::from(self.count)].iter().filter_map(move |pushed| {
            let own = pairs::name(m, usize::from(pushed.own));
            let other = match usize::from(pushed.other).checked_sub(MEMBERS) {
                Some(at) => pairs.joins.obstacle_with(self.obstacles[at]?)?,
                None => {
                    let member = if pushed.other == self.seat { m } else { now[usize::from(pushed.other)]? };
                    pairs::name(member, usize::from(pushed.capsule))
                }
            };
            Some(([own.min(other), own.max(other)], pushed.place, R::of(pushed.pull)))
        })
    }
}

/// A number for a body, by its capsules: two bodies with the same one keep apart from others alike.
fn shape<R: Real>(figure: &Figure<R>) -> u64 {
    let numbers = figure.capsules.iter().flat_map(Capsule::numbers);
    // FNV-1a over whole numbers. It only has to tell a swapped mesh, not withstand anybody.
    numbers.fold(0xcbf2_9ce4_8422_2325, |sum, number| {
        (sum ^ u64::from(number.get().to_bits())).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use sapphire_math::Vec3;
    use sapphire_math::det::{quat_angle_between, quat_from_axis_angle, quat_mul, quat_normalize};

    use super::*;
    use crate::common::{Bench, Dice, Scene, block, heap};
    use crate::problem::Obstacle;
    use crate::report::Room;
    use crate::solve::Work;

    /// What pushes in `scene` before its first step.
    fn carried(scene: &Scene) -> Vec<([Name; 2], u8, f32)> {
        let mut work = Work::<f32>::new(Room::EIGHT);
        scene.problem(0, |problem| work.solve(problem)).expect("it's solved");
        work.rows.pushed().collect()
    }

    /// Three stand in each other and in a post. The first leaves, and something comes to stand before the post on the list.
    #[test]
    fn who_pushed_whom_is_known_when_the_numbers_change() {
        let mut scene = heap(&mut Dice(3), 3, 0.2, 0.3);
        scene.goals.clear();
        scene.obstacles.push(Obstacle { key: 9, ..block(Vec3::Y, Vec3::new(0.05, 1.0, 0.05)) });
        Bench::new().tick(&mut scene, 1);
        let before = carried(&scene);

        scene.targets.remove(0);
        scene.free.remove(0);
        scene.starts.remove(0);
        scene
            .obstacles
            .push(Obstacle { key: 5, ..block(Vec3::new(9.0, 1.0, 0.0), Vec3::new(0.05, 1.0, 0.05)) });
        let now = |name: Name| match pairs::obstacle(name) {
            Some(_) => name + 1,
            None => name - pairs::name(1, 0),
        };
        let stay = before.iter().filter(|([a, _], ..)| pairs::whose(*a).0 > 0);
        let expected: Vec<_> = stay.map(|&([a, b], place, pull)| ([now(a), now(b)], place, pull)).collect();
        let on_the_post = expected.iter().filter(|([_, b], ..)| pairs::obstacle(*b).is_some()).count();
        let counts = [before.len() - expected.len(), on_the_post, expected.len() - on_the_post];
        assert!(
            counts.iter().all(|&count| count > 0),
            "one kind isn't there, so nothing is shown: {counts:?}"
        );
        assert_eq!(carried(&scene), expected);
    }

    #[test]
    fn the_hardest_pushes_are_kept() {
        let mut scene = Scene::standing(&[(0.0, 0.0, 0.0)]);
        Bench::new().tick(&mut scene, 1);
        let mut start = scene.starts[0].clone().expect("it was solved");
        start.count = 0;
        // Every number up to 40, in another order.
        for k in 0..40u16 {
            start.push(Pushed { own: 0, other: 1, capsule: 0, place: 0, pull: f32::from(k * 7 % 40) });
        }
        let mut pulls = start.pushes.map(|pushed| pushed.pull);
        pulls.sort_unstable_by(f32::total_cmp);
        assert_eq!(pulls, std::array::from_fn(|k| (40 - MOST_PUSHES + k) as f32));
    }

    /// A start made of a pose begins at that pose, wherever it stands and however far its joints have turned from the clip.
    /// No forearm is told to have turned the long way round, as what that costs has no end. A clip bends an elbow about other
    /// axes than the solver does, so it has crooked ones here.
    #[test]
    fn a_start_of_a_pose_is_at_it() {
        let mut dice = Dice(5);
        let scene = Scene::standing(&[(0.0, 0.0, 0.0)]);
        let body = &scene.body;
        for (most, crooked) in [(0.1, 0.0), (1.0, 0.0), (1.0, 0.6), (2.0, 0.6)] {
            for _ in 0..50 {
                let mut clip = scene.targets[0];
                let mut turn = |most: f32| Vec3::new(dice.next(), dice.next(), dice.next()) * most;
                for frame in &mut clip {
                    let by = quat_from_axis_angle(turn(1.0).normalize_or(Vec3::X), crooked);
                    frame.rotation = quat_normalize(quat_mul(by, frame.rotation));
                }
                let member = Member {
                    body,
                    target: &clip,
                    free: Free::ALL,
                    solid: true,
                    start: None,
                    pace: None,
                    drawn: None,
                };
                let on_the_clip = || Figure::<f32>::new(&member, &clip);
                let mut figure = on_the_clip();
                figure.step(
                    &Moves {
                        root: Vector::of(turn(0.2)),
                        turns: std::array::from_fn(|_| Vector::of(turn(most))),
                    },
                    1.0,
                );
                let pose = figure.frames();
                let mut again = on_the_clip();
                // Both signs of a rotation are the same turn, and a pose may come with either.
                let told = pose.map(|frame| Frame { rotation: -frame.rotation, ..frame });
                Start::at(body, &clip, &told).expect("they're of its body").lay_on(&mut again);
                for s in 0..SEGMENTS {
                    let is_short =
                        |turned: Turned<f32>| !matches!(turned, Turned::Hinge([_, on]) if on.cos < 0.0);
                    assert!(is_short(again.turned(s)), "{most}, {s}: {:?}", again.turned(s));
                }
                for (s, (is, was)) in again.frames().iter().zip(&pose).enumerate() {
                    let off = quat_angle_between(is.rotation, was.rotation);
                    assert!(
                        off < 2e-3 && is.translation.distance(was.translation) < 1e-6,
                        "{most}, {s}: {off}"
                    );
                }
            }
        }
    }
}
