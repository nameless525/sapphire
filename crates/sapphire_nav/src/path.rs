//! What a brain calls: a path kept from tick to tick, and the budget all of a tick's searches share.
//!
//! ```text
//! navigation.begin_tick();                               // once, ahead of the tick's first follow
//! for each actor, in ID order {
//!     match navigation.follow(&mut path, position, target) {
//!         Steer::Walk(direction) => stick = direction,   // a unit vector on the ground
//!         Steer::Arrived => stick = zero,
//!         Steer::NoPath => steer some other way,         // off the mesh, or no search has come yet
//!     }
//! }
//! ```
//!
//! A brain asks [`Navigation::way`] instead, which says when there's nothing to follow: the same, and
//! [`Way::Straight`] while the line to where it's going is clear, with no route kept and no search.
//!
//! That's all a brain knows of navigation. **What keeps it cheap** is that most ticks search nothing:
//! a [`Path`] holds a corridor of polygons and the corners through it, and `follow` searches again only
//! when the corridor has stopped being any use (see [`Path::wants_search`]). Everything else is finding
//! which polygon the character's on, in a corridor it knows, and walking the next corner.
//!
//! **The budget** is [`NODES_PER_TICK`] polygons expanded, across all actors, in the order they ask, which
//! is actor order. A search too long for the tick holds the pool until it finishes. The oldest
//! deferred path gets first use of a fresh tick once the pool is free. A reservation lapses if
//! nobody claims it that tick, so a despawn or change of mind never strands another character.
//!
//! **Keeping characters apart** isn't here: `sapphire_gameplay`'s `crowd` does that, where it has every
//! actor's place to hand.

use glam::Vec3;
use sapphire_navmesh::ArchivedNavMesh;

use crate::funnel::{FunnelEnd, straighten};
use crate::graph::{Location, NavGraph, Reach};
use crate::search::{PathSearch, RouteEnd};

/// How many polygons all of a tick's searches may expand: the plan's budget, about 60 µs of a 16.7 ms
/// step at the 58 ns a node P0 measured on an M5.
pub const NODES_PER_TICK: u32 = 1024;

/// Under this many nodes left in a tick, a path waits for the next: the shortest crossing of an arena
/// takes about 50, and a search that can't get anywhere is nodes spent on nothing.
const MIN_SEARCH_NODES: u32 = 64;

/// Polygons a path remembers. A route longer than this is walked this far and searched again.
pub const CORRIDOR_POLYGONS: usize = 256;

/// Corners a path remembers ahead of it. When they run out it straightens again.
pub const PATH_CORNERS: usize = 16;

/// How far a target must move, in metres, before a path searches for it again. At a run of 4 m/s that's
/// every 15 ticks at most.
const REPATH_DISTANCE: f32 = 1.0;

/// How far a target must move, in metres, before a path bends its last leg to it: no search, only the
/// funnel again.
const REGOAL_DISTANCE: f32 = 0.25;

/// How near a corner counts as reached, in metres: a run covers about 0.07 m a tick.
const CORNER_RADIUS: f32 = 0.2;

/// What a character should do this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Steer {
    /// Walk this way: a unit vector on the XZ plane.
    Walk(Vec3),
    /// It's where it was going, or as near as there's any way to get.
    Arrived,
    /// It isn't on the mesh, or it has asked for a search that hasn't had its turn yet.
    NoPath,
}

/// What a character should do this tick, by [`Navigation::way`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    /// Head straight for it. The line's clear ([`NavGraph::walks_straight`]), or the mesh can't say:
    /// the character or its target isn't on it.
    Straight,
    /// The line is blocked and the route is pending. Hold position and keep the target.
    Waiting,
    /// There's a way round: walk this way, a unit vector on the XZ plane.
    Along(Vec3),
    /// It's as near as there's any way to get, and the line is no use.
    Arrived,
}

/// What a [`Path`] came to at its last search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Searched {
    /// It hasn't had one, or what it had no longer holds: it wants one.
    Never,
    Ended(RouteEnd),
}

/// One character's way to somewhere, carried from tick to tick. A fixed size, so holding one allocates
/// nothing however it's stored, and the same for any route.
#[derive(Clone, Debug)]
pub struct Path {
    corridor: [u32; CORRIDOR_POLYGONS],
    corridor_len: u32,
    truncated: bool,
    /// Which of `corridor` the character's on.
    at: u32,
    corners: [Vec3; PATH_CORNERS],
    corner_count: u32,
    /// The corner it's walking to.
    next_corner: u32,
    /// Whether the corners end at the goal, or there's more of the corridor past them.
    whole: bool,
    /// Where it's going, on the mesh, as the corners stand.
    goal: Vec3,
    /// Where its target was at its last search.
    searched_for: Vec3,
    searched: Searched,
    /// Nonzero while waiting for the shared search pool.
    ticket: u64,
}

impl Default for Path {
    fn default() -> Self {
        Self {
            corridor: [0; CORRIDOR_POLYGONS],
            corridor_len: 0,
            truncated: false,
            at: 0,
            corners: [Vec3::ZERO; PATH_CORNERS],
            corner_count: 0,
            next_corner: 0,
            whole: false,
            goal: Vec3::ZERO,
            searched_for: Vec3::ZERO,
            searched: Searched::Never,
            ticket: 0,
        }
    }
}

impl Path {
    /// A path with no route yet, which wants a search at its first [`Navigation::follow`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets the route: a new target, say, for which the old one is no use. Its next
    /// [`Navigation::follow`] searches.
    pub fn clear(&mut self) {
        self.searched = Searched::Never;
        self.ticket = 0;
        self.corridor_len = 0;
        self.truncated = false;
        self.at = 0;
        self.corner_count = 0;
        self.next_corner = 0;
    }

    /// The polygons of its route, from where it is on.
    #[must_use]
    pub fn corridor(&self) -> &[u32] {
        &self.corridor[self.at as usize..self.corridor_len as usize]
    }

    /// The corners ahead of it, the next first.
    #[must_use]
    pub fn corners(&self) -> &[Vec3] {
        &self.corners[self.next_corner as usize..self.corner_count as usize]
    }

    /// How its last search ended, if it has had one that still holds.
    #[must_use]
    pub fn route_end(&self) -> Option<RouteEnd> {
        match self.searched {
            Searched::Never => None,
            Searched::Ended(end) => Some(end),
        }
    }

    /// Whether it needs a search, for a target at `to` on polygon `to_polygon`:
    ///
    /// - It has no route, or the character has left its corridor.
    /// - The target has gone more than a metre from where it was searched for, off the polygon the route
    ///   ends on.
    /// - It has reached the last polygon of a truncated route, or of a route to an old goal.
    ///
    /// A route that found no way doesn't ask again until the target moves, or every tick would search
    /// the whole of an island for nothing. [`Navigation::follow`] also asks again once the target is
    /// somewhere there is a way to, which takes the graph to say, and once the character is within reach of
    /// the end of such a route, short of its last polygon.
    #[must_use]
    pub fn wants_search(&self, to: Vec3, to_polygon: Option<u32>) -> bool {
        self.needs_search(to, to_polygon, false)
    }

    fn needs_search(&self, to: Vec3, to_polygon: Option<u32>, legacy: bool) -> bool {
        let Searched::Ended(end) = self.searched else {
            return true;
        };
        let moved = to_polygon.is_some() && self.searched_for.distance(to) > REPATH_DISTANCE;
        let last = self.corridor_len.saturating_sub(1);
        let changed = to_polygon.is_some_and(|goal| goal != self.corridor[last as usize]);
        if moved && changed {
            return true;
        }
        if legacy {
            return match end {
                RouteEnd::Reached => self.corridor_len as usize == CORRIDOR_POLYGONS && self.at == last,
                RouteEnd::Unreachable => false,
                RouteEnd::OutOfNodes => self.at > 0 || self.corridor_len <= 1,
            };
        }
        end == RouteEnd::OutOfNodes
            || self.at == last && (self.truncated || end == RouteEnd::Reached && changed)
    }

    /// Whether its route is no more use to a character at `here`, with its target at `goal`:
    ///
    /// - Its last search found no way, and there is one now: the target has stepped off a ledge, say, which
    ///   needn't take it a metre.
    /// - It has come to the end of a truncated route, or of a route to an old goal, without quite reaching the
    ///   last polygon. The end can be just over the edge, and that near counts as there.
    fn outdated(&self, graph: &NavGraph, here: Location, goal: Location) -> bool {
        let Searched::Ended(end) = self.searched else {
            return false;
        };
        if end == RouteEnd::Unreachable && graph.joined(here.polygon, goal.polygon) {
            return true;
        }
        let changed = Some(&goal.polygon) != self.corridor().last();
        (self.truncated || end == RouteEnd::Reached && changed)
            && walk_toward(here.position, self.goal).is_none()
            && (self.goal.y - here.position.y).abs() <= Reach::CHARACTER.vertical
    }

    /// Feeds what it holds to `write`, every field that decides what it does next, in a fixed order, for a
    /// state checksum to read. Only the slots in use: what's past them means nothing.
    pub fn write_state(&self, write: &mut impl FnMut(&[u8])) {
        for count in [self.corridor_len, self.at, self.corner_count, self.next_corner] {
            write(&count.to_le_bytes());
        }
        for polygon in &self.corridor[..self.corridor_len as usize] {
            write(&polygon.to_le_bytes());
        }
        let mut point = |point: Vec3| {
            for value in point.to_array() {
                write(&value.to_bits().to_le_bytes());
            }
        };
        for corner in &self.corners[..self.corner_count as usize] {
            point(*corner);
        }
        point(self.goal);
        point(self.searched_for);
        let searched: u8 = match self.searched {
            Searched::Never => 0,
            Searched::Ended(RouteEnd::Reached) => 1,
            Searched::Ended(RouteEnd::Unreachable) => 2,
            Searched::Ended(RouteEnd::OutOfNodes) => 3,
        };
        let flags =
            u8::from(self.whole) | (u8::from(self.truncated) << 1) | (u8::from(self.ticket != 0) << 2);
        write(&[searched, flags]);
        if self.ticket != 0 {
            write(&self.ticket.to_le_bytes());
        }
    }

    /// Straightens what's left of the corridor from where the character is.
    fn straighten(&mut self, graph: &NavGraph, from: Vec3) {
        let corridor = &self.corridor[self.at as usize..self.corridor_len as usize];
        let (count, end) = straighten(graph, corridor, from, self.goal, &mut self.corners);
        self.corner_count = count;
        // The first corner is where it stands.
        self.next_corner = u32::from(count > 1);
        self.whole = end == FunnelEnd::Whole;
    }
}

/// What a tick's paths cost, since the last [`Navigation::take_stats`], for the stat counters (R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NavStats {
    pub searches: u32,
    pub expanded: u64,
    pub out_of_nodes: u32,
    /// Times a path waited for the budget or the shared pool.
    pub deferred: u32,
    /// The most nodes any one tick spent: never past [`NODES_PER_TICK`].
    pub worst_tick: u32,
}

/// One in-flight search. The endpoints and expansion count uniquely determine the frontier
/// on this graph, so the checksum needn't scan every node of a long search each tick.
#[derive(Clone, Copy, Debug)]
struct Pending {
    ticket: u64,
    from: Location,
    to: Location,
    expanded: u64,
}

#[derive(Clone, Debug, Default)]
struct Queue {
    last: u64,
    turn: u64,
    oldest: u64,
    pending: Option<Pending>,
}

impl Queue {
    fn ticket(&mut self, path: &mut Path) -> u64 {
        if path.ticket == 0 {
            self.last += 1;
            path.ticket = self.last;
        }
        path.ticket
    }

    fn defer(&mut self, path: &mut Path) {
        let ticket = self.ticket(path);
        if self.oldest == 0 || self.oldest > ticket {
            self.oldest = ticket;
        }
    }
}

/// A zone's graph, the pool its searches share and what's left of this tick's budget. Built once at
/// load, and it allocates nothing after that.
#[derive(Clone, Debug)]
pub struct Navigation {
    graph: NavGraph,
    search: PathSearch,
    queue: Queue,
    legacy_routing: bool,
    budget: u32,
    left: u32,
    stats: NavStats,
}

impl Navigation {
    /// From a checked mesh ([`NavMesh::read`](sapphire_navmesh::NavMesh::read)), with the plan's budget.
    #[must_use]
    pub fn new(mesh: &ArchivedNavMesh) -> Self {
        Self::with_budget(mesh, NODES_PER_TICK)
    }

    /// With another budget. Whatever's chosen is part of what a replay depends on.
    #[must_use]
    pub fn with_budget(mesh: &ArchivedNavMesh, budget: u32) -> Self {
        let graph = NavGraph::new(mesh);
        let search = PathSearch::new(&graph, budget);
        Self {
            graph,
            search,
            queue: Queue::default(),
            legacy_routing: false,
            budget,
            left: budget,
            stats: NavStats::default(),
        }
    }

    /// Its ground polygons reading their heights from `heights` ([`NavGraph::with_ground_heights`]): what a stage
    /// hands in with a terrain zone's field (M6 W12c).
    #[must_use]
    pub fn with_ground_heights(mut self, heights: std::sync::Arc<dyn crate::GroundHeights>) -> Self {
        self.reset_searches();
        self.graph = self.graph.with_ground_heights(heights);
        self
    }

    #[must_use]
    pub fn graph(&self) -> &NavGraph {
        &self.graph
    }

    /// What paths have cost since the last call.
    pub fn take_stats(&mut self) -> NavStats {
        std::mem::take(&mut self.stats)
    }

    /// Refills the budget. Once a tick, ahead of that tick's first [`Self::follow`].
    pub fn begin_tick(&mut self) {
        self.legacy_routing = false;
        self.left = self.budget;
        let queue = &mut self.queue;
        if queue.turn != 0 {
            // The reserved path didn't ask last tick.
            queue.pending = None;
        }
        queue.turn = queue.pending.map_or(queue.oldest, |work| work.ticket);
        queue.oldest = 0;
    }

    /// Discard queued work when all actors' paths are reset, e.g. on leaving the zone.
    pub fn reset_searches(&mut self) {
        self.queue = Queue::default();
        self.legacy_routing = false;
    }

    /// For replay playback before finite portal tests and queued searches. A path
    /// denied a search kept walking its old route, or headed straight for the goal.
    /// Call after [`Self::begin_tick`]. New ticks and zone resets restore current rules.
    pub fn use_legacy_lines(&mut self) {
        self.legacy_routing = true;
    }

    /// The queue and resumable search at a tick boundary. A tick without contention or
    /// unfinished work since load keeps the original replay representation.
    pub fn write_state(&self, write: &mut impl FnMut(&[u8])) {
        let queue = &self.queue;
        if queue.last == 0 {
            return;
        }
        for value in [queue.last, queue.turn, queue.oldest] {
            write(&value.to_le_bytes());
        }
        write(&[u8::from(queue.pending.is_some())]);
        if let Some(work) = queue.pending {
            write(&work.ticket.to_le_bytes());
            write(&work.expanded.to_le_bytes());
            for location in [work.from, work.to] {
                write(&location.polygon.to_le_bytes());
                for value in location.position.to_array() {
                    write(&value.to_le_bytes());
                }
            }
        }
    }

    /// Whether a character at `position` could walk straight to `target`, for a brain that wonders
    /// whether it can see someone. `None` if either isn't on the mesh, so the mesh can't say.
    #[must_use]
    pub fn line(&self, position: Vec3, target: Vec3) -> Option<bool> {
        let here = self.graph.locate(position, Reach::CHARACTER)?;
        let there = self.graph.locate(target, Reach::CHARACTER)?;
        Some(self.graph.line_between(here, there, self.legacy_routing))
    }

    /// Which way a character at `position` should go to get to `target`: straight there while the line's
    /// clear, forgetting any route, and otherwise as [`Self::follow`] says. Call it in actor order, as
    /// that says.
    ///
    /// Round a corner it straightens its route from where it stands each tick, rather than only as it
    /// crosses a polygon, as [`Self::follow`] does. Whoever's walking this is being leaned on by a crowd,
    /// and two pushed either side of one corner would hold each other off it for ever, the one who's past
    /// it still going back for it.
    pub fn way(&mut self, path: &mut Path, position: Vec3, target: Vec3) -> Way {
        let Some(here) = self.graph.locate(position, Reach::CHARACTER) else {
            return Way::Straight;
        };
        let goal = self.graph.locate(target, Reach::CHARACTER);
        if goal.is_some_and(|goal| self.graph.line_between(here, goal, self.legacy_routing)) {
            path.clear();
            return Way::Straight;
        }
        match self.follow_from(path, here, goal, target, true) {
            Steer::Walk(direction) => Way::Along(direction),
            Steer::Arrived => Way::Arrived,
            Steer::NoPath if goal.is_some() && !self.legacy_routing => Way::Waiting,
            Steer::NoPath => Way::Straight,
        }
    }

    /// Which way a character at `position` should walk to get to `target`, keeping `path` up to date, and
    /// searching if it needs to and the tick has the nodes. Call it in actor order: who gets the budget
    /// is part of what a replay checks.
    pub fn follow(&mut self, path: &mut Path, position: Vec3, target: Vec3) -> Steer {
        let Some(here) = self.graph.locate(position, Reach::CHARACTER) else {
            return Steer::NoPath;
        };
        let goal = self.graph.locate(target, Reach::CHARACTER);
        self.follow_from(path, here, goal, target, false)
    }

    /// [`Self::follow`], from where it's found the character and its target. `afresh` straightens its route
    /// from there this tick, whether or not it has moved on.
    fn follow_from(
        &mut self,
        path: &mut Path,
        here: Location,
        goal: Option<Location>,
        target: Vec3,
        afresh: bool,
    ) -> Steer {
        // Where it's got to along its corridor.
        let mut moved_on = false;
        let on_route = path.searched != Searched::Never && {
            let ahead = &path.corridor[path.at as usize..path.corridor_len as usize];
            match ahead.iter().position(|&polygon| polygon == here.polygon) {
                Some(offset) => {
                    moved_on = offset > 0;
                    path.at += offset as u32;
                    true
                }
                None => false,
            }
        };
        if !on_route && path.searched != Searched::Never {
            path.clear();
        }

        let wants = path.needs_search(target, goal.map(|goal| goal.polygon), self.legacy_routing)
            || !self.legacy_routing && goal.is_some_and(|goal| path.outdated(&self.graph, here, goal));
        if wants && let Some(goal) = goal {
            if self.search_for(path, here, goal, target) {
                moved_on = false;
            } else if !self.legacy_routing {
                return Steer::NoPath;
            }
        } else if let (Some(goal), true) = (goal, path.route_end() == Some(RouteEnd::Reached))
            && goal.polygon == path.corridor[path.corridor_len as usize - 1]
            && path.goal.distance(goal.position) > REGOAL_DISTANCE
        {
            path.goal = goal.position;
            moved_on = true;
        }
        if path.searched == Searched::Never {
            return Steer::NoPath;
        }
        if moved_on || afresh {
            path.straighten(&self.graph, here.position);
        }

        // Past the corners it has come to, straightening again if they run out, at most once a tick.
        let mut refilled = false;
        loop {
            while path.next_corner < path.corner_count {
                let corner = path.corners[path.next_corner as usize];
                if let Some(direction) = walk_toward(here.position, corner) {
                    return Steer::Walk(direction);
                }
                path.next_corner += 1;
            }
            if path.whole || refilled {
                return Steer::Arrived;
            }
            path.straighten(&self.graph, here.position);
            refilled = true;
        }
    }

    fn search_for(&mut self, path: &mut Path, here: Location, goal: Location, target: Vec3) -> bool {
        let queue = &mut self.queue;
        if self.left == 0
            || self.left < MIN_SEARCH_NODES.min(self.budget)
            || (queue.turn != 0 && queue.turn != path.ticket)
        {
            self.stats.deferred += 1;
            if !self.legacy_routing {
                queue.defer(path);
            }
            return false;
        }
        queue.turn = 0;
        let mut work = if let Some(work) = queue.pending.take() {
            if work.from.polygon != here.polygon || work.to.polygon != goal.polygon {
                // Displaced, or chasing a different polygon. Rejoin at the back so a
                // continually moving target can't starve the rest of the queue.
                path.clear();
                queue.defer(path);
                self.stats.deferred += 1;
                return false;
            }
            work
        } else {
            self.search.start(here, goal);
            self.stats.searches += 1;
            Pending { ticket: path.ticket, from: here, to: goal, expanded: 0 }
        };
        let (end, expanded) = self.search.advance(&self.graph, work.to, self.left);
        self.left -= expanded;
        self.stats.expanded += u64::from(expanded);
        self.stats.worst_tick = self.stats.worst_tick.max(self.budget - self.left);
        if end == RouteEnd::OutOfNodes {
            self.stats.out_of_nodes += 1;
        }
        if end == RouteEnd::OutOfNodes && !self.legacy_routing {
            work.ticket = queue.ticket(path);
            path.clear();
            path.ticket = work.ticket;
            work.expanded += u64::from(expanded);
            queue.pending = Some(work);
            return false;
        }
        path.ticket = 0;
        let route = self.search.route(work.to, end, expanded, &mut path.corridor);
        path.corridor_len = route.polygons;
        path.truncated = !self.legacy_routing && route.truncated;
        path.at = 0;
        path.searched = Searched::Ended(route.end);
        path.searched_for = target;
        // A route that stops short walks as far as it goes: to the middle of its last polygon, on the ground
        // for a ground polygon.
        let full = self.legacy_routing && route.polygons as usize == CORRIDOR_POLYGONS;
        let arrives = route.end == RouteEnd::Reached && !route.truncated && !full;
        path.goal = if arrives {
            goal.position
        } else {
            let last = path.corridor[route.polygons as usize - 1];
            self.graph.onto_ground(last, self.graph.centre(last))
        };
        path.straighten(&self.graph, here.position);
        true
    }
}

/// The unit direction from `from` to `to` on the ground, unless they're within [`CORNER_RADIUS`]. In
/// `*`, `+`, `/` and `sqrt`, as everything here is.
fn walk_toward(from: Vec3, to: Vec3) -> Option<Vec3> {
    let (x, z) = (to.x - from.x, to.z - from.z);
    let length = (x * x + z * z).sqrt();
    if length.is_finite() {
        return (length > CORNER_RADIUS).then(|| Vec3::new(x / length, 0.0, z / length));
    }
    let (x, z) = (f64::from(to.x) - f64::from(from.x), f64::from(to.z) - f64::from(from.z));
    let length = (x * x + z * z).sqrt();
    (length > f64::from(CORNER_RADIUS)).then(|| Vec3::new((x / length) as f32, 0.0, (z / length) as f32))
}

#[cfg(test)]
mod tests {
    use sapphire_navmesh::{NO_NEIGHBOUR, NavMesh};
    use sapphire_serialize::cooked::AlignedVec;

    use super::*;

    /// A corridor of `squares` squares a metre wide along +X, each a polygon, its cells a metre.
    fn strip(squares: u32) -> AlignedVec {
        let mut mesh =
            NavMesh { cell_size: 1.0, cell_height: 1.0, polygon_starts: vec![0], ..NavMesh::default() };
        for square in 0..squares {
            let x = square as i32;
            let first = mesh.vertices.len() as u32;
            mesh.vertices.extend([[x, 0, 0], [x, 0, 1], [x + 1, 0, 1], [x + 1, 0, 0]]);
            mesh.corners.extend([first, first + 1, first + 2, first + 3]);
            mesh.neighbours.extend([
                if square > 0 { square - 1 } else { NO_NEIGHBOUR },
                NO_NEIGHBOUR,
                if square + 1 < squares { square + 1 } else { NO_NEIGHBOUR },
                NO_NEIGHBOUR,
            ]);
            mesh.polygon_starts.push(mesh.corners.len() as u32);
        }
        mesh.to_cooked().expect("it writes")
    }

    fn navigation(bytes: &AlignedVec) -> Navigation {
        Navigation::new(NavMesh::read(bytes).expect("it reads"))
    }

    fn at(x: f32) -> Vec3 {
        Vec3::new(x, 0.0, 0.5)
    }

    /// A floor with a wall across it, up to a gap at one end, as squares a metre wide.
    fn walled() -> AlignedVec {
        let walled: Vec<(i32, i32)> = (0..8).map(|z| (4, z)).collect();
        crate::graph::tests::squares(10, 10, &walled)
    }

    fn floor(x: f32, z: f32) -> Vec3 {
        Vec3::new(x, 0.0, z)
    }

    #[test]
    fn a_clear_line_goes_straight_with_no_search() {
        let bytes = walled();
        let mut nav = navigation(&bytes);
        let mut path = Path::new();
        assert_eq!(nav.way(&mut path, floor(0.5, 0.5), floor(3.5, 6.5)), Way::Straight);
        assert_eq!(nav.take_stats().searches, 0);
        assert_eq!(path.route_end(), None, "there's no route to keep");
    }

    #[test]
    fn a_wall_in_the_way_goes_round_and_a_clear_line_forgets_the_route() {
        let bytes = walled();
        let mut nav = navigation(&bytes);
        let mut path = Path::new();
        let Way::Along(direction) = nav.way(&mut path, floor(2.5, 2.5), floor(7.5, 2.5)) else {
            panic!("there's a wall in the way");
        };
        assert_eq!(nav.take_stats().searches, 1);
        assert!(direction.z > 0.0, "toward the gap past z = 8: {direction}");
        assert_eq!(path.route_end(), Some(RouteEnd::Reached));
        // Round the end of it, and the line's clear.
        assert_eq!(nav.way(&mut path, floor(7.5, 8.5), floor(7.5, 2.5)), Way::Straight);
        assert_eq!(path.route_end(), None);
    }

    #[test]
    fn off_the_mesh_it_says_straight_but_a_deferred_path_waits() {
        let bytes = walled();
        let mut nav = navigation(&bytes);
        let mut path = Path::new();
        assert_eq!(nav.way(&mut path, floor(-9.0, 0.0), floor(0.5, 0.5)), Way::Straight, "it's off the mesh");
        assert_eq!(nav.way(&mut path, floor(2.5, 2.5), floor(40.0, 2.5)), Way::Straight, "so's its target");
        assert_eq!(nav.line(floor(-9.0, 0.0), floor(0.5, 0.5)), None);
        assert_eq!(nav.line(floor(2.5, 2.5), floor(7.5, 2.5)), Some(false));
        assert_eq!(nav.line(floor(2.5, 2.5), floor(3.5, 6.5)), Some(true));

        // The first search spends what the second would need.
        let mut nav = Navigation::with_budget(NavMesh::read(&bytes).expect("it reads"), MIN_SEARCH_NODES);
        nav.begin_tick();
        assert!(matches!(nav.way(&mut path, floor(2.5, 2.5), floor(7.5, 2.5)), Way::Along(_)));
        let mut second = Path::new();
        assert_eq!(nav.way(&mut second, floor(2.5, 3.5), floor(7.5, 2.5)), Way::Waiting, "its search waits");
        assert_eq!(nav.take_stats().deferred, 1);
    }

    #[test]
    fn old_playback_walks_its_existing_route_on_a_deferred_search_without_queuing() {
        let bytes = walled();
        let mut nav = Navigation::with_budget(NavMesh::read(&bytes).expect("read"), MIN_SEARCH_NODES);
        let mut path = Path::new();
        let from = floor(2.5, 2.5);
        let goal = floor(7.5, 2.5);
        nav.begin_tick();
        nav.use_legacy_lines();
        let along = nav.way(&mut path, from, goal);
        assert!(matches!(along, Way::Along(_)));
        let moved = floor(7.5, 4.5);
        assert_eq!(nav.way(&mut path, from, moved), along);
        assert_eq!(nav.way(&mut Path::new(), from, moved), Way::Straight);
        assert_eq!(nav.take_stats().deferred, 2);
        nav.write_state(&mut |_| panic!("no queue in the recording"));
        nav.begin_tick();
        assert!(matches!(nav.way(&mut Path::new(), from, goal), Way::Along(_)));
        assert_eq!(nav.way(&mut path, from, moved), Way::Waiting);
    }

    #[test]
    fn old_playback_takes_the_partial_route_and_retries_after_a_polygon() {
        let bytes = strip(100);
        let mut nav = Navigation::with_budget(NavMesh::read(&bytes).expect("read"), 16);
        let mut path = Path::new();
        nav.begin_tick();
        nav.use_legacy_lines();
        assert_eq!(nav.follow(&mut path, at(0.5), at(90.5)), Steer::Walk(Vec3::X));
        assert_eq!(path.route_end(), Some(RouteEnd::OutOfNodes));
        nav.write_state(&mut |_| panic!("no queue in the recording"));
        nav.begin_tick();
        nav.use_legacy_lines();
        nav.follow(&mut path, at(1.5), at(90.5));
        assert_eq!(nav.take_stats().searches, 2);
    }

    /// An older recording's walkers stood where a target had stepped onto their island, or round the corner from its
    /// old place just over an edge, and stand there still.
    #[test]
    fn old_playback_stands_where_a_route_is_searched_again_now() {
        let mut ring = crate::graph::tests::square_mesh(3, 3, &[(1, 1)], 1.0);
        ring.neighbours[2..=8].fill(NO_NEIGHBOUR);
        let ring = ring.to_cooked().expect("it writes");
        let bend = crate::graph::tests::squares(4, 2, &[(1, 1), (3, 0)]);
        let cases = [
            (ring, floor(0.5, 0.5), floor(1.2, 0.5), floor(0.5, 0.5), floor(2.1, 0.5)),
            (bend, floor(0.5, 1.75), floor(2.05, 0.5), floor(1.95, 0.5), floor(2.02, 1.4)),
        ];
        for (index, (bytes, from, old, here, new)) in cases.into_iter().enumerate() {
            for legacy in [false, true] {
                let mut nav = navigation(&bytes);
                let mut path = Path::new();
                let mut way = |position, target| {
                    nav.begin_tick();
                    if legacy {
                        nav.use_legacy_lines();
                    }
                    nav.way(&mut path, position, target)
                };
                way(from, old);
                assert_eq!(way(here, new) == Way::Arrived, legacy, "case {index}, legacy: {legacy}");
            }
        }
    }

    /// Pushed past the corner it was going for, with no polygon crossed, it doesn't go back for it.
    #[test]
    fn a_way_round_goes_on_from_where_it_stands() {
        let bytes = walled();
        let mut nav = navigation(&bytes);
        let mut path = Path::new();
        let to = floor(7.5, 2.5);
        assert!(matches!(nav.way(&mut path, floor(3.5, 8.2), to), Way::Along(_)));
        // On the same polygon, in the row past the wall's end, pushed over to where (4, 8) is behind it.
        let Way::Along(past) = nav.way(&mut path, floor(3.99, 8.9), to) else { panic!("it's still round") };
        assert!(past.x > 0.0, "on to the next corner, not back for that: {past}");
    }

    #[test]
    fn a_place_with_no_way_to_it_is_as_near_as_it_gets() {
        // A wall all the way across.
        let walled: Vec<(i32, i32)> = (0..10).map(|z| (4, z)).collect();
        let bytes = crate::graph::tests::squares(10, 10, &walled);
        let mut nav = navigation(&bytes);
        let mut path = Path::new();
        assert_eq!(nav.way(&mut path, floor(3.5, 5.5), floor(7.5, 5.5)), Way::Arrived);
    }

    #[test]
    fn finite_far_endpoints_still_produce_a_unit_steering_direction() {
        assert_eq!(walk_toward(Vec3::ZERO, Vec3::new(1e20, 0.0, 0.0)), Some(Vec3::X));
        assert_eq!(
            walk_toward(Vec3::new(f32::MAX, 0.0, 0.0), Vec3::new(f32::MIN, 0.0, 0.0)),
            Some(Vec3::NEG_X)
        );
    }

    #[test]
    fn clearing_a_progressed_path_forgets_every_cursor() {
        let mut nav = navigation(&strip(3));
        let mut path = Path::new();
        nav.begin_tick();
        nav.follow(&mut path, at(0.5), at(2.5));
        nav.begin_tick();
        nav.follow(&mut path, at(1.5), at(2.5));
        assert_eq!(path.corridor(), &[1, 2]);
        for _ in 0..2 {
            path.clear();
            assert!(path.corridor().is_empty());
            assert!(path.corners().is_empty());
            assert_eq!(path.route_end(), None);
            assert!(path.wants_search(at(2.5), Some(2)));
        }
        nav.begin_tick();
        assert!(matches!(nav.follow(&mut path, at(1.5), at(2.5)), Steer::Walk(_)));
        assert_eq!(path.route_end(), Some(RouteEnd::Reached));
    }

    #[test]
    fn it_searches_once_walks_and_arrives() {
        let bytes = strip(10);
        let mut nav = navigation(&bytes);
        let mut path = Path::new();
        let target = at(8.5);
        let mut position = at(0.5);
        for _ in 0..1000 {
            nav.begin_tick();
            match nav.follow(&mut path, position, target) {
                Steer::Walk(direction) => {
                    assert!((direction.length() - 1.0).abs() < 1e-5 && direction.y == 0.0, "{direction}");
                    position += direction * 0.1;
                }
                Steer::Arrived => break,
                Steer::NoPath => panic!("it's on the mesh"),
            }
        }
        assert!(position.distance(target) <= CORNER_RADIUS, "{position}");
        let stats = nav.take_stats();
        assert_eq!(stats.searches, 1, "nothing moved, so nothing searched again");
        assert_eq!(path.route_end(), Some(RouteEnd::Reached));
    }

    #[test]
    fn a_target_moving_within_its_polygon_or_a_little_way_doesnt_search() {
        let bytes = strip(10);
        let mut nav = navigation(&bytes);
        let mut path = Path::new();
        nav.begin_tick();
        nav.follow(&mut path, at(0.5), at(8.5));
        let searches = nav.take_stats().searches;

        // Within the polygon: only the last leg bends.
        nav.begin_tick();
        nav.follow(&mut path, at(0.5), at(8.9));
        assert_eq!(nav.take_stats().searches + searches, 1);
        assert_eq!(path.corners().last().copied(), Some(at(8.9)));

        // Under a metre, onto another polygon: not yet.
        nav.begin_tick();
        nav.follow(&mut path, at(0.5), at(9.2));
        assert_eq!(nav.take_stats().searches, 0);

        // Past it: yes.
        nav.begin_tick();
        nav.follow(&mut path, at(0.5), at(9.6));
        assert_eq!(nav.take_stats().searches, 1);
        assert_eq!(path.corners().last().copied(), Some(at(9.6)));
    }

    #[test]
    fn leaving_the_corridor_searches_again() {
        let bytes = strip(10);
        let mut nav = navigation(&bytes);
        let mut path = Path::new();
        nav.begin_tick();
        nav.follow(&mut path, at(4.5), at(8.5));
        nav.take_stats();
        nav.begin_tick();
        // Knocked back, behind where its corridor starts.
        assert!(matches!(nav.follow(&mut path, at(1.5), at(8.5)), Steer::Walk(_)));
        assert_eq!(nav.take_stats().searches, 1);
        assert_eq!(path.corridor().first().copied(), Some(1));
    }

    #[test]
    fn off_the_mesh_it_has_no_path_and_a_target_off_it_keeps_the_route_it_has() {
        let bytes = strip(10);
        let mut nav = navigation(&bytes);
        let mut path = Path::new();
        nav.begin_tick();
        assert_eq!(nav.follow(&mut path, at(50.0), at(8.5)), Steer::NoPath);
        assert_eq!(nav.follow(&mut path, at(0.5), at(50.0)), Steer::NoPath, "nothing to search for yet");
        assert!(matches!(nav.follow(&mut path, at(0.5), at(8.5)), Steer::Walk(_)));
        nav.take_stats();
        assert!(matches!(nav.follow(&mut path, at(1.5), at(50.0)), Steer::Walk(_)), "the target jumped");
        assert_eq!(nav.take_stats().searches, 0);
    }

    /// Nothing leads from one strip to the other: it asks once, walks as near as it can, and stands.
    #[test]
    fn with_no_way_there_it_searches_once_and_goes_as_near_as_it_can() {
        let mut mesh =
            NavMesh { cell_size: 1.0, cell_height: 1.0, polygon_starts: vec![0], ..NavMesh::default() };
        for x in [0, 2] {
            let first = mesh.vertices.len() as u32;
            mesh.vertices.extend([[x, 0, 0], [x, 0, 1], [x + 1, 0, 1], [x + 1, 0, 0]]);
            mesh.corners.extend([first, first + 1, first + 2, first + 3]);
            mesh.neighbours.extend([NO_NEIGHBOUR; 4]);
            mesh.polygon_starts.push(mesh.corners.len() as u32);
        }
        let bytes = mesh.to_cooked().expect("it writes");
        let mut nav = navigation(&bytes);
        let mut path = Path::new();
        let mut position = at(0.1);
        for _ in 0..100 {
            nav.begin_tick();
            match nav.follow(&mut path, position, at(2.5)) {
                Steer::Walk(direction) => position += direction * 0.1,
                Steer::Arrived => break,
                Steer::NoPath => panic!("it's on the mesh"),
            }
        }
        assert_eq!(path.route_end(), Some(RouteEnd::Unreachable));
        assert_eq!(nav.take_stats().searches, 1, "the whole island once, and not every tick");
    }

    /// Who gets the budget, and who waits, and that nobody waits for long.
    #[test]
    fn the_budget_holds_across_a_tick_and_the_last_in_line_get_their_turn() {
        let bytes = strip(100);
        let mesh = NavMesh::read(&bytes).expect("it reads");
        let mut nav = Navigation::with_budget(mesh, 200);
        let mut paths: Vec<Path> = (0..8).map(|_| Path::new()).collect();
        let from = at(0.5);
        let target = at(90.5);

        nav.begin_tick();
        let first: Vec<Steer> = paths.iter_mut().map(|path| nav.follow(path, from, target)).collect();
        // Each search spends 90: two go, and the third hasn't enough to start on.
        assert!(matches!(first[0], Steer::Walk(_)) && matches!(first[1], Steer::Walk(_)), "{first:?}");
        assert!(first[3..].iter().all(|steer| *steer == Steer::NoPath), "{first:?}");
        let stats = nav.take_stats();
        assert!(stats.deferred >= 5, "{stats:?}");
        assert!(stats.worst_tick <= 200, "{stats:?}");

        let mut ticks = 1;
        while paths.iter().any(|path| path.route_end().is_none()) {
            nav.begin_tick();
            for path in &mut paths {
                nav.follow(path, from, target);
            }
            assert!(nav.take_stats().worst_tick <= 200);
            ticks += 1;
            assert!(ticks < 8, "the last in line waits only for those ahead of it");
        }
    }

    #[test]
    fn a_detour_away_from_the_goal_finishes_and_leaves_room_for_another_walker() {
        let wall: Vec<_> = (0..49).map(|x| (x, 1)).collect();
        let bytes = crate::graph::tests::squares(50, 50, &wall);
        for order in [[0, 1], [1, 0]] {
            let mut nav = navigation(&bytes);
            let mut paths = [Path::new(), Path::new()];
            for tick in 0..4 {
                nav.begin_tick();
                for index in order {
                    let x = [0.5, 47.5][index];
                    match nav.way(&mut paths[index], floor(x, 2.5), floor(x, 0.5)) {
                        Way::Waiting if tick < 3 => {}
                        Way::Along(direction) => assert!(direction.x > 0.0),
                        other => panic!("actor {index}, tick {tick}: {other:?}"),
                    }
                }
                assert!(nav.take_stats().expanded <= u64::from(NODES_PER_TICK));
            }
            assert_eq!(paths[0].corridor().len(), 101);
            assert!(paths.iter().all(|path| path.route_end() == Some(RouteEnd::Reached)));
        }
    }

    #[test]
    fn a_cancelled_search_releases_the_pool_and_a_moving_target_yields() {
        let bytes = strip(100);
        for cancelled in [false, true] {
            let mut nav = Navigation::with_budget(NavMesh::read(&bytes).expect("read"), 16);
            let (mut long, mut short) = (Path::new(), Path::new());
            for tick in 0..4 {
                nav.begin_tick();
                if !cancelled || tick == 0 {
                    nav.follow(&mut long, at(0.5), at(90.5 + tick as f32));
                }
                nav.follow(&mut short, at(0.5), at(5.5));
                assert!(nav.take_stats().expanded <= 16);
            }
            assert_eq!(short.route_end(), Some(RouteEnd::Reached));
        }
    }

    #[test]
    fn an_old_destination_just_around_the_corner_isnt_arrival() {
        let mut nav = navigation(&crate::graph::tests::squares(4, 2, &[(1, 1), (3, 0)]));
        let mut path = Path::new();
        let (old, new) = (floor(2.89, 0.45), floor(3.45, 1.01));
        assert!(matches!(nav.way(&mut path, floor(0.5, 1.75), old), Way::Along(_)));
        assert_eq!(nav.line(old, new), Some(false));
        for _ in 0..60 {
            nav.begin_tick();
            assert!(matches!(nav.way(&mut path, old, new), Way::Along(_)));
        }
        assert_eq!(nav.take_stats().searches, 2);
    }

    /// Its old destination is a step past the edge of the next square, so it's within reach of that before it's on
    /// that square, and its target has gone round the corner meanwhile.
    #[test]
    fn an_old_destination_just_over_an_edge_isnt_arrival() {
        let mut nav = navigation(&crate::graph::tests::squares(4, 2, &[(1, 1), (3, 0)]));
        let mut path = Path::new();
        let (old, new) = (floor(2.05, 0.5), floor(2.02, 1.4));
        assert!(matches!(nav.way(&mut path, floor(0.5, 1.75), old), Way::Along(_)));
        let here = floor(1.95, 0.5);
        assert_eq!(nav.line(here, new), Some(false));
        for _ in 0..60 {
            nav.begin_tick();
            let way = nav.way(&mut path, here, new);
            assert!(matches!(way, Way::Along(direction) if direction.z > 0.0), "round the corner: {way:?}");
        }
        assert_eq!(nav.take_stats().searches, 2);
    }

    /// A ring of eight squares, one of them cut off from the rest. A target there, then a step off it onto the
    /// ring, under a metre away and with the cut-off square between: there's a way now, so it's taken.
    #[test]
    fn a_target_that_steps_onto_ground_it_can_reach_is_gone_after() {
        let mut mesh = crate::graph::tests::square_mesh(3, 3, &[(1, 1)], 1.0);
        // Four edges a square, -X first and round by +Z: from the first square's +X to the third's -X, which takes
        // in all of the second's.
        mesh.neighbours[2..=8].fill(NO_NEIGHBOUR);
        let mut nav = navigation(&mesh.to_cooked().expect("it writes"));
        let mut path = Path::new();
        let (here, cut_off, reached) = (floor(0.5, 0.5), floor(1.2, 0.5), floor(2.1, 0.5));
        for _ in 0..10 {
            nav.begin_tick();
            assert_eq!(nav.way(&mut path, here, cut_off), Way::Arrived);
        }
        assert_eq!(path.route_end(), Some(RouteEnd::Unreachable));
        assert_eq!(nav.take_stats().searches, 1);
        for _ in 0..10 {
            nav.begin_tick();
            let way = nav.way(&mut path, here, reached);
            assert!(matches!(way, Way::Along(direction) if direction.z > 0.0), "round the ring: {way:?}");
        }
        assert_eq!(path.route_end(), Some(RouteEnd::Reached));
        assert_eq!(nav.take_stats().searches, 1);
    }

    #[test]
    fn resumable_work_has_deterministic_state_and_reset_forgets_it() {
        let state = |nav: &Navigation| {
            let mut bytes = Vec::new();
            nav.write_state(&mut |part| bytes.extend_from_slice(part));
            bytes
        };
        let bytes = strip(100);
        let mut nav = Navigation::with_budget(NavMesh::read(&bytes).expect("read"), 16);
        let mut path = Path::new();
        assert!(state(&nav).is_empty());
        nav.follow(&mut path, at(0.5), at(90.5));
        let pending = state(&nav);
        assert_eq!(pending, state(&nav.clone()));
        nav.begin_tick();
        nav.follow(&mut path, at(0.5), at(90.5));
        assert_ne!(pending, state(&nav));
        nav.reset_searches();
        assert!(state(&nav).is_empty());
    }

    /// A search short of nodes resumes until it finds the whole route.
    #[test]
    fn a_route_longer_than_a_tick_can_afford_is_searched_in_stages() {
        let bytes = strip(100);
        let mesh = NavMesh::read(&bytes).expect("it reads");
        let mut nav = Navigation::with_budget(mesh, 16);
        let mut path = Path::new();
        let mut position = at(0.5);
        let target = at(90.5);
        for _ in 0..10_000 {
            nav.begin_tick();
            match nav.follow(&mut path, position, target) {
                Steer::Walk(direction) => position += direction * 0.25,
                Steer::NoPath if position == at(0.5) => {}
                Steer::Arrived if path.route_end() == Some(RouteEnd::Reached) => break,
                other => panic!("{other:?} at {position}, {:?}", path.route_end()),
            }
        }
        assert!(position.distance(target) <= CORNER_RADIUS, "{position}");
        let stats = nav.take_stats();
        assert!(stats.out_of_nodes > 1 && stats.worst_tick <= 16, "{stats:?}");
    }

    #[test]
    fn a_corridor_longer_than_a_path_holds_is_walked_and_searched_again() {
        let bytes = strip(600);
        let mesh = NavMesh::read(&bytes).expect("it reads");
        let mut nav = Navigation::with_budget(mesh, 4096);
        let mut path = Path::new();
        let mut position = at(0.5);
        let target = at(590.5);
        for _ in 0..10_000 {
            nav.begin_tick();
            match nav.follow(&mut path, position, target) {
                Steer::Walk(direction) => position += direction * 0.5,
                Steer::Arrived if position.distance(target) <= CORNER_RADIUS => break,
                other => panic!("{other:?} at {position}"),
            }
        }
        assert!(position.distance(target) <= CORNER_RADIUS, "{position}");
        assert!(nav.take_stats().searches >= 3);
    }

    #[test]
    fn a_truncated_unreachable_route_continues_to_the_last_reachable_square() {
        for length in [255, 256, 257, 300] {
            let mut nav = navigation(&crate::graph::tests::squares(length + 2, 1, &[(length, 0)]));
            let mut path = Path::new();
            let goal = at(length as f32 + 1.5);
            for square in 0..length {
                nav.begin_tick();
                let steer = nav.follow(&mut path, at(square as f32 + 0.5), goal);
                if square == length - 1 {
                    assert_eq!(steer, Steer::Arrived);
                } else {
                    assert_eq!(steer, Steer::Walk(Vec3::X));
                }
            }
            assert_eq!(path.route_end(), Some(RouteEnd::Unreachable));
            assert_eq!(nav.take_stats().searches, if length > 256 { 2 } else { 1 });
            nav.begin_tick();
            assert_eq!(nav.follow(&mut path, at(length as f32 - 0.5), goal), Steer::Arrived);
            assert_eq!(nav.take_stats().searches, 0);
        }
    }

    /// Every field a path decides by is one a checksum reads.
    #[test]
    fn its_state_says_what_it_decides_by() {
        let bytes = strip(10);
        let mut nav = navigation(&bytes);
        let mut path = Path::new();
        nav.begin_tick();
        nav.follow(&mut path, at(0.5), at(8.5));
        let state = |path: &Path| {
            let mut bytes = Vec::new();
            path.write_state(&mut |more| bytes.extend_from_slice(more));
            bytes
        };
        let held = state(&path);
        assert_eq!(held, state(&path.clone()));
        let changes: [fn(&mut Path); 12] = [
            |path| path.corridor[0] ^= 1,
            |path| path.corridor_len -= 1,
            |path| path.truncated = !path.truncated,
            |path| path.ticket = 1,
            |path| path.at += 1,
            |path| path.corners[0].x += 1.0,
            |path| path.corner_count -= 1,
            |path| path.next_corner += 1,
            |path| path.whole = !path.whole,
            |path| path.goal.x += 1.0,
            |path| path.searched_for.x += 1.0,
            |path| path.searched = Searched::Ended(RouteEnd::Unreachable),
        ];
        for (index, change) in changes.iter().enumerate() {
            let mut changed = path.clone();
            change(&mut changed);
            assert_ne!(state(&changed), held, "change {index}");
        }
    }
}
