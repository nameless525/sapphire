//! A corridor of polygons to the corners a character walks: the funnel over its edges.
//!
//! On the XZ plane, with heights carried from the corners it turns at. Characters' clearance is the
//! bake's erosion, so the funnel can run along a polygon's edges and hold the corners exactly.

use glam::Vec3;

use crate::graph::{NavGraph, cross_xz};

/// How a corner list ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FunnelEnd {
    /// The last corner is the goal.
    Whole,
    /// The list filled first, so walk it and straighten again.
    Filled,
}

/// Writes the corners from `from` to `to` through `corridor` into `corners`, returning how many and
/// how it ended. The first is `from`, and `to` is last if it fits. Nothing here allocates.
pub fn straighten(
    graph: &NavGraph,
    corridor: &[u32],
    from: Vec3,
    to: Vec3,
    corners: &mut [Vec3],
) -> (u32, FunnelEnd) {
    let mut out = Corners { list: corners, written: 0 };
    if !out.add(from) {
        return (out.written, FunnelEnd::Filled);
    }
    let mut apex = from;
    let (mut left, mut right) = (from, from);
    let (mut left_at, mut right_at) = (0, 0);

    let mut index = 0;
    while index <= corridor.len().saturating_sub(1) {
        let (new_left, new_right) = if index + 1 < corridor.len() {
            portal(graph, corridor[index], corridor[index + 1])
        } else {
            (to, to)
        };

        // Does the right side tighten?
        if cross_xz(apex, right, new_right) <= 0.0 {
            if apex == right || cross_xz(apex, left, new_right) > 0.0 {
                right = new_right;
                right_at = index;
            } else {
                // Right crossed left, so left is a corner: start again from it.
                if !out.add(left) {
                    return (out.written, FunnelEnd::Filled);
                }
                apex = left;
                right = apex;
                right_at = left_at;
                index = left_at + 1;
                continue;
            }
        }
        // Does the left side tighten?
        if cross_xz(apex, left, new_left) >= 0.0 {
            if apex == left || cross_xz(apex, right, new_left) < 0.0 {
                left = new_left;
                left_at = index;
            } else {
                if !out.add(right) {
                    return (out.written, FunnelEnd::Filled);
                }
                apex = right;
                left = apex;
                left_at = right_at;
                index = right_at + 1;
                continue;
            }
        }
        index += 1;
    }
    if out.add(to) { (out.written, FunnelEnd::Whole) } else { (out.written, FunnelEnd::Filled) }
}

/// The edge from `from` into `into`, as (left, right) walking across it: between two ground polygons, its ends
/// stand at the ground's heights (M6 W12c), so a path's corners over terrain stand on it; elsewhere, at the
/// vertices'.
fn portal(graph: &NavGraph, from: u32, into: u32) -> (Vec3, Vec3) {
    let range = graph.corner_range(from);
    for corner in range.clone() {
        if graph.neighbour(corner) == Some(into) {
            // Reciprocal edges between two convex polygons lie on one line. Stitching may
            // have cut it into several segments, even across the polygon's first corner.
            // Keep the contiguous opening containing this edge, stopping at any wall.
            let (mut left, mut right) = graph.edge(from, corner);
            for next in corner + 1..range.end {
                if graph.neighbour(next) != Some(into) {
                    break;
                }
                right = graph.edge(from, next).1;
            }
            if corner == range.start {
                for prev in (corner + 1..range.end).rev() {
                    if graph.neighbour(prev) != Some(into) {
                        break;
                    }
                    left = graph.edge(from, prev).0;
                }
            }
            if graph.is_ground(into) {
                return (graph.onto_ground(from, left), graph.onto_ground(from, right));
            }
            return (left, right);
        }
    }
    // A corridor is a search's, and a search only crosses edges that exist.
    unreachable!("polygons {from} and {into} share no edge")
}

struct Corners<'a> {
    list: &'a mut [Vec3],
    written: u32,
}

impl Corners<'_> {
    /// Adds a corner unless it's the one before it. False if the list is full.
    fn add(&mut self, corner: Vec3) -> bool {
        if self.written > 0 {
            let previous = &mut self.list[self.written as usize - 1];
            // A step at the goal can put the turn and the destination at the same XZ.
            // Keep the arriving height, but never replace the caller's starting point.
            if *previous == corner {
                return true;
            }
            if self.written > 1 && previous.x == corner.x && previous.z == corner.z {
                *previous = corner;
                return true;
            }
        }
        let Some(slot) = self.list.get_mut(self.written as usize) else { return false };
        *slot = corner;
        self.written += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::tests::{graph, scaled_squares, squares};
    use crate::graph::{Location, Reach};
    use crate::search::{PathSearch, RouteEnd};

    fn route(bytes: &sapphire_serialize::cooked::AlignedVec, from: (f32, f32), to: (f32, f32)) -> Vec<Vec3> {
        let graph = graph(bytes);
        let mut search = PathSearch::new(&graph, 1024);
        let mut corridor = [0; 128];
        let at = |(x, z): (f32, f32)| -> Location {
            graph.locate(Vec3::new(x, 0.0, z), Reach::CHARACTER).expect("on the mesh")
        };
        let (from, to) = (at(from), at(to));
        let found = search.find(&graph, from, to, &mut corridor);
        assert_eq!(found.end, RouteEnd::Reached);
        let mut corners = [Vec3::ZERO; 32];
        let (count, end) = straighten(
            &graph,
            &corridor[..found.polygons as usize],
            from.position,
            to.position,
            &mut corners,
        );
        assert_eq!(end, FunnelEnd::Whole);
        corners[..count as usize].to_vec()
    }

    #[test]
    fn a_split_portal_is_one_opening_even_across_the_first_corner() {
        let mut mesh = crate::graph::tests::square_mesh(2, 1, &[], 1.0);
        for point in &mut mesh.vertices {
            point[2] *= 2;
        }
        mesh.vertices.push([1, 0, 1]);
        let wall = sapphire_navmesh::NO_NEIGHBOUR;
        mesh.corners = vec![0, 3, 4, 6, 1, 1, 6, 4, 5, 2];
        mesh.neighbours = vec![wall, wall, 1, 1, wall, 0, 0, wall, wall, wall];
        mesh.polygon_starts = vec![0, 5, 10];
        for _ in 0..5 {
            let bytes = mesh.to_cooked().expect("write");
            for z in [0.25, 1.75] {
                assert_eq!(
                    route(&bytes, (0.5, z), (1.5, z)),
                    [Vec3::new(0.5, 0.0, z), Vec3::new(1.5, 0.0, z)]
                );
            }
            mesh.corners[..5].rotate_left(1);
            mesh.neighbours[..5].rotate_left(1);
        }
    }

    #[test]
    fn a_turn_at_the_destination_on_a_step_uses_the_arrival_height() {
        let mut mesh = crate::graph::tests::square_mesh(2, 1, &[], 1.0);
        mesh.cell_height = 0.2;
        for id in &mut mesh.corners[4..] {
            let mut vertex = mesh.vertices[*id as usize];
            vertex[1] = 1;
            *id = mesh.vertices.len() as u32;
            mesh.vertices.push(vertex);
        }
        let graph = graph(&mesh.to_cooked().expect("write"));
        let start = Vec3::new(1.5, 0.2, 0.5);
        let mut out = [Vec3::ZERO; 2];
        assert_eq!(straighten(&graph, &[1, 0], start, Vec3::X, &mut out), (2, FunnelEnd::Whole));
        assert_eq!(out, [start, Vec3::X]);
    }

    #[test]
    fn a_wide_turning_funnel_keeps_the_wall_corners() {
        let scale = 1e38_f32;
        let bytes = scaled_squares(3, 3, &[(0, 1), (1, 1)], scale);
        let from = (0.5 * scale, 0.5 * scale);
        let to = (0.5 * scale, 2.5 * scale);
        assert_eq!(
            route(&bytes, from, to),
            [
                Vec3::new(from.0, 0.0, from.1),
                Vec3::new(2.0 * scale, 0.0, scale),
                Vec3::new(2.0 * scale, 0.0, 2.0 * scale),
                Vec3::new(to.0, 0.0, to.1),
            ]
        );
    }

    /// A rising ground's heights.
    struct Rising;

    impl crate::GroundHeights for Rising {
        fn height_at(&self, x: f32, _: f32) -> Option<f32> {
            Some(10.0 + x)
        }
    }

    /// Over ground polygons the corners stand at the ground's heights, not the vertices' (M6 W12c).
    #[test]
    fn a_paths_corners_over_the_ground_stand_on_it() {
        let mut mesh = crate::graph::tests::square_mesh(5, 3, &[(0, 1), (1, 1), (2, 1), (3, 1)], 1.0);
        for polygon in 0..mesh.polygon_count() {
            mesh.set_ground(polygon, true);
        }
        let bytes = mesh.to_cooked().expect("it writes");
        let graph = graph(&bytes).with_ground_heights(std::sync::Arc::new(Rising));
        let mut search = PathSearch::new(&graph, 1024);
        let mut corridor = [0; 128];
        let at = |x: f32, z: f32| graph.locate(Vec3::new(x, 10.5, z), Reach::CHARACTER).expect("on the mesh");
        let (from, to) = (at(0.5, 0.5), at(0.5, 2.5));
        let found = search.find(&graph, from, to, &mut corridor);
        let mut corners = [Vec3::ZERO; 32];
        let (count, end) = straighten(
            &graph,
            &corridor[..found.polygons as usize],
            from.position,
            to.position,
            &mut corners,
        );
        assert_eq!(end, FunnelEnd::Whole);
        assert_eq!(
            corners[..count as usize],
            [
                Vec3::new(0.5, 10.5, 0.5),
                Vec3::new(4.0, 14.0, 1.0),
                Vec3::new(4.0, 14.0, 2.0),
                Vec3::new(0.5, 10.5, 2.5)
            ]
        );
    }

    #[test]
    fn nothing_in_the_way_is_a_straight_line() {
        let bytes = squares(8, 8, &[]);
        let corners = route(&bytes, (0.5, 0.5), (7.5, 6.5));
        assert_eq!(corners, [Vec3::new(0.5, 0.0, 0.5), Vec3::new(7.5, 0.0, 6.5)]);
    }

    #[test]
    fn a_wall_turns_the_path_at_its_end_and_nowhere_else() {
        // A wall along z = 1..2 from x = 0 to x = 4, whichever side of it the funnel turns.
        let bytes = squares(5, 3, &[(0, 1), (1, 1), (2, 1), (3, 1)]);
        let corners = route(&bytes, (0.5, 0.5), (0.5, 2.5));
        assert_eq!(
            corners,
            [
                Vec3::new(0.5, 0.0, 0.5),
                Vec3::new(4.0, 0.0, 1.0),
                Vec3::new(4.0, 0.0, 2.0),
                Vec3::new(0.5, 0.0, 2.5)
            ],
        );
    }

    #[test]
    fn a_turn_the_other_way_is_the_same_turn() {
        let bytes = squares(5, 3, &[(0, 1), (1, 1), (2, 1), (3, 1)]);
        let mut corners = route(&bytes, (0.5, 2.5), (0.5, 0.5));
        corners.reverse();
        assert_eq!(corners, route(&bytes, (0.5, 0.5), (0.5, 2.5)));
    }

    #[test]
    fn one_polygon_is_its_two_ends() {
        let bytes = squares(2, 2, &[]);
        let corners = route(&bytes, (0.2, 0.2), (0.8, 0.7));
        assert_eq!(corners, [Vec3::new(0.2, 0.0, 0.2), Vec3::new(0.8, 0.0, 0.7)]);
    }

    #[test]
    fn a_short_list_says_it_filled_and_starts_at_the_start() {
        let bytes = squares(5, 3, &[(0, 1), (1, 1), (2, 1), (3, 1)]);
        let graph = graph(&bytes);
        let mut search = PathSearch::new(&graph, 1024);
        let mut corridor = [0; 32];
        let at = |x, z| graph.locate(Vec3::new(x, 0.0, z), Reach::CHARACTER).expect("on the mesh");
        let (from, to) = (at(0.5, 0.5), at(0.5, 2.5));
        let found = search.find(&graph, from, to, &mut corridor);
        let mut corners = [Vec3::ZERO; 2];
        let (count, end) = straighten(
            &graph,
            &corridor[..found.polygons as usize],
            from.position,
            to.position,
            &mut corners,
        );
        assert_eq!(end, FunnelEnd::Filled);
        assert_eq!(count, 2);
        assert_eq!(corners, [Vec3::new(0.5, 0.0, 0.5), Vec3::new(4.0, 0.0, 1.0)]);
    }
}
