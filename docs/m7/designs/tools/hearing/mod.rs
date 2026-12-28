//! D18 AI5a indoor speech, at one committed sensory cut. No heap, float, persistent listener cache
//! or presentation reads. The 16-room graph is also the input to G7's two-label presentation fixture.

use crate::nav_tactical_ai::{witness_by_either_label, SignalLevel, VocalBand, WitnessOutcome};
use crate::{PortalAcousticCacheV2, PortalGraph16};

mod controls;
pub use controls::{benchmark, check_hearing, print_witness};
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Revision {
    pub icell_id: u32,
    pub sound_portal_rev: u32,
    pub rollback_epoch: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    S0,
    S2,
    S3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cut {
    pub revision: Revision,
    pub tick: u64,
    pub phase: Phase,
}

#[derive(Clone, Copy, Debug)]
pub struct Speech {
    pub cut: Cut,
    pub room: u8,
    pub band: VocalBand,
    /// Distance to each source-side door in cooked local-ID order. 255 excludes that endpoint.
    pub first_q2: [u8; 16],
}

#[derive(Clone, Copy, Debug)]
pub struct Listener {
    pub room: u8,
    pub same_room_q2: u8,
    /// Distance from each destination-side door in cooked local-ID order.
    pub last_q2: [u8; 16],
    /// L4 has excluded frozen listeners and resolved exterior BLOCKS_SOUND.
    pub eligible: bool,
    /// Independent disclosure decision. Clear alone cannot grant a FactId.
    pub permitted: bool,
}

/// L2 input for one directed crossing. An attenuating closed window can pass ordinary speech.
/// No continuation can depend on the incoming direction beyond these flags in this model.
#[derive(Clone, Copy, Debug)]
pub struct Rule {
    pub open: bool,
    pub blocked: bool,
    pub presence_only: bool,
    pub stop_after: bool,
}

impl Rule {
    pub const OPEN: Self = Self { open: true, blocked: false, presence_only: false, stop_after: false };
}

/// Owner-private result. Direction is the last aperture. Never send route metadata to a guest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Heard {
    pub outcome: WitnessOutcome,
    pub exit: u8,
    /// High nibble = hops, then the sequence of local edge ordinals, right aligned.
    pub route: u16,
    pub dist_q2: u8,
    pub loss_q1: u8,
}

pub const SILENT: Heard = Heard {
    outcome: WitnessOutcome { signal: SignalLevel::Inaudible, fact_secret_exposed: false, directional_cue: false },
    exit: 255,
    route: 0,
    dist_q2: 255,
    loss_q1: 255,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    BadTopology,
    WrongCut,
    OutsideCell,
    Capacity,
    Work,
}

const OPEN: u8 = 1;
const CUE_ONLY: u8 = 2;
const STOP: u8 = 4;

#[derive(Clone, Copy, Default)]
struct Edge {
    dst_exit: u8,
    dist: u8, // 255 = blocked or beyond the representable range
    loss: u8,
    flags: u8,
}

/// Immutable directed adjacency, installed only after validation. Every room lists its doors
/// in stable local-ID order. Parallel doors must have matching ordinal order at the two ends.
pub struct Snapshot {
    rev: Revision,
    deg: [u8; 16],
    edges: [[Edge; 16]; 16],
    bound: [u16; 16],
}

impl Snapshot {
    pub fn cook(g: &PortalGraph16, rev: Revision, rule: impl Fn(usize, usize) -> Rule) -> Result<Self, Refused> {
        if g.deg.iter().any(|&d| d > 16) {
            return Err(Refused::BadTopology);
        }
        let mut cell = Self { rev, deg: g.deg, edges: [[Edge::default(); 16]; 16], bound: [0; 16] };
        for u in 0..16 {
            for i in 0..g.deg[u] as usize {
                let v = g.to[u][i] as usize;
                if v >= 16 || u == v {
                    return Err(Refused::BadTopology);
                }
                let nth = g.to[u][..i].iter().filter(|&&x| x as usize == v).count();
                let back = (0..g.deg[v] as usize)
                    .filter(|&j| g.to[v][j] as usize == u)
                    .nth(nth)
                    .ok_or(Refused::BadTopology)?;
                let r = rule(u, i);
                let d = (g.dist_dm[u][i] as u32 * 2 + 4) / 5;
                cell.edges[u][i] = Edge {
                    dst_exit: (v * 16 + back) as u8,
                    dist: if r.blocked || d >= 255 { 255 } else { d as u8 },
                    loss: g.loss_db_q1[u][i],
                    flags: OPEN * r.open as u8 | CUE_ONLY * r.presence_only as u8 | STOP * r.stop_after as u8,
                };
            }
        }
        // Exact number of unfiltered directed edge visits in a full depth-three walk.
        // Admit identically before taking any data-dependent shortcuts.
        for _ in 0..3 {
            let prev = cell.bound;
            for u in 0..16 {
                cell.bound[u] = cell.outgoing(u).iter().map(|e| 1 + prev[e.dst_exit as usize >> 4]).sum();
            }
        }
        Ok(cell)
    }

    fn outgoing(&self, room: usize) -> &[Edge] {
        &self.edges[room][..self.deg[room] as usize]
    }

    /// Reject the entire event before publishing anything. The caller must handle refusal separately
    /// from silence (for example, route a larger cell to the owner's full-graph traversal).
    pub fn hear(
        &self,
        cut: Cut,
        speech: &Speech,
        audience: &[Listener],
        output: &mut [Heard],
        budget: u16,
    ) -> Result<u16, Refused> {
        self.run::<true>(cut, speech, audience, output, budget)
    }

    fn run<const PRUNE: bool>(
        &self,
        cut: Cut,
        speech: &Speech,
        audience: &[Listener],
        output: &mut [Heard],
        budget: u16,
    ) -> Result<u16, Refused> {
        if audience.is_empty() && output.is_empty() {
            return Ok(0);
        }
        let src = speech.room as usize;
        let refused = if self.rev != cut.revision || cut != speech.cut {
            Some(Refused::WrongCut)
        } else if audience.len() > 256 || output.len() != audience.len() {
            Some(Refused::Capacity)
        } else if src >= 16 || audience.iter().any(|a| a.room >= 16) {
            Some(Refused::OutsideCell)
        } else {
            let edges = if speech.band == VocalBand::Whisper { self.deg[src] as u16 } else { self.bound[src] };
            (edges + 16 * audience.len() as u16 > budget).then_some(Refused::Work)
        };
        if let Some(why) = refused {
            output.fill(SILENT);
            return Err(why);
        }
        let mut limits = Limits::for_band(speech.band);
        if PRUNE {
            limits.longest_first = *speech.first_q2.iter().max().unwrap() as u32;
        }
        let mut field = Field::new();
        self.walk::<PRUNE>(speech, limits, src, 1, 0, false, &mut field);
        for (ear, result) in audience.iter().zip(output) {
            *result = field.lookup(speech, limits, ear);
        }
        Ok(field.visits)
    }

    fn walk<const PRUNE: bool>(
        &self,
        speech: &Speech,
        limits: Limits,
        room: usize,
        hop: u32,
        prefix: u32,
        cue_only: bool,
        field: &mut Field,
    ) {
        let edges = self.outgoing(room);
        field.visits += edges.len() as u16;
        for (i, e) in edges.iter().enumerate() {
            // The whole-room bound below may fail on a single distant opening. Check the
            // actual door on a return to the source before spending its remaining hop.
            if PRUNE && hop == 3 && room == speech.room as usize && (prefix >> 24) >= speech.first_q2[i] as u32 {
                continue;
            }
            let first = if hop == 1 { speech.first_q2[i] as u32 } else { 0 };
            let dist = (prefix >> 24) + e.dist as u32 + first;
            let loss = ((prefix >> 16) & 255) + e.loss as u32;
            if dist > limits.far || loss > limits.faint {
                continue;
            }
            let cue = cue_only || e.flags & CUE_ONLY != 0;
            if speech.band == VocalBand::Whisper && (cue || e.flags & OPEN == 0 || loss > 6) {
                continue;
            }

            // The lexicographic minimum for an eligible cue is (distance, loss, hops, route).
            let key = (dist << 24) | (loss << 16) | (hop << 12) | ((prefix & 255) << 4) | i as u32;
            let dst = e.dst_exit as usize >> 4;
            let exit = e.dst_exit & 15;
            let pair = &mut field.paths[e.dst_exit as usize];
            if !cue && loss <= limits.clear_loss && dist <= limits.clear_dist {
                pair[0] = pair[0].min(key);
            }
            pair[1] = pair[1].min(key);
            field.active[dst] |= 1 << exit;

            if hop == 3 || speech.band == VocalBand::Whisper || e.flags & STOP != 0 {
                continue;
            }
            // Only suppress *extensions*. The route ending at this aperture was already admitted.
            // A certificate was itself extended, paid its own first leg, can continue with the same
            // transmission class, and has at least as many hops left. A missed dominance costs work only.
            if PRUNE {
                // A round trip to the source may reach a different aperture more cheaply.
                // Skip its suffix only when a direct start at *every* door already costs
                // no more than the round trip. Equal costs favor the shorter route.
                if dst == speech.room as usize && dist >= limits.longest_first {
                    continue;
                }
                let prior = &mut field.best[dst][cue as usize];
                if *prior <= key && (*prior & 0xff0000) <= (key & 0xff0000) && (*prior & 0xf000) <= (key & 0xf000) {
                    continue;
                }
                *prior = (*prior).min(key);
            }
            self.walk::<PRUNE>(speech, limits, dst, hop + 1, key, cue, field);
        }
    }
}

#[derive(Clone, Copy)]
struct Limits {
    clear_dist: u32,
    clear_loss: u32,
    far: u32,
    faint: u32,
    longest_first: u32,
}

impl Limits {
    fn for_band(band: VocalBand) -> Self {
        let (clear_dist, clear_loss, far, faint) = match band {
            VocalBand::Whisper => (8, 12, 8, 12),
            VocalBand::Normal => (28, 12, 28, 24),
            VocalBand::Shout => (100, 20, 120, 44),
        };
        Self { clear_dist, clear_loss, far, faint, longest_first: 0 }
    }
}

// The last-leg distance is a constant only *within* one aperture. For each of the two
// acceptance rectangles, adding that constant preserves the minimum and its stable ties.
// Intermediate labels can never be pruned by these terminal minima.
struct Field {
    paths: [[u32; 2]; 256],
    active: [u16; 16],
    best: [[u32; 2]; 16],
    visits: u16,
}

impl Field {
    fn new() -> Self {
        Self { paths: [[u32::MAX; 2]; 256], active: [0; 16], best: [[u32::MAX; 2]; 16], visits: 0 }
    }

    fn lookup(&self, speech: &Speech, limits: Limits, ear: &Listener) -> Heard {
        if !ear.eligible {
            return SILENT;
        }
        let room = ear.room as usize;
        let mut best = (u32::MAX, 255);
        if ear.room == speech.room && ear.same_room_q2 as u32 <= limits.far {
            let d = ear.same_room_q2 as u32;
            best = ((d << 24) | (u32::from(d > limits.clear_dist) << 31), 255);
        }
        let mut exits = self.active[room];
        while exits != 0 {
            let j = exits.trailing_zeros() as usize;
            exits &= exits - 1;
            let last = ear.last_q2[j] as u32;
            let [clear, any] = self.paths[room * 16 + j];
            // All speech ranges fit in seven bits. Bit 31 places Muffled after every Clear.
            if (clear >> 24) + last <= limits.clear_dist {
                best = best.min((clear + (last << 24), j as u8));
            } else if speech.band != VocalBand::Whisper && (any >> 24) + last <= limits.far {
                best = best.min(((any + (last << 24)) | (1 << 31), j as u8));
            }
        }
        let (key, exit) = best;
        if key == u32::MAX {
            return SILENT;
        }
        let clear = key >> 31 == 0;
        Heard {
            outcome: WitnessOutcome {
                signal: if clear { SignalLevel::Clear } else { SignalLevel::Muffled },
                fact_secret_exposed: clear && ear.permitted,
                directional_cue: true,
            },
            exit,
            route: key as u16,
            dist_q2: ((key >> 24) & 127) as u8,
            loss_q1: (key >> 16) as u8,
        }
    }
}

/// Signal-only specialization for equidistant endpoints in a homogeneous open graph. With identical
/// nonnegative edge costs, the fewest-hop path minimizes both costs, and a one-hop whisper cannot be
/// displaced by a longer walk. General doors, route identity or differing leg lengths use Snapshot.
pub struct Uniform<'a> {
    table: &'a PortalAcousticCacheV2,
    // Part of the owner's read lease. The shared table's flags still mean dirty rooms.
    rollback_epoch: u32,
}

impl<'a> Uniform<'a> {
    pub fn build(
        g: &PortalGraph16,
        rev: Revision,
        rule: impl Fn(usize, usize) -> Rule,
        table: &'a mut PortalAcousticCacheV2,
    ) -> Option<Self> {
        let graph = Snapshot::cook(g, rev, rule).ok()?;
        let mut cost = None;
        for u in 0..16 {
            for e in graph.outgoing(u) {
                if e.flags != OPEN
                    || e.dist == 255
                    || e.loss == 255
                    || *cost.get_or_insert((e.dist, e.loss)) != (e.dist, e.loss)
                {
                    return None;
                }
            }
        }
        *table = PortalAcousticCacheV2::zeroed();
        table.icell_id = rev.icell_id;
        table.sound_portal_rev = rev.sound_portal_rev;
        for u in 0..16 {
            table.pairs[u] = g.pareto_row(u).0;
        }
        Some(Self { table, rollback_epoch: rev.rollback_epoch })
    }

    pub fn table(&self) -> &PortalAcousticCacheV2 {
        self.table
    }

    /// None is a cache miss: send the original endpoints to Snapshot::hear.
    pub fn signal(&self, cut: Cut, event: &Speech, ear: &Listener) -> Option<WitnessOutcome> {
        let (src, dst) = (event.room as usize, ear.room as usize);
        let rev = cut.revision;
        if cut != event.cut
            || src >= 16
            || dst >= 16
            || rev.icell_id != self.table.icell_id
            || rev.sound_portal_rev != self.table.sound_portal_rev
            || rev.rollback_epoch != self.rollback_epoch
        {
            return None;
        }
        if !ear.eligible {
            return Some(SILENT.outcome);
        }
        let first = event.first_q2[0];
        let last = ear.last_q2[0];
        let total = first.saturating_add(last);
        if event.first_q2 != [first; 16] || ear.last_q2 != [last; 16] || (src == dst && ear.same_room_q2 != total) {
            return None;
        }
        let mut heard = witness_by_either_label(event.band, self.table.pairs[src][dst], total);
        heard.fact_secret_exposed &= ear.permitted;
        Some(heard)
    }
}
