//! The field's plant buffer as the CPU keeps it (M6 G2e): each placed chunk's plants in a range of their own,
//! so an arrival writes its own plants alone and a chunk taken out frees its range without moving another's.
//!
//! - **Ranges:** first fit among the holes, lowest first, else past the highest plant held; neighbouring holes
//!   merge, and a hole that reaches the top lowers it. A cell's new chunks next to each other in its list take
//!   one range, so they make one run of the buffer.
//! - **A lay-out:** when a range finds no room, the next frame lays every cell out afresh, one after another in
//!   the cells' order (the layout before G2e), into a buffer of the least power of two holding a quarter more
//!   than every plant held, never less than it was, and writes it whole: a growth where a quarter more than the
//!   plants passes the size, else a compaction at the same size. Nothing else compacts: holes cost no memory
//!   past the buffer's size, which a lay-out sets by the plants held, so the buffer stays within two and a half
//!   times its most plants and holds at least a fifth of it free above its top after a lay-out, so lay-outs are
//!   spread over at least that much of arrivals.
//! - **Writes:** the ranges written since the GPU's copy was last brought up to date, merged where they meet,
//!   or the whole buffer after a lay-out or past [`MAX_WRITES`] ranges.

use std::collections::BTreeMap;
use std::ops::Range;

use super::FieldInstance;

/// The ranges a buffer keeps to write before it writes its whole instead: a frame of the ring's arrivals is a
/// few, and frames that draw no field keep theirs for the next that does.
pub(super) const MAX_WRITES: usize = 256;

/// The least plants a buffer holds: the 256 bytes the GPU's copy is at least.
const MIN_CAPACITY: u32 = 256 / size_of::<FieldInstance>() as u32;

/// The plant buffer: what the GPU's copy holds once written, its free ranges, and what's still to write.
#[derive(Debug, Default)]
pub(super) struct PlantBuffer {
    /// Its plants up to the highest held, as the GPU's copy holds them once written (a hole's are stale).
    image: Vec<FieldInstance>,
    /// Its size in plants: a power of two, at least [`MIN_CAPACITY`] once laid out.
    capacity: u32,
    /// The free ranges below the highest plant held, by first plant: their lengths. None touch.
    holes: BTreeMap<u32, u32>,
    hole_plants: u32,
    /// Plant ranges written since the GPU's copy was last brought up to date.
    writes: Vec<Range<u32>>,
    /// The GPU's copy is written whole at the next flush.
    whole: bool,
    /// A range found no room: every cell is laid out afresh at the next settle, and until then nothing is
    /// taken, freed or written.
    full: bool,
}

impl PlantBuffer {
    /// Whether a range found no room since the last lay-out.
    pub(super) fn full(&self) -> bool {
        self.full
    }

    /// Its size in bytes, which the GPU's copy is made to hold.
    pub(super) fn capacity_bytes(&self) -> u64 {
        u64::from(self.capacity) * size_of::<FieldInstance>() as u64
    }

    /// The bytes of its holes: free plants below the highest held.
    pub(super) fn hole_bytes(&self) -> u64 {
        u64::from(self.hole_plants) * size_of::<FieldInstance>() as u64
    }

    /// Its plants as the GPU's copy holds them once written, up to the highest held.
    #[cfg(test)]
    pub(super) fn image(&self) -> &[FieldInstance] {
        &self.image
    }

    /// A range of `count` plants (more than none): the lowest hole that holds them, else past the highest plant
    /// held; `None` if neither has room, which leaves it [`Self::full`].
    pub(super) fn take(&mut self, count: u32) -> Option<u32> {
        if self.full {
            return None;
        }
        let hole = self.holes.iter().find(|&(_, &length)| length >= count).map(|(&at, &length)| (at, length));
        if let Some((at, length)) = hole {
            self.holes.remove(&at);
            if length > count {
                self.holes.insert(at + count, length - count);
            }
            self.hole_plants -= count;
            return Some(at);
        }
        let top = self.image.len() as u32;
        if u64::from(top) + u64::from(count) > u64::from(self.capacity) {
            self.full = true;
            return None;
        }
        self.image.resize((top + count) as usize, FieldInstance::default());
        Some(top)
    }

    /// Frees the `count` plants at `at`, a range [`Self::take`] gave: nothing is written.
    pub(super) fn free(&mut self, at: u32, count: u32) {
        if self.full || count == 0 {
            return;
        }
        let (mut start, mut end) = (at, at + count);
        self.hole_plants += count;
        if let Some((&before, &length)) = self.holes.range(..start).next_back()
            && before + length == start
        {
            self.holes.remove(&before);
            start = before;
        }
        if let Some(length) = self.holes.remove(&end) {
            end += length;
        }
        if end as usize == self.image.len() {
            // The highest plants freed: the top comes down to the hole's start.
            self.hole_plants -= end - start;
            self.image.truncate(start as usize);
        } else {
            self.holes.insert(start, end - start);
        }
    }

    /// Writes `plants` at `at`, a range [`Self::take`] gave them.
    pub(super) fn write(&mut self, at: u32, plants: &[FieldInstance]) {
        let range = at..at + plants.len() as u32;
        self.image[range.start as usize..range.end as usize].copy_from_slice(plants);
        if self.whole {
            return;
        }
        if self.writes.len() == MAX_WRITES {
            self.whole = true;
            self.writes.clear();
        } else {
            self.writes.push(range);
        }
    }

    /// Starts a lay-out of `plants` plants: no plant held, at least a quarter more room than they need (a power
    /// of two, never less than it was), and the whole written at the next flush. Each cell's plants follow
    /// with [`Self::append`].
    pub(super) fn lay_out(&mut self, plants: u32) {
        let room = plants.saturating_add(plants / 4).max(MIN_CAPACITY).checked_next_power_of_two();
        self.capacity = self.capacity.max(room.unwrap_or(1 << 31));
        self.image.clear();
        self.holes.clear();
        self.hole_plants = 0;
        self.writes.clear();
        (self.whole, self.full) = (true, false);
    }

    /// Lays `plants` out past the highest plant held, in a lay-out: where they start.
    pub(super) fn append(&mut self, plants: &[FieldInstance]) -> u32 {
        let at = self.image.len() as u32;
        self.image.extend_from_slice(plants);
        at
    }

    /// Hands what's to write to the GPU's copy to `write`, as byte offsets and bytes, and forgets it: the whole
    /// buffer up to its highest plant after a lay-out or where the copy was just made (`made`), else each range
    /// written since, in order, merged where they meet or overlap. Nothing for nothing held.
    pub(super) fn flush(&mut self, made: bool, mut write: impl FnMut(u64, &[u8])) {
        let stride = size_of::<FieldInstance>();
        if std::mem::take(&mut self.whole) || made {
            self.writes.clear();
            if !self.image.is_empty() {
                write(0, bytemuck::cast_slice(&self.image));
            }
            return;
        }
        self.writes.sort_unstable_by_key(|range| range.start);
        let mut ranges = self.writes.drain(..);
        let Some(mut merged) = ranges.next() else { return };
        // A range written and then freed from the top since lies past it now: what's left of it is sent.
        let mut send = |range: Range<u32>| {
            let plants = self.image.get(range.start as usize..range.end as usize);
            let plants = plants.unwrap_or_else(|| self.image.get(range.start as usize..).unwrap_or_default());
            if !plants.is_empty() {
                write(u64::from(range.start) * stride as u64, bytemuck::cast_slice(plants));
            }
        };
        for range in ranges {
            if range.start <= merged.end {
                merged.end = merged.end.max(range.end);
            } else {
                send(std::mem::replace(&mut merged, range));
            }
        }
        send(merged);
    }
}
