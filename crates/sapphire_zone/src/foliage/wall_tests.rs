//! Wall strokes (M6 G10): vines on a steep face and none on flat ground, their place in the scatter sets, their
//! IDs and the document's check.

use sapphire_math::det;
use sapphire_reflect::Versioned;

use super::tests::{cells_of, ground, grove};
use super::wall::{self, Face, FacePoint, WallBrush, WallError};
use super::*;
use crate::grid::Grid;

/// A cliff whose face is the plane x = 10 looking west (−X), from the ground to 6 m up, leaning back `lean`
/// degrees from upright; flat ground at y = 0 east and west of it. A cast meets whichever comes first.
fn cliff(lean: f32) -> impl Face {
    move |from: [f32; 3], along: [f32; 3], reach: f32| {
        let (sin, cos) = (det::sin(lean.to_radians()), det::cos(lean.to_radians()));
        // The face: points where (x − 10)·cos − y·sin = 0; its normal (−cos, sin, 0) looks west and up.
        let normal = [-cos, sin, 0.0];
        let distance = |p: [f32; 3]| (p[0] - 10.0) * cos - p[1] * sin;
        let rate = along[0] * cos - along[1] * sin;
        let face = (rate > 0.0).then(|| -distance(from) / rate).filter(|t| (0.0..=reach).contains(t));
        let face = face.map(|t| {
            let at = [from[0] + along[0] * t, from[1] + along[1] * t, from[2] + along[2] * t];
            (t, FacePoint { position: at, normal })
        });
        let floor = (along[1] < 0.0).then(|| -from[1] / along[1]).filter(|t| (0.0..=reach).contains(t));
        let floor = floor.map(|t| {
            let at = [from[0] + along[0] * t, 0.0, from[2] + along[2] * t];
            (t, FacePoint { position: at, normal: [0.0, 1.0, 0.0] })
        });
        let face = face.filter(|(_, hit)| (0.0..=6.0).contains(&hit.position[1]));
        [face, floor].into_iter().flatten().min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, hit)| hit)
    }
}

/// Across the cliff's face 3 m up, looking east at it, a vine every 1 m along 8 m.
fn across_the_face() -> WallBrush {
    WallBrush { from: [9.5, 3.0, -4.0], to: [9.5, 3.0, 4.0], toward: [1.0, 0.0, 0.0], spacing: 1.0 }
}

/// The row's proof at the zone's level: a stroke on a steep face hangs vines on it, turned out of it, one a
/// step; on flat ground, on a face too gentle, or from behind the face, none.
#[test]
fn a_stroke_on_a_steep_face_hangs_vines_and_flat_ground_none() {
    let vines = wall::paint(&cliff(10.0), &across_the_face()).expect("paints");
    let outside = |_, _, _| Some(FacePoint { position: [20_000.0, 0.0, 0.0], normal: [-1.0, 0.0, 0.0] });
    assert!(wall::paint(&outside, &across_the_face()).unwrap().is_empty());
    assert_eq!(vines.len(), 9, "one a metre, both ends included");
    for vine in &vines {
        assert!(
            (vine.position[0] - (10.0 + 3.0 * det::tan(10f32.to_radians()))).abs() < 1e-3,
            "{vine:?} on the face"
        );
        // The face looks west: −X is a quarter turn clockwise from +Z, so the yaw is three quarters.
        assert_eq!(vine.yaw, 192, "turned out of the face");
    }
    // Looking down at the ground west of the cliff: every cast meets the floor, which faces up.
    let flat =
        WallBrush { from: [0.0, 1.0, -4.0], to: [0.0, 1.0, 4.0], toward: [0.3, -1.0, 0.0], spacing: 1.0 };
    assert_eq!(wall::paint(&cliff(10.0), &flat).expect("paints"), Vec::new(), "flat ground takes none");
    assert_eq!(wall::paint(&cliff(45.0), &across_the_face()).expect("paints"), Vec::new(), "45° is a slope");
    let behind = WallBrush {
        toward: [-1.0, 0.0, 0.0],
        from: [10.5, 3.0, -4.0],
        to: [10.5, 3.0, 4.0],
        ..across_the_face()
    };
    // A face met from behind: the cast hits it, but its normal looks along the cast.
    let back = |from: [f32; 3], along: [f32; 3], _: f32| {
        let t = (10.0 - from[0]) / along[0];
        Some(FacePoint {
            position: std::array::from_fn(|i| from[i] + along[i] * t),
            normal: [-1.0, 0.0, 0.0],
        })
    };
    assert_eq!(wall::paint(&back, &behind).expect("paints"), Vec::new(), "from behind, nothing hung");
    // A ceiling (an overhang's underside) hangs none either: it has no out to turn a vine to.
    let up = WallBrush { toward: [0.0, 1.0, 0.0], ..across_the_face() };
    let ceiling = |from: [f32; 3], along: [f32; 3], _: f32| {
        let t = (5.0 - from[1]) / along[1];
        Some(FacePoint {
            position: std::array::from_fn(|i| from[i] + along[i] * t),
            normal: [0.0, -1.0, 0.0],
        })
    };
    assert_eq!(wall::paint(&ceiling, &up).expect("paints"), Vec::new(), "a ceiling, nothing hung");
    // The same brush hangs the same bytes.
    assert_eq!(wall::paint(&cliff(10.0), &across_the_face()).expect("paints"), vines);
    // A brush that can't be walked is refused.
    let refused = |brush: WallBrush| wall::paint(&cliff(10.0), &brush).unwrap_err();
    assert!(matches!(refused(WallBrush { spacing: 0.1, ..across_the_face() }), WallError::Spacing { .. }));
    assert_eq!(refused(WallBrush { toward: [0.0; 3], ..across_the_face() }), WallError::NoDirection);
    let long = WallBrush { to: [9.5, 3.0, 400.0], ..across_the_face() };
    assert!(matches!(refused(long), WallError::TooLong { .. }));
    let dense = WallBrush { to: [9.5, 3.0, 100.0], spacing: 0.25, ..across_the_face() };
    assert!(matches!(refused(dense), WallError::TooMany(_)));
}

/// The grove with a kind of its own for walls, `ivy` (the ferns' model, which no rule or grass places), and a
/// wall stroke of it on the cliff.
fn walled() -> FoliageDocument {
    let mut grove = grove();
    let fern = grove.kinds[grove.kind_index("fern").expect("ferns")].clone();
    grove.kinds.push(FoliageKind { name: "ivy".to_owned(), ..fern });
    let vines = wall::paint(&cliff(0.0), &across_the_face()).expect("paints");
    grove.walls.push(WallStroke { name: "cliff ivy".to_owned(), kind: "ivy".to_owned(), vines });
    grove.check().expect("checks");
    grove
}

/// The cook's half: each vine is in the set of the cell it hangs in, of its kind, with its own ID, after the
/// rules' plants, which it leaves as they were; and the document's text holds the stroke and reads back.
#[test]
fn a_wall_stroke_s_vines_join_their_cells_sets_and_move_nothing_else() {
    let walled = walled();
    let grove = FoliageDocument { walls: Vec::new(), ..walled.clone() };
    let grid = Grid { cell_size: 32.0 };
    let ivy = walled.kind_index("ivy").expect("ivy") as u32;
    let mut vines = Vec::new();
    for cell in cells_of(&walled, grid) {
        let before =
            scatter_set(&grove, &ground, &Surroundings::default(), grid, cell, None).expect("places");
        let after =
            scatter_set(&walled, &ground, &Surroundings::default(), grid, cell, None).expect("places");
        let ids: Vec<u64> = after.ids.iter().copied().filter(|id| !before.ids.contains(id)).collect();
        assert_eq!(after.ids.len(), before.ids.len() + ids.len(), "every plant before is still there");
        for id in ids {
            let at = after.ids.iter().position(|&other| other == id).expect("placed");
            let run = after.runs.iter().find(|run| {
                let chunks =
                    &after.chunks[run.first_chunk as usize..(run.first_chunk + run.chunk_count) as usize];
                chunks.iter().any(|chunk| (chunk.first..chunk.first + chunk.count).contains(&(at as u32)))
            });
            assert_eq!(run.map(|run| run.kind), Some(ivy));
            assert_eq!(grid.cell_of(after.instances[at].position), cell);
            vines.push((id, after.instances[at]));
        }
    }
    vines.sort_by_key(|(id, _)| *id);
    let mut expected: Vec<u64> = (0..9).map(|index| wall::vine_id("cliff ivy", index)).collect();
    expected.sort_unstable();
    assert_eq!(vines.iter().map(|(id, _)| *id).collect::<Vec<_>>(), expected, "every vine, by its ID");
    for (_, instance) in &vines {
        assert_eq!(instance.yaw_byte(), 192);
        assert!((0.84..=1.16).contains(&instance.scale()), "{}", instance.scale());
    }
    let text = sapphire_serialize::to_ron(&walled).expect("writes");
    assert!(text.contains("walls:") && text.contains("cliff ivy"), "{text}");
    assert_eq!(FoliageDocument::from_ron(&text).expect("reads"), walled);
    assert!(!sapphire_serialize::to_ron(&grove).expect("writes").contains("walls"), "no walls, no field");
    const { assert!(FoliageDocument::VERSION >= 4, "walls since 4") };
}

/// A wall stroke hangs one of the document's cover kinds that no rule or grass places, under a name no rule or
/// grass has, its vines where the zone may hold them.
#[test]
fn a_wall_stroke_is_checked_by_field() {
    let refused = |change: &dyn Fn(&mut FoliageDocument)| {
        let mut document = walled();
        change(&mut document);
        document.check().expect_err("refused").to_string()
    };
    assert!(refused(&|document| document.walls[0].kind = "moss".to_owned()).contains("walls[0].kind"));
    assert!(refused(&|document| document.walls[0].kind = "oak".to_owned()).contains("a tree"));
    // A kind a rule or grass places: the cook would make every plant of it a vine.
    let placed = refused(&|document| document.walls[0].kind = "fern".to_owned());
    assert!(placed.contains("walls[0].kind") && placed.contains("placed by rule `ferns`"), "{placed}");
    let grassed = refused(&|document| document.walls[0].kind = "clump".to_owned());
    assert!(grassed.contains("placed by grass `floor`"), "{grassed}");
    let rule = grove().rules[0].name.clone();
    assert!(refused(&|document| document.walls[0].name = rule.clone()).contains("walls[0].name"));
    let twice = |document: &mut FoliageDocument| document.walls.push(document.walls[0].clone());
    assert!(refused(&twice).contains("walls[1].name"));
    let far = |document: &mut FoliageDocument| document.walls[0].vines[3].position[0] = f32::INFINITY;
    assert!(refused(&far).contains("walls[0].vines[3].position"));
}

/// Each vine a stroke hangs is on its face, upright or leaning; a face moved half a metre either way leaves
/// every one off it, and so does one levelled (M6 G11).
#[test]
fn a_face_that_moves_leaves_its_vines_off_it() {
    for lean in [0.0, 25.0] {
        let face = cliff(lean);
        let vines = wall::paint(&face, &across_the_face()).expect("paints");
        assert!(!vines.is_empty());
        for vine in &vines {
            assert!(wall::hangs_on(&face, vine), "{vine:?} on a face leaning {lean}");
            for moved in [-0.5, 0.5] {
                let moved = |from: [f32; 3], along: [f32; 3], reach: f32| {
                    let hit = face.cast([from[0] - moved, from[1], from[2]], along, reach)?;
                    let [x, y, z] = hit.position;
                    Some(FacePoint { position: [x + moved, y, z], normal: hit.normal })
                };
                assert!(!wall::hangs_on(&moved, vine), "{vine:?} off a face moved");
            }
            let level = |_: [f32; 3], _: [f32; 3], _: f32| {
                Some(FacePoint { position: vine.position, normal: [0.1, 1.0, 0.0] })
            };
            assert!(!wall::hangs_on(&level, vine), "no slope a plant stands on is a wall");
        }
    }
}
