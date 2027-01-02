//! On the scenery of every zone that's committed, each purpose meets what physics meets with that purpose's groups, to
//! the bit: over a grid of rays, balls, shapes and boxes.

use std::path::{Path, PathBuf};

use sapphire_colliders::{ColliderDocument, ColliderSet, Group};
use sapphire_ground::{Ground, Near, Purpose, Whose};
use sapphire_math::{Quat, Vec3};
use sapphire_physics::{
    ColliderId, HeightField, HitTarget, PhysicsWorld, Pose, QueryFilter, RayTally, Shape, StaticCollider,
    StaticGeometryView, StaticShape,
};

/// What each purpose met when whoever asked wrote their own filter.
const PURPOSES: [(Purpose, QueryFilter); 8] = [
    (Purpose::Foot, QueryFilter::new(Group::World.mask())),
    (Purpose::Hold, QueryFilter::new(Group::World.mask())),
    (Purpose::Step, QueryFilter::new(Group::World.mask())),
    (Purpose::Fall, QueryFilter::new(Group::World.mask())),
    (Purpose::Camera, QueryFilter::new(Group::World.mask().union(Group::CameraBlocker.mask()))),
    (Purpose::Sound, QueryFilter::new(Group::World.mask())),
    (Purpose::Raft, QueryFilter::new(Group::World.mask()).excluding_colliders(Group::Ice.mask())),
    (Purpose::Body, QueryFilter::new(Group::World.mask())),
];

/// Every collider document and every baked set under `folder`.
fn sets_under(folder: &Path, into: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).expect("a folder of the repository") {
        let path = entry.expect("its entry").path();
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if path.is_dir() {
            sets_under(&path, into);
        } else if name.ends_with(".colliders.ron") || name.ends_with(".scol") {
            into.push(path);
        }
    }
}

fn world_of(path: &Path) -> PhysicsWorld {
    let bytes = if path.extension().is_some_and(|extension| extension == "ron") {
        let text = std::fs::read_to_string(path).expect("it reads");
        ColliderDocument::from_ron(&text)
            .expect("a document")
            .cook()
            .expect("it cooks")
            .to_cooked()
            .expect("writes")
    } else {
        let bytes = std::fs::read(path).expect("it reads");
        let mut aligned = sapphire_serialize::cooked::AlignedVec::new();
        aligned.extend_from_slice(&bytes);
        aligned
    };
    PhysicsWorld::from_cooked(ColliderSet::read(&bytes).expect("a set"), 0).expect("a world")
}

/// What no committed document has: rolling terrain with a hole in it, ice over a dip, and what only a camera and only a
/// character meet.
fn made() -> PhysicsWorld {
    let side = 33_u32;
    let heights = (0..side * side).map(|k| ((k % side) * 700 + (k / side) * 311) as u16).collect();
    let mut holes = vec![0; HeightField::hole_words(side, side)];
    holes[3] = 0xff;
    let field = HeightField {
        spacing: 1.0,
        columns: side,
        rows: side,
        height_min: -2.0,
        height_max: 6.0,
        heights,
        holes: holes.into(),
    };
    let block = |id, at, half: Vec3, memberships| StaticCollider {
        id: ColliderId(id),
        shape: StaticShape::Convex(Shape::Box { half_extents: half }),
        pose: Pose::new(at, Quat::from_rotation_y(0.3)),
        memberships,
    };
    let terrain = StaticCollider {
        id: ColliderId(0),
        shape: StaticShape::HeightField(field),
        pose: Pose::at(Vec3::new(-16.0, 0.0, -16.0)),
        memberships: Group::World.mask(),
    };
    let statics = vec![
        terrain,
        block(1, Vec3::new(4.0, 3.0, 2.0), Vec3::new(3.0, 0.1, 3.0), Group::World | Group::Ice),
        block(2, Vec3::new(-4.0, 3.0, 2.0), Vec3::new(1.0, 2.0, 1.0), Group::CameraBlocker.mask()),
        block(3, Vec3::new(-4.0, 3.0, -6.0), Vec3::new(1.0, 2.0, 1.0), Group::CharacterBlocker.mask()),
        block(4, Vec3::new(5.0, 3.0, -6.0), Vec3::new(1.0, 2.0, 1.0), Group::World | Group::Climbable),
    ];
    PhysicsWorld::new(statics, 0).expect("a world")
}

/// The corners of what's in a world, from where its colliders stand, no farther out than 120 m.
fn reach(world: &PhysicsWorld) -> (Vec3, Vec3) {
    let (low, high) = world.statics().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), view| {
        (low.min(view.pose.position), high.max(view.pose.position))
    });
    let far = Vec3::splat(120.0);
    ((low - 3.0).max(-far), (high + 3.0).min(far))
}

fn id(target: HitTarget) -> Whose {
    let HitTarget::Static(id) = target else { panic!("no bodies here") };
    Whose::Static(id)
}

/// How many of `asked` questions had an answer.
#[derive(Debug, Default)]
struct Answered {
    rays: u32,
    sweeps: u32,
    pushes: u32,
    overlaps: u32,
    boxes: u32,
}

fn holds(world: &PhysicsWorld, name: &str) -> Answered {
    const STEPS: [u32; 3] = [9, 4, 9];
    let ground = Ground::on(world);
    let (low, high) = reach(world);
    let mut answered = Answered::default();
    for k in 0..STEPS.iter().product::<u32>() {
        let share = Vec3::new(
            (k % STEPS[0]) as f32 / (STEPS[0] - 1) as f32,
            (k / STEPS[0] % STEPS[1]) as f32 / (STEPS[1] - 1) as f32,
            (k / STEPS[0] / STEPS[1]) as f32 / (STEPS[2] - 1) as f32,
        );
        let at = low + (high - low) * share;
        for (purpose, filter) in PURPOSES {
            let what = format!("{name}, {purpose:?} at {at}");
            for along in [Vec3::NEG_Y, Vec3::Y, Vec3::X, Vec3::new(-0.4, -0.2, 0.7)] {
                let (mut ours, mut theirs) = (RayTally::default(), RayTally::default());
                let touch = ground.ray(purpose, at, along, 12.0, &mut ours);
                let hit = world.cast_ray_tallied(at, along, 12.0, &filter, &mut theirs);
                assert_eq!(ours, theirs, "{what}: no more work");
                assert_eq!(
                    touch.map(|t| (t.point, t.normal, t.distance, t.starts_inside, t.whose, t.velocity)),
                    hit.map(|h| (h.point, h.normal, h.distance, h.distance == 0.0, id(h.target), Vec3::ZERO)),
                    "{what}"
                );
                answered.rays += u32::from(hit.is_some());

                let ball = Shape::Sphere { radius: 0.25 };
                let touch = ground.sweep(purpose, 0.25, at, along, 6.0);
                let hit = world.cast_shape(&ball, Pose::at(at), along, 6.0, &filter);
                assert_eq!(
                    touch.map(|t| (t.point, t.normal, t.distance, t.starts_inside, t.whose)),
                    hit.map(|h| (h.point, h.normal, h.distance, h.started_overlapping, id(h.target))),
                    "{what}"
                );
                answered.sweeps += u32::from(hit.is_some());
            }
            let out = ground.push_out(purpose, 1.0, at);
            let deepest = world.penetration(&Shape::Sphere { radius: 1.0 }, Pose::at(at), &filter);
            assert_eq!(out.map(|o| (o.normal, o.depth)), deepest.map(|d| (d.normal, d.depth)), "{what}");
            answered.pushes += u32::from(out.is_some());

            let (shape, pose) = (Shape::Box { half_extents: Vec3::new(2.0, 1.0, 1.0) }, Pose::at(at));
            let met = ground.overlap::<4>(purpose, &shape, pose);
            let mut hits = [HitTarget::Static(ColliderId(0)); 4];
            let found = world.overlap(&shape, pose, &filter, &mut hits);
            assert_eq!(met.found, found.found, "{what}");
            assert!(
                met.whose().iter().copied().eq(hits[..found.written].iter().map(|&hit| id(hit))),
                "{what}"
            );
            answered.overlaps += u32::from(met.found > 0);

            let (mut ours, mut theirs) = (Vec::new(), Vec::new());
            ground.near(purpose, at - 2.0, at + 2.0, |near| match near {
                Near::Static(view) => ours.push(view.id),
                Near::Prop(prop) => panic!("no props here, but {prop:?}"),
            });
            world.statics_meeting(at - 2.0, at + 2.0, |view| {
                if filter.groups.intersects(view.memberships)
                    && !filter.exclude_colliders.intersects(view.memberships)
                {
                    theirs.push(view.id);
                }
            });
            assert_eq!(ours, theirs, "{what}");
            answered.boxes += u32::from(!ours.is_empty());
        }
        assert_eq!(ground.floor_below(at, 12.0), world.floor_below(at, 12.0), "{name} at {at}");
        assert_eq!(ground.ground_over(at, 12.0), world.ground_over(at, 12.0), "{name} at {at}");
    }
    answered
}

#[test]
fn every_purpose_meets_in_every_zone_what_it_met_by_its_own_filter() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut sets = Vec::new();
    for folder in ["content", "crates/sapphire_gameplay/baked", "tools"] {
        sets_under(&root.join(folder), &mut sets);
    }
    assert!(sets.len() >= 11, "{sets:?}");
    for path in sets {
        let answered = holds(&world_of(&path), &path.display().to_string());
        assert!(answered.rays > 100 && answered.boxes > 20, "{}: {answered:?}", path.display());
    }
}

/// And purposes tell ice, a camera's blocker and a character's apart, which no committed document has all of.
#[test]
fn terrain_ice_and_blockers_are_met_as_each_purpose_says() {
    let world = made();
    let answered = holds(&world, "the made one");
    assert!(answered.rays > 100 && answered.pushes > 20 && answered.overlaps > 20, "{answered:?}");

    let ground = Ground::on(&world);
    let under = |purpose, x, z| {
        let touch = ground.ray(purpose, Vec3::new(x, 8.0, z), Vec3::NEG_Y, 20.0, &mut RayTally::default());
        touch.map(|touch| touch.whose)
    };
    let [terrain, ice, camera, climbable] = [0, 1, 2, 4].map(|id| Some(Whose::Static(ColliderId(id))));
    for (purpose, _) in PURPOSES {
        assert_eq!(
            under(purpose, 4.0, 2.0),
            if purpose == Purpose::Raft { terrain } else { ice },
            "{purpose:?}"
        );
        let stops = if purpose == Purpose::Camera { camera } else { terrain };
        assert_eq!(under(purpose, -4.0, 2.0), stops, "{purpose:?}");
        assert_eq!(
            under(purpose, -4.0, -6.0),
            terrain,
            "{purpose:?}: a character's wall is the simulation's"
        );
        assert_eq!(under(purpose, 5.0, -6.0), climbable, "{purpose:?}");
    }
}

/// Whoever keeps an answer can tell by the revision alone that it's still good: no two sceneries share one, whichever
/// ground they're in, and a copy with the same scenery keeps it.
#[test]
fn a_revision_names_one_scenery() {
    let world = made();
    let mut ground = Ground::on(&world);
    let first = ground.scenery_revision();
    assert!(ground.has_scenery() && !Ground::default().has_scenery());
    assert_eq!(Ground::default().scenery_revision(), 0);
    let mut copy = ground.scenery_copy();
    assert_eq!(copy.scenery_revision(), first);

    ground.edit(Vec::new()).expect("nothing to do");
    let field = ground.scenery().find_map(|view| match view.geometry {
        StaticGeometryView::HeightField(field) => Some((view.id, field.clone())),
        _ => None,
    });
    let (id, field) = field.expect("its terrain");
    let raised = HeightField { height_min: 1.0, height_max: 9.0, ..field.clone() };
    ground.edit(vec![(ColliderId(1), field)]).expect_err("a box takes no heights");
    assert_eq!(ground.scenery_revision(), first, "neither changed anything");

    let floor = |ground: &Ground| ground.floor_below(Vec3::new(-9.5, 12.0, 9.5), 20.0).expect("terrain");
    let stood = floor(&ground);
    ground.edit(vec![(id, raised)]).expect("the terrain takes it");
    assert!((floor(&ground) - stood - 3.0).abs() < 1e-3);
    assert_eq!((floor(&copy), copy.scenery_revision()), (stood, first), "the copy is as it was");
    copy.stand_on(&world);
    let seen = [0, first, ground.scenery_revision(), copy.scenery_revision()];
    assert!((0..4).all(|a| (0..a).all(|b| seen[a] != seen[b])), "{seen:?}");
}
