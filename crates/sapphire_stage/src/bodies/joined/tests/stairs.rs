//! One of two who hold each other on a flight of stairs is struck. Each foot stays on its tread, where IK has put it.

use sapphire_physics::{ColliderId, Group as Layer, PhysicsWorld, Shape, StaticCollider, StaticShape};
use sapphire_ragdoll::RagdollReactions;

use super::*;

/// How high a tread is over the one before it, and how deep it is, in metres.
const RISE: f32 = 0.15;
const TREAD: f32 = 0.3;

/// A floor, and from `z` 0 eight treads that go up toward +Z.
fn flight() -> Vec<StaticCollider> {
    let block = |id: u32, half_extents: Vec3, middle: Vec3| StaticCollider {
        id: ColliderId(id),
        shape: StaticShape::Convex(Shape::Box { half_extents }),
        pose: sapphire_physics::Pose::at(middle),
        memberships: Layer::World.mask(),
    };
    let mut colliders = vec![block(0, Vec3::new(30.0, 0.5, 30.0), Vec3::new(0.0, -0.5, 0.0))];
    colliders.extend((0..8).map(|tread| {
        let half = RISE * (tread + 1) as f32 * 0.5;
        let middle = Vec3::new(0.0, half, TREAD * (tread as f32 + 0.5));
        block(tread + 1, Vec3::new(2.0, half, TREAD * 0.5), middle)
    }));
    colliders
}

/// How high the flight is at `z`.
fn height(z: f32) -> f32 {
    if z < 0.0 { 0.0 } else { RISE * ((z / TREAD).floor() + 1.0).min(8.0) }
}

/// Two with IK for their feet on the flight, one of whom has had a hand on the other for a while: one above the other, or side
/// by side with each foot on a tread of its own.
fn holding(hold: Name, is_across: bool, turns: Turns<'_>) -> Stage {
    let mut stage = Stage::pairs(turns, 0);
    stage.scene.stand_on(&PhysicsWorld::new(flight(), 0).expect("a world"));
    let places = if is_across {
        let apart = if hold == HANDSHAKE { APART } else { 0.55 };
        [(-0.5 * apart, 0.6, 0.5 * PI), (0.5 * apart, 0.6, -0.5 * PI)]
    } else {
        [(0.0, 0.45, 0.0), (0.0, 1.05, PI)]
    };
    for (number, (x, z, yaw)) in places.into_iter().enumerate() {
        let root =
            Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), Vec3::new(x, height(z - 0.01), z));
        stage.spawn(root, 60.0 + 23.0 * number as f64);
        let mut person = stage.scene.world_mut().entity_mut(stage.people[number].entity);
        let driver = person.take::<GraphDriver>().expect("spawned");
        person.insert(with_legs(driver));
    }
    stage.frames(60, 1.0);
    let who = [0, 1].map(|who| stage.people[who].entity);
    stage.scene.hold(hold, &who, Source::Authored).expect("they may");
    stage.frames(90, 1.0);
    stage
}

/// Where an anchor of somebody's is drawn, in the world.
fn at(stage: &Stage, who: usize, name: &str) -> Vec3 {
    let anchor = stage.body.anchor(AnchorId::named(name).expect("its name")).expect("everybody's");
    let segment = stage.people[who].root * stage.joint(who, anchor.segment.index());
    segment.transform_point3(Vec3::from_array(anchor.point))
}

/// Where somebody's soles are drawn, the left heel and ball and then the right, in the world.
fn soles(stage: &Stage, who: usize) -> [Vec3; 4] {
    super::super::member::SOLES.map(|name| at(stage, who, name))
}

/// Either is struck hard from in front, from a side and from behind. The push leaves their soles within a millimetre of where they'd
/// be without it, and closing what it opened takes none of them any farther.
#[test]
fn whoever_is_struck_on_a_stair_keeps_their_feet() {
    let shoulder = Name::new("hand_on_shoulder");
    for (hold, to, may_slide) in [(HANDSHAKE, "palm_r", 0.001), (shoulder, "shoulder_top_l", 0.0005)] {
        for is_across in [false, true] {
            let open = |stage: &Stage| at(stage, 0, "palm_r").distance(at(stage, 1, to));
            let blows = (0..2).flat_map(|struck| [0.0, 0.5 * PI, PI].map(|turn| (struck, turn)));
            for (struck, turn) in blows {
                let what = format!("{to}, across {is_across}, {struck} from {turn}");
                let [mut stage, mut quiet] = [(); 2].map(|()| holding(hold, is_across, SWAYS));
                for who in 0..2 {
                    let high = soles(&quiet, who).map(|sole| sole.y - height(sole.z));
                    assert!(
                        high.iter().all(|high| high.abs() < 0.006),
                        "{what}: {high:?} m over their treads"
                    );
                }
                assert!(open(&quiet) < 0.001, "{what}: {} m apart", open(&quiet));
                let from = stage.people[struck].root.transform_vector3(Quat::from_rotation_y(turn) * Vec3::Z);
                let velocity = from * -RagdollReactions::shipped().strike[2];
                assert!(stage.scene.hit(stage.people[struck].entity, Blow { velocity, spin: Vec3::ZERO }));
                let mut far = 0.0_f32;
                for tick in 0..60 {
                    stage.frame(1.0);
                    quiet.frame(1.0);
                    assert!(open(&stage) < 0.0015, "{what}, tick {tick}: {} m open", open(&stage));
                    for who in 0..2 {
                        for (now, then) in soles(&stage, who).iter().zip(soles(&quiet, who)) {
                            let slid = now.distance(then);
                            assert!(slid < may_slide, "{what}, tick {tick}: {who} slid by {slid} m");
                        }
                    }
                    let head = |stage: &Stage| stage.joint(struck, SegmentId::Head.index()).w_axis;
                    far = far.max(head(&stage).distance(head(&quiet)));
                }
                assert!(far > 0.03, "{what}: {far} m, or this shows nothing");
            }
        }
    }
}
