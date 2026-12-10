//! A zone's terrain in the collision world (M6 W12b): a height field a cell after the zone's collider set, read
//! by the cooked terrain's own rules (its heights' decoding, its squares' one diagonal), and every shipped zone
//! built exactly as before.

mod support;

use sapphire_gameplay::replay::BAKED_ZONES;
use sapphire_gameplay::zone::{has_ice, terrain_colliders, zone_statics};
use sapphire_math::Vec3;
use sapphire_physics::{
    ColliderId, ColliderSet, Group, HeightField, HitTarget, PhysicsWorld, Pose, QueryFilter, StaticShape,
};
use sapphire_serialize::cooked::AlignedVec;
use sapphire_zone::Zone;
use sapphire_zone::terrain::{SQUARE_TRIANGLES, hole_words, metres};
use support::terrain;

/// The physics crate decodes a height as the cooked terrain does, bit for bit, for every value over ranges from a
/// metre to the widest a document may name.
#[test]
fn a_fields_heights_decode_as_the_cooked_terrains_every_value() {
    let heights: Vec<u16> = (0..=u16::MAX).collect();
    let ranges =
        [(-16.0, 48.0), (-16_384.0, 16_384.0), (0.0, 1.0), (-0.5, 0.25), (100.0, 100.001), (-3.7, 1e3)];
    for (min, max) in ranges {
        let field = HeightField {
            spacing: 1.0,
            columns: 256,
            rows: 256,
            height_min: min,
            height_max: max,
            heights: heights.clone().into(),
            holes: vec![0; HeightField::hole_words(256, 256)].into(),
        };
        for value in 0..=u16::MAX {
            let (i, j) = (u32::from(value) % 256, u32::from(value) / 256);
            let (physics, cooked) = (field.height(i, j), metres(value, min, max));
            assert_eq!(
                physics.to_bits(),
                cooked.to_bits(),
                "{value} over {min} to {max} m: {physics} against {cooked}"
            );
        }
    }
}

/// Every square is cut by `sapphire_zone::terrain`'s one diagonal, which the nav bake and the drawn patches share,
/// and holds its holes as a cooked cell does.
#[test]
fn a_fields_squares_are_cut_by_the_terrains_one_diagonal() {
    let cooked = terrain::cooked();
    let field = terrain::archived(&cooked);
    let side = field.side.to_native();
    for (collider, cell) in terrain_colliders(field, ColliderId(0)).zip(field.cells.iter()) {
        let StaticShape::HeightField(shape) = &collider.shape else { panic!("{:?}", collider.shape) };
        assert_eq!(HeightField::hole_words(side, side), hole_words(side));
        for j in 0..side - 1 {
            for i in 0..side - 1 {
                assert_eq!(shape.is_hole(i, j), cell.is_hole(side, i, j));
                let corner = |[di, dj]: [u32; 2]| {
                    let value = cell.heights[((j + dj) * side + i + di) as usize].to_native();
                    Vec3::new((i + di) as f32, field.metres(value), (j + dj) as f32)
                };
                match shape.square(i, j) {
                    None => assert!(cell.is_hole(side, i, j), "({i}, {j}) has no triangles only as a hole"),
                    Some(triangles) => {
                        assert_eq!(triangles, SQUARE_TRIANGLES.map(|t| t.map(corner)), "({i}, {j})")
                    }
                }
            }
        }
    }
}

/// A collider a cell, in the field's cell order, numbered on from the set's, in the world group alone, at its
/// cell's −X −Z corner; and a zone without terrain adds nothing.
#[test]
fn a_zones_terrain_is_a_collider_a_cell_after_its_sets() {
    let cooked = terrain::cooked();
    let field = terrain::archived(&cooked);
    let colliders: Vec<_> = terrain_colliders(field, ColliderId(5)).collect();
    assert_eq!(colliders.iter().map(|collider| collider.id.0).collect::<Vec<_>>(), [5, 6, 7, 8]);
    for (collider, cell) in colliders.iter().zip(field.cells.iter()) {
        let [x, z] = cell.coord();
        assert_eq!(collider.pose, Pose::at(Vec3::new(x as f32 * 16.0, 0.0, z as f32 * 16.0)));
        assert_eq!(collider.memberships, Group::World.mask(), "ground, never climbable");
        let StaticShape::HeightField(shape) = &collider.shape else { panic!("{:?}", collider.shape) };
        assert_eq!((shape.spacing, shape.columns, shape.rows), (1.0, 17, 17));
        assert_eq!((shape.height_min, shape.height_max), (terrain::RANGE[0], terrain::RANGE[1]));
        assert!(shape.heights.iter().zip(cell.heights.iter()).all(|(a, b)| *a == b.to_native()));
        assert!(shape.holes.iter().zip(cell.holes.iter()).all(|(a, b)| *a == b.to_native()));
    }
    assert!(zone_statics(None, None, &[]).expect("nothing to build").is_empty());

    // Built, the ground stands where the field says, to its 16 bits and its triangles' straight lines across a
    // square, and the hole is open.
    let world = PhysicsWorld::new(zone_statics(None, Some(field), &[]).expect("good"), 0).expect("builds");
    for (x, z) in [(2.3, 2.6), (20.4, 9.7), (30.2, 30.9), (13.5, 27.25)] {
        let floor = world.floor_below(Vec3::new(x, 60.0, z), 100.0).expect("the ground");
        assert!((floor - terrain::ground(x, z)).abs() < 1e-2, "at ({x}, {z}): {floor}");
    }
    assert_eq!(world.floor_below(Vec3::new(5.5, 60.0, 5.0), 100.0), None, "the hole");
}

/// A zone with both a collider set and terrain stands them in one world: the set's colliders as the set alone
/// builds them, then a collider a cell numbered on from the set's last, and a digest unlike either's alone. A
/// ray onto each finds the one it should, by those IDs.
#[test]
fn a_set_and_terrain_stand_together_the_terrain_numbered_after_the_set() {
    const POSTS: &str = r#"(
        type: "sapphire::colliders::ColliderDocument",
        version: 1,
        data: (
            colliders: [
                (name: "post_west", shape: Box(half_extents: (0.5, 2.0, 0.5)), position: (-10.0, 2.0, 4.0)),
                (name: "post_east", shape: Box(half_extents: (0.5, 2.0, 0.5)), position: (44.0, 2.0, 4.0)),
            ],
        ),
    )"#;
    let colliders = sapphire_colliders::ColliderDocument::from_ron(POSTS).expect("reads");
    let colliders = colliders.cook().expect("cooks").to_cooked().expect("writes");
    let set = ColliderSet::read(&colliders).expect("reads");
    let cooked = terrain::cooked();
    let field = terrain::archived(&cooked);

    let statics = zone_statics(Some(set), Some(field), &[]).expect("good");
    let alone = sapphire_physics::StaticCollider::from_cooked(set).expect("good");
    assert_eq!(statics.len(), 2 + 4);
    assert_eq!(statics[..2], alone[..], "the set's own, first");
    assert_eq!(statics.iter().map(|collider| collider.id.0).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5]);
    assert!(statics[2..].iter().all(|collider| matches!(collider.shape, StaticShape::HeightField(_))));

    let both = PhysicsWorld::new(statics, 0).expect("builds");
    let set_alone = PhysicsWorld::from_cooked(set, 0).expect("builds");
    let terrain_alone =
        PhysicsWorld::new(zone_statics(None, Some(field), &[]).expect("good"), 0).expect("builds");
    assert_ne!(both.statics_digest(), set_alone.statics_digest());
    assert_ne!(both.statics_digest(), terrain_alone.statics_digest());

    let ground = QueryFilter::new(Group::World.mask());
    let down =
        |x: f32, z: f32| both.cast_ray(Vec3::new(x, 60.0, z), Vec3::NEG_Y, 100.0, &ground).expect("a hit");
    // Cells by ascending [x, z]: [0, 0], [0, 1], [1, 0], [1, 1], so cell [1, 0] is the terrain's third.
    let hit = down(20.4, 9.7);
    assert_eq!(hit.target, HitTarget::Static(ColliderId(2 + 2)));
    assert!((hit.point.y - terrain::ground(20.4, 9.7)).abs() < 1e-2, "{}", hit.point.y);
    // A cook orders a set's colliders by name.
    let post = |name: &str| {
        let index = set.colliders.iter().position(|collider| collider.name == name).expect("in the set");
        HitTarget::Static(ColliderId(index as u32))
    };
    assert_eq!(down(44.0, 4.0).target, post("post_east"));
    assert_eq!(down(-10.0, 4.0).target, post("post_west"));
    assert_ne!(post("post_east"), post("post_west"));
}

fn aligned(bytes: &[u8]) -> AlignedVec<16> {
    let mut aligned = AlignedVec::<16>::with_capacity(bytes.len());
    aligned.extend_from_slice(bytes);
    aligned
}

/// The zones this build ships have no terrain and no ice, so each builds the very statics it did before, digest and
/// all.
#[test]
fn every_shipped_zone_builds_its_statics_as_before() {
    assert!(!BAKED_ZONES.is_empty());
    for baked in BAKED_ZONES {
        let (zone, colliders) = (aligned(baked.zone), aligned(baked.colliders));
        let simulation = &Zone::read(&zone).expect("reads").simulation;
        assert!(simulation.terrain.is_none(), "{} has no terrain", baked.stem);
        assert!(!has_ice(&simulation.water), "{} has no ice", baked.stem);
        let set = ColliderSet::read(&colliders).expect("reads");
        let before = PhysicsWorld::from_cooked(set, 0).expect("builds");
        let statics = zone_statics(Some(set), simulation.terrain.as_ref(), &simulation.water).expect("good");
        let now = PhysicsWorld::new(statics, 0).expect("builds");
        assert_eq!(now.statics_digest(), before.statics_digest(), "{}", baked.stem);
        assert_eq!(now.statics().count(), before.statics().count());
    }
}
