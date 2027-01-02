//! What the view of holds draws, and that nobody stands otherwise for it.

use sapphire_core::debug_draw::{Color, Shape as Draw};
use sapphire_physics::{ColliderId, Group as Layer, PhysicsWorld, Shape, StaticCollider, StaticShape};

use super::*;
use crate::hold_views::{Mark, groups, palette, wanted};
use crate::scene::joined::{HoldKeeper, WantedHold, Wish};

/// What was drawn of a frame.
#[derive(Default)]
struct Sketch {
    shapes: Vec<(Draw, Color)>,
    labels: Vec<String>,
}

impl Sketch {
    fn put(&mut self, mark: Mark<'_>) {
        match mark {
            Mark::Shape(shape, style) => self.shapes.push((shape, style.color)),
            Mark::Label(_, _, text) => self.labels.push(text.to_string()),
        }
    }

    fn of(stage: &Stage) -> Self {
        let mut sketch = Self::default();
        groups(&stage.scene, &mut |mark| sketch.put(mark));
        sketch
    }

    fn lines(&self, color: Color) -> Vec<[Vec3; 2]> {
        let line = |(shape, drawn): &(Draw, Color)| match *shape {
            Draw::Line { from, to } if *drawn == color => Some([from, to]),
            _ => None,
        };
        self.shapes.iter().filter_map(line).collect()
    }
}

/// A handshake comes, is held and goes, and each has its colour. What's drawn lies between the two hands as they're drawn.
#[test]
fn a_contact_has_the_colour_of_how_it_stands() {
    let mut stage = Stage::pairs(SWAYS, 1);
    stage.frames(3, 1.0);
    assert!(Sketch::of(&stage).shapes.is_empty());
    let hold = stage.shake(0, 1);
    let mut colors = Vec::new();
    for frame in 0..130 {
        if frame == 70 {
            stage.scene.let_go(hold);
        }
        stage.frame(1.0);
        let sketch = Sketch::of(&stage);
        let all = [palette::COMES, palette::MET, palette::OPEN, palette::GOES];
        let lines =
            all.iter().flat_map(|&color| sketch.lines(color).into_iter().map(move |line| (color, line)));
        for (color, [from, to]) in lines {
            assert!((from.distance(to) - stage.hands(0, 1)).abs() < 1e-4, "frame {frame}");
            colors.push(color);
        }
        if frame == 60 {
            assert_eq!(sketch.labels.len(), 3, "{:?}", sketch.labels);
            assert_eq!(sketch.labels[1], "2 people, 1 holds, 0 pushed, 0 around");
            assert!(sketch.labels[2].starts_with("1 solves, "), "{:?}", sketch.labels);
        }
    }
    colors.dedup();
    assert_eq!(colors, [palette::COMES, palette::MET, palette::GOES]);
}

/// The wall behind somebody is drawn as their group was told it.
#[test]
fn what_people_keep_out_of_is_drawn() {
    let mut stage = Stage::shaking(SWAYS);
    let half = Vec3::new(3.0, 1.5, 0.6);
    let wall = StaticCollider {
        id: ColliderId(0),
        shape: StaticShape::Convex(Shape::Box { half_extents: half }),
        pose: sapphire_physics::Pose::at(Vec3::new(0.0, 1.5, -1.0)),
        memberships: Layer::World.mask(),
    };
    stage.scene.stand_on(&PhysicsWorld::new(vec![wall], 0).expect("a world"));
    stage.frame(1.0);
    let Sketch { shapes, .. } = Sketch::of(&stage);
    let boxes = shapes.iter().filter(|(shape, color)| {
        matches!(shape, Draw::OrientedBox { half_extents, .. } if *half_extents == half)
            && *color == palette::AROUND
    });
    assert_eq!(boxes.count(), 1, "{shapes:?}");
}

/// A hold that somebody wants is drawn with what came of it, also if there's no group.
#[test]
fn a_wanted_hold_says_what_came_of_it() {
    let mut stage = Stage::pairs(SWAYS, 1);
    stage.frames(3, 1.0);
    let who = [0, 1].map(|who| stage.people[who].entity);
    let mut keeper = HoldKeeper::new(Source::Authored);
    for (hold, color, label) in [
        (HANDSHAKE, palette::ON, "handshake: on"),
        (Name::new("wave"), palette::NEVER, "wave: never, NoSuchHold"),
    ] {
        let wish = keeper.follow(&[WantedHold { hold, who: &who, number: 0 }], &mut stage.scene)[0];
        let mut sketch = Sketch::default();
        wanted(&stage.scene, (hold, &who, wish), &mut |mark| sketch.put(mark));
        let [[from, to]] = sketch.lines(color)[..] else { panic!("a line, not {:?}", sketch.shapes) };
        assert!((from.distance(to) - APART).abs() < 1e-3 && from.y > 1.5);
        assert_eq!(sketch.labels, [label]);
    }
    let mut sketch = Sketch::default();
    wanted(&stage.scene, (HANDSHAKE, &who, Wish::Waits(NotNow::NoRoom)), &mut |mark| sketch.put(mark));
    assert_eq!(sketch.lines(palette::WAITS).len(), 1);
}

/// With the view everybody is drawn to the same bits, struck ones too, and it takes nothing from the heap.
#[test]
fn nobody_stands_otherwise_for_being_looked_at() {
    let [mut seen, mut unseen] = [(); 2].map(|()| Stage::shaking(SWAYS));
    for frame in 0..90 {
        for stage in [&mut seen, &mut unseen] {
            if frame == 20 {
                let blow = Blow { velocity: Vec3::X * 5.0, spin: Vec3::ZERO };
                assert!(stage.scene.hit(stage.people[0].entity, blow));
            }
            stage.frame(1.0);
        }
        let (mut marks, scene) = (0, &seen.scene);
        let ((), heap) = sapphire_core::alloc::count_in_scope(|| groups(scene, &mut |_| marks += 1));
        assert!(marks > 0 && heap.allocations == 0, "frame {frame}");
        for who in 0..2 {
            assert_eq!(seen.drawn(who), unseen.drawn(who), "frame {frame}");
        }
        assert_eq!(seen.scene.hold_counts(), unseen.scene.hold_counts());
    }
}
