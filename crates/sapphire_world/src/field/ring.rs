//! The grass ring (M6 W15a, spec §5.12 "Foliage"): which of a zone's grass chunks are placed about the eye.
//!
//! A chunk is a [`CHUNK_SIZE`] square of the zone's space, a scatter set's chunk. The ring wants every chunk
//! whose square comes nearer the eye than its radius, across the ground (the tier's `foliage_field.grass_ring`: 60,
//! 45, 40 and 25 m), and lets one go only once its square is past the radius and [`MARGIN`] more, so an eye
//! standing on the ring's edge doesn't place and drop the same chunk frame after frame. A frame starts at most
//! its budget of the chunks it lacks, nearest first ([`StreamBudget::grass_chunks`]: 8 on the desktops, 4 on the
//! phones), and the host places each on the jobs pool and hands it to the field no sooner than the next frame
//! ([`GrassRing::placed`]). A chunk let go of while it's placed is forgotten, and its plants with it when they
//! come. Nothing here knows how a chunk is placed (`sapphire_zone::foliage::ring`), so it's the same for any
//! placement.
//!
//! A chunk whose ground changed (a live terrain push, M6 W14c) is placed again ([`GrassRing::again`]): it waits
//! among the chunks the ring lacks, nearest first within the budget, its old plants in the field until its new
//! ones replace them.
//!
//! [`StreamBudget::grass_chunks`]: crate::streaming::StreamBudget

use std::collections::BTreeMap;

use sapphire_zone::foliage::CHUNK_SIZE;

/// How far past the radius a chunk stays once placed, in metres: half a chunk.
pub const MARGIN: f32 = CHUNK_SIZE / 2.0;

/// A chunk the ring holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
    /// Started, its plants still to come.
    Placing { delivered: bool },
    /// Handed to the field.
    Placed,
    /// Handed to the field, or started, then marked to be placed again ([`GrassRing::again`]): what's in the field
    /// stays until its new plants come.
    Stale { delivered: bool },
}

impl Held {
    fn delivered(&self) -> bool {
        match *self {
            Self::Placed => true,
            Self::Placing { delivered } | Self::Stale { delivered } => delivered,
        }
    }
}

/// What the ring held and did at its last [`GrassRing::follow`] (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RingStats {
    /// Chunks in the field, and started whose plants are still to come. A chunk
    /// being refreshed contributes to both while the previous plants stand.
    pub placed: u32,
    pub placing: u32,
    /// Chunks started and let go of at the last follow.
    pub started: u32,
    pub dropped: u32,
    /// Chunks inside the radius neither placed nor started: the budget's to start at later frames.
    pub waiting: u32,
}

/// See the [module docs](self).
#[derive(Debug, Default)]
pub struct GrassRing {
    held: BTreeMap<[i32; 2], Held>,
    /// The chunks inside the radius the last follow lacked, nearest first: a frame's own list, kept to allocate
    /// nothing once it's grown.
    lacking: Vec<(u32, [i32; 2])>,
    stats: RingStats,
}

impl GrassRing {
    /// Follows the eye at `eye` (`[x, z]` in the zone's space) with a ring of `radius` metres (0 for none): lets go
    /// of each chunk past it and [`MARGIN`], into `dropped`, and starts at most `budget` of the chunks inside it
    /// it lacks, nearest first, into `start`, each to be [`placed`](Self::placed) once its plants are in. A chunk
    /// whose `ready` is false (what it's placed among isn't in yet) waits.
    pub fn follow(
        &mut self,
        eye: [f32; 2],
        radius: f32,
        budget: u32,
        ready: impl Fn([i32; 2]) -> bool,
        start: &mut Vec<[i32; 2]>,
        dropped: &mut Vec<[i32; 2]>,
    ) {
        let reach = radius + MARGIN;
        let before = self.held.len();
        self.held.retain(|&chunk, _| {
            let keep = radius > 0.0 && distance_squared(eye, chunk) <= reach * reach;
            if !keep {
                dropped.push(chunk);
            }
            keep
        });
        let dropped_count = (before - self.held.len()) as u32;
        self.lacking.clear();
        if radius > 0.0 {
            let span = |at: f32| {
                ((at - radius) / CHUNK_SIZE).floor() as i32..=((at + radius) / CHUNK_SIZE).floor() as i32
            };
            for z in span(eye[1]) {
                for x in span(eye[0]) {
                    let chunk = [x, z];
                    let distance = distance_squared(eye, chunk);
                    let lacks = self.held.get(&chunk).is_none_or(|held| matches!(held, Held::Stale { .. }));
                    if distance < radius * radius && lacks {
                        // The bits of a non-negative `f32` order as it does.
                        self.lacking.push((distance.to_bits(), chunk));
                    }
                }
            }
        }
        // A chunk to place again past the radius, still held inside its margin, is placed again too.
        for (&chunk, held) in &self.held {
            let distance = distance_squared(eye, chunk);
            if matches!(held, Held::Stale { .. }) && distance >= radius * radius {
                self.lacking.push((distance.to_bits(), chunk));
            }
        }
        self.lacking.sort_unstable();
        let mut started = 0;
        for &(_, chunk) in &self.lacking {
            if started == budget {
                break;
            }
            if ready(chunk) {
                let delivered = self.held.get(&chunk).is_some_and(Held::delivered);
                self.held.insert(chunk, Held::Placing { delivered });
                start.push(chunk);
                started += 1;
            }
        }
        let placing = self.held.values().filter(|held| matches!(held, Held::Placing { .. })).count() as u32;
        self.stats = RingStats {
            placed: self.held.values().filter(|held| held.delivered()).count() as u32,
            placing,
            started,
            dropped: dropped_count,
            waiting: self.lacking.len() as u32 - started,
        };
    }

    /// Chunk `chunk`'s plants are in: whether the ring still holds it, so they go to the field. One let go of
    /// while it was placed is forgotten, and its plants with it.
    pub fn placed(&mut self, chunk: [i32; 2]) -> bool {
        match self.held.get_mut(&chunk) {
            Some(held @ Held::Placing { .. }) => {
                *held = Held::Placed;
                true
            }
            _ => false,
        }
    }

    /// Marks every chunk it holds that `which` picks to be placed again (M6 W14c: the ground under it changed),
    /// started or placed, and returns how many. The host forgets the plants of any still being placed, which are
    /// the old ground's; a later [`Self::follow`] starts them again among the chunks it lacks, and the field keeps
    /// a placed one's plants until the new ones come.
    pub fn again(&mut self, which: impl Fn([i32; 2]) -> bool) -> u32 {
        let mut marked = 0;
        for (&chunk, held) in &mut self.held {
            if which(chunk) {
                *held = Held::Stale { delivered: held.delivered() };
                marked += 1;
            }
        }
        marked
    }

    /// Lets go of every chunk, as a zone leaving does: whatever is still being placed is forgotten when it comes.
    pub fn clear(&mut self) {
        self.held.clear();
        self.lacking.clear();
        self.stats = RingStats::default();
    }

    /// Whether every chunk inside the radius at the last follow is placed: none started whose plants are still to
    /// come, none waiting to start, and none to place again.
    #[must_use]
    pub fn settled(&self) -> bool {
        self.stats.waiting == 0 && self.held.values().all(|held| matches!(held, Held::Placed))
    }

    /// What it held and did at the last follow.
    #[must_use]
    pub fn stats(&self) -> RingStats {
        self.stats
    }
}

/// The squared distance across the ground from `eye` to the nearest point of chunk `chunk`'s square.
fn distance_squared(eye: [f32; 2], chunk: [i32; 2]) -> f32 {
    let off = |at: f32, index: i32| {
        let low = index as f32 * CHUNK_SIZE;
        (low - at).max(at - (low + CHUNK_SIZE)).max(0.0)
    };
    let (dx, dz) = (off(eye[0], chunk[0]), off(eye[1], chunk[1]));
    dx * dx + dz * dz
}

#[cfg(test)]
mod tests;
