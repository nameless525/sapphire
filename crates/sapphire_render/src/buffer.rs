//! GPU buffer helpers: a buffer that grows geometrically, writes staged through the frame's
//! staging belt, and a range allocator for sharing one buffer between owners that come and go.

use std::ops::Range;

use sapphire_rhi::wgpu;

/// Growth of one buffer or a collection, since creation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GrowthStats {
    pub replacements: u32,
    pub submissions: u32,
}

impl std::ops::Add for GrowthStats {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            replacements: self.replacements + other.replacements,
            submissions: self.submissions + other.submissions,
        }
    }
}

impl std::iter::Sum for GrowthStats {
    fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {
        iter.fold(Self::default(), std::ops::Add::add)
    }
}

/// A buffer that is replaced by a larger one when it runs out of room. Whoever binds it must
/// rebuild bind groups when [`GrowableBuffer::reserve`] reports a replacement.
#[derive(Debug)]
pub(crate) struct GrowableBuffer {
    buffer: wgpu::Buffer,
    label: &'static str,
    usage: wgpu::BufferUsages,
    max_size: u64,
    /// What it was made to hold: the least [`Self::floor`] gives back to.
    initial: u64,
    /// Times the buffer was replaced by a larger one (rule R9 stats).
    growths: GrowthStats,
}

impl GrowableBuffer {
    /// `max_size` is the largest buffer the device allows for this use (buffer size, or
    /// binding size for storage buffers).
    pub(crate) fn new(
        device: &wgpu::Device,
        label: &'static str,
        usage: wgpu::BufferUsages,
        capacity: u64,
        max_size: u64,
    ) -> Self {
        // COPY_DST for queue writes, COPY_SRC to carry contents over when growing.
        let usage = usage | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
        let initial = capacity.min(max_size);
        let buffer = create(device, label, usage, initial);
        Self { buffer, label, usage, max_size, initial, growths: GrowthStats::default() }
    }

    /// The size of this buffer at its floor holding `needed` bytes (M5 D9): the room growing from
    /// empty would reach, at the growth step [`Self::reserve`] takes (powers of two), and never less
    /// than it was made with.
    pub(crate) fn floor(&self, needed: u64) -> u64 {
        allocated(needed.next_power_of_two().max(self.initial).min(self.max_size))
    }

    /// Replaces the buffer with one at [`Self::floor`] for `needed` bytes, empty, and returns the old
    /// one, whose contents the caller copies over and then retires: frames already submitted may be
    /// reading it. Bind groups that hold the old buffer must be rebuilt.
    pub(crate) fn replace_at_floor(&mut self, device: &wgpu::Device, needed: u64) -> wgpu::Buffer {
        let floor = create(device, self.label, self.usage, self.floor(needed));
        tracing::debug!(target: crate::LOG_TARGET, label = self.label, capacity = floor.size(), "gave GPU buffer back");
        std::mem::replace(&mut self.buffer, floor)
    }

    pub(crate) fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    pub(crate) fn max_size(&self) -> u64 {
        self.max_size
    }

    /// Whether `needed` bytes are within [`Self::max_size`], so [`Self::reserve`] can make room
    /// for them. Owners admit work by it before changing any state (review RA-004): what doesn't
    /// fit is left out or waits, and nothing is written past the buffer's end.
    pub(crate) fn fits(&self, needed: u64) -> bool {
        needed <= self.max_size
    }

    /// How many items of `item_bytes` fit within [`Self::max_size`].
    pub(crate) fn max_items(&self, item_bytes: u64) -> u64 {
        self.max_size / item_bytes
    }

    pub(crate) fn growths(&self) -> GrowthStats {
        self.growths
    }

    /// Whether [`Self::reserve`] of `needed` bytes would replace the buffer, copying what it keeps.
    pub(crate) fn grows(&self, needed: u64) -> bool {
        needed > self.buffer.size()
    }

    /// A new buffer of this one's label and use that holds at most `max_size` bytes, starting at
    /// `capacity`, for tests of a full one. Bind groups that hold this one must be rebuilt.
    #[cfg(test)]
    pub(crate) fn limited(&self, device: &wgpu::Device, capacity: u64, max_size: u64) -> Self {
        Self::new(device, self.label, self.usage, capacity.min(max_size), max_size)
    }

    /// Ensures room for `needed` bytes, copying the first `keep` bytes into the new buffer if it
    /// has to grow. Returns `true` when the buffer was replaced. `needed` must [fit](Self::fits):
    /// debug builds assert it, and release builds clamp, leaving the buffer too small.
    pub(crate) fn reserve(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        needed: u64,
        keep: u64,
    ) -> bool {
        debug_assert!(
            needed <= self.max_size,
            "{} needs {needed} bytes, limit {}",
            self.label,
            self.max_size
        );
        if needed <= self.buffer.size() {
            return false;
        }
        let capacity = needed.max(self.buffer.size() * 2).next_power_of_two().min(self.max_size);
        let grown = create(device, self.label, self.usage, capacity);
        if keep > 0 {
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(self.label) });
            encoder.copy_buffer_to_buffer(&self.buffer, 0, &grown, 0, keep);
            queue.submit([encoder.finish()]);
            self.growths.submissions += 1;
        }
        tracing::debug!(target: crate::LOG_TARGET, label = self.label, capacity, "grew GPU buffer");
        self.buffer = grown;
        self.growths.replacements += 1;
        true
    }
}

/// A buffer holding `contents` from its making, for what's written once (the effect meshes' shapes, a probe
/// grid): mapped at creation and filled, as `wgpu::util::DeviceExt::create_buffer_init` fills one, except on a
/// lost device, whose buffers are invalid and can't be mapped: there it's left unwritten rather than panicking
/// (that helper unwraps the mapping, and the `shipping` profile aborts on a panic, so `clippy.toml` forbids it).
/// What's made on a lost device is thrown away with it, as `ui`'s quad indices are (M4 H4). Its size is
/// `contents`' rounded up to whole words, at least one.
pub(crate) fn filled(
    device: &wgpu::Device,
    label: Option<&str>,
    contents: &[u8],
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    let size = (contents.len() as u64)
        .next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
        .max(wgpu::COPY_BUFFER_ALIGNMENT);
    let buffer =
        device.create_buffer(&wgpu::BufferDescriptor { label, size, usage, mapped_at_creation: true });
    if let Ok(mut mapped) = buffer.slice(..).get_mapped_range_mut() {
        mapped.slice(..contents.len()).copy_from_slice(contents);
    }
    buffer.unmap();
    buffer
}

/// Copies `bytes` to `target` at `offset` through the staging belt, as part of `encoder`.
/// Empty writes are skipped. `offset` and the length must be multiples of 4. On a lost device nothing
/// is written ([`staged`]).
pub(crate) fn stage(
    belt: &mut wgpu::util::StagingBelt,
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::Buffer,
    offset: u64,
    bytes: &[u8],
) {
    let Some(size) = wgpu::BufferSize::new(bytes.len() as u64) else { return };
    if let Some(mut view) = staged(belt, encoder, target, offset, size) {
        view.copy_from_slice(bytes);
    }
}

/// `size` bytes of the staging belt, mapped for the caller to fill, with their copy to `target` at
/// `offset` recorded by `encoder`: what `StagingBelt::write_buffer` hands out, by the same allocation and
/// copy, except on a lost device. There the belt's buffers, open, mapped again or made new, are invalid
/// and can't be mapped, and `write_buffer` panics (which the `shipping` profile makes an abort, so
/// `clippy.toml` forbids it); this gives `None`, and nothing is written. Allocating doesn't panic there:
/// a buffer made on a lost device is only invalid. `offset` must be a multiple of 4, as for `write_buffer`.
pub(crate) fn staged(
    belt: &mut wgpu::util::StagingBelt,
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::Buffer,
    offset: u64,
    size: wgpu::BufferSize,
) -> Option<wgpu::BufferViewMut> {
    assert!(
        offset.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT),
        "a staged write's offset {offset} is not whole words"
    );
    let alignment = wgpu::BufferSize::new(wgpu::COPY_BUFFER_ALIGNMENT).expect("not 0");
    let slice = belt.allocate(size, alignment);
    encoder.copy_buffer_to_buffer(slice.buffer(), slice.offset(), target, offset, size.get());
    slice.get_mapped_range_mut().ok()
}

/// Hands out ranges of a buffer, in whatever unit its owner counts in, first fit, and takes them
/// back, merging free neighbors. The buffer itself is the owner's: [`Self::end`] says how much of
/// it is in use.
#[derive(Debug, Default)]
pub(crate) struct RangeAllocator {
    /// Free ranges below `end`, sorted, never adjacent to each other or to `end`.
    free: Vec<Range<u32>>,
    end: u32,
}

impl RangeAllocator {
    /// Ranges filling `0..end` with no gaps between them, as a compaction leaves them.
    pub(crate) fn packed(end: u32) -> Self {
        Self { free: Vec::new(), end }
    }

    /// The start of a new range of `len` units: the first free range that fits, or the end. An
    /// empty range takes no room: it starts at 0.
    pub(crate) fn allocate(&mut self, len: u32) -> u32 {
        self.try_allocate(len).expect("allocations fit u32 units")
    }

    /// [`Self::allocate`], or `None` if the range would end past `u32::MAX` units.
    pub(crate) fn try_allocate(&mut self, len: u32) -> Option<u32> {
        if len == 0 {
            return Some(0);
        }
        if let Some(index) = self.free.iter().position(|range| range.len() as u32 >= len) {
            let range = &mut self.free[index];
            let start = range.start;
            range.start += len;
            if range.start == range.end {
                self.free.remove(index);
            }
            return Some(start);
        }
        let start = self.end;
        self.end = start.checked_add(len)?;
        Some(start)
    }

    /// Returns `start..start + len`, which [`Self::allocate`] handed out.
    pub(crate) fn free(&mut self, start: u32, len: u32) {
        if len == 0 {
            return;
        }
        let end = start + len;
        debug_assert!(end <= self.end, "{start}..{end} was never allocated");
        let index = self.free.partition_point(|range| range.start < start);
        debug_assert!(
            self.free.get(index).is_none_or(|next| end <= next.start)
                && index.checked_sub(1).is_none_or(|before| self.free[before].end <= start),
            "{start}..{end} is already free"
        );
        let mut range = start..end;
        if let Some(next) = self.free.get(index).filter(|next| next.start == end) {
            range.end = next.end;
            self.free.remove(index);
        }
        if let Some(before) = index.checked_sub(1).filter(|&before| self.free[before].end == start) {
            range.start = self.free[before].start;
            self.free.remove(before);
        }
        let index = self.free.partition_point(|free| free.start < range.start);
        if range.end == self.end {
            // Free space at the end returns to the end, so a later allocation can grow there.
            self.end = range.start;
        } else {
            self.free.insert(index, range);
        }
    }

    /// One past the last unit in use: what the buffer must hold.
    pub(crate) fn end(&self) -> u32 {
        self.end
    }
}

fn create(device: &wgpu::Device, label: &str, usage: wgpu::BufferUsages, capacity: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: allocated(capacity),
        usage,
        mapped_at_creation: false,
    })
}

/// The size a buffer asked to hold `capacity` bytes is made: bindings can't be empty, and copies need
/// 4-byte multiples.
fn allocated(capacity: u64) -> u64 {
    capacity.max(16).next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_are_reused_first_fit_and_merge_when_freed() {
        let mut ranges = RangeAllocator::default();
        let [a, b, c, d] = [10, 20, 30, 5].map(|len| ranges.allocate(len));
        assert_eq!(([a, b, c, d], ranges.end()), ([0, 10, 30, 60], 65));

        ranges.free(b, 20);
        assert_eq!(ranges.allocate(25), 65, "too big for the hole");
        assert_eq!(ranges.allocate(15), 10, "first fit");
        assert_eq!(ranges.allocate(5), 25, "the rest of the hole");
        assert_eq!(ranges.free, []);

        // Freeing neighbors merges them into one range.
        ranges.free(a, 10);
        ranges.free(25, 5);
        ranges.free(10, 15);
        assert_eq!((ranges.free.len(), ranges.free.first()), (1, Some(&(0..30))));
        assert_eq!(ranges.allocate(30), 0);
    }

    #[test]
    fn freeing_the_last_ranges_shrinks_the_end() {
        let mut ranges = RangeAllocator::default();
        let [a, b, c] = [4, 4, 4].map(|len| ranges.allocate(len));
        ranges.free(b, 4);
        ranges.free(c, 4);
        assert_eq!((ranges.end(), ranges.free.len()), (4, 0), "b merged into c, and both into the end");
        ranges.free(a, 4);
        assert_eq!(ranges.end(), 0);
        assert_eq!(ranges.allocate(7), 0);
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn work_fits_up_to_the_limit() {
        use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc};
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        let buffer = GrowableBuffer::new(gpu.device(), "test", wgpu::BufferUsages::STORAGE, 64, 1024);
        assert_eq!([1023, 1024, 1025].map(|needed| buffer.fits(needed)), [true, true, false]);
        assert_eq!([192, 1024, 1025].map(|item| buffer.max_items(item)), [5, 1, 0]);
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn preserving_growth_submits_copies_only_for_populated_streams() {
        use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc};
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        let (device, queue) = (gpu.device(), gpu.queue());
        let streams = [5u8, 7].map(|value| {
            let mut buffer = GrowableBuffer::new(device, "stream", wgpu::BufferUsages::VERTEX, 16, 64);
            assert!(buffer.reserve(device, queue, 32, 0));
            queue.write_buffer(buffer.buffer(), 0, &[value; 8]);
            assert!(buffer.reserve(device, queue, 64, 8));
            queue.write_buffer(buffer.buffer(), 8, &[value + 1; 8]);
            assert!(!buffer.reserve(device, queue, 64, 16));
            buffer
        });
        let growths: GrowthStats = streams.iter().map(GrowableBuffer::growths).sum();
        assert_eq!(growths, GrowthStats { replacements: 4, submissions: 2 });
        let output = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 32,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        for (i, stream) in streams.iter().enumerate() {
            encoder.copy_buffer_to_buffer(stream.buffer(), 0, &output, i as u64 * 16, 16);
        }
        queue.submit([encoder.finish()]);
        output.map_async(wgpu::MapMode::Read, .., |result| result.expect("read"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let bytes = output.get_mapped_range(..).expect("mapped");
        assert_eq!(bytes[..], [[5; 8], [6; 8], [7; 8], [8; 8]].concat());
    }

    /// A write through the belt on a lost device, whose buffers are all invalid then: into a chunk still
    /// open, a chunk given back and mapped again, and a chunk made new. None panics, on any thread, nor
    /// does handing the chunks back after, as a frame's uploads pass does.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_staged_write_on_a_lost_device_panics_nothing() {
        use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc};
        // A panic on any thread aborts a shipped build.
        let panics = crate::panics::Panics::count();
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        let device = gpu.device();
        let usage = wgpu::BufferUsages::COPY_DST;
        let target = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 256,
            usage,
            mapped_at_creation: false,
        });
        let encoder = || device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let belt = || wgpu::util::StagingBelt::new(device.clone(), 1024);
        let bytes = [7_u8; 64];
        let wait = || device.poll(wgpu::PollType::wait_indefinitely());
        // Open: a chunk written into, not finished.
        let (mut open, mut open_encoder) = (belt(), encoder());
        stage(&mut open, &mut open_encoder, &target, 0, &bytes);
        // Free: a chunk submitted, given back and mapped again, waiting for the next write.
        let (mut free, mut free_encoder) = (belt(), encoder());
        stage(&mut free, &mut free_encoder, &target, 0, &bytes);
        free.finish();
        gpu.queue().submit([free_encoder.finish()]);
        free.recall();
        wait().expect("poll");
        // Fresh: no chunk yet, so the write makes one.
        let mut fresh = belt();
        let open_chunks = |belt: &wgpu::util::StagingBelt| format!("{belt:?}").contains("active_chunks: 1");
        assert_eq!([open_chunks(&open), open_chunks(&free), open_chunks(&fresh)], [true, false, false]);

        device.destroy();
        let _ = wait();
        assert!(gpu.is_lost());
        for (belt, mut encoder) in
            [(&mut open, open_encoder), (&mut free, encoder()), (&mut fresh, encoder())]
        {
            stage(belt, &mut encoder, &target, 64, &bytes);
            belt.finish_and_recall_on_submit(&encoder);
            gpu.queue().submit([encoder.finish()]);
        }
        let _ = wait();
        assert_eq!(panics.so_far(), 0, "a panic on some thread around the lost device");
    }

    #[test]
    fn empty_ranges_take_no_room() {
        let mut ranges = RangeAllocator::default();
        let a = ranges.allocate(4);
        assert_eq!((ranges.allocate(0), ranges.end()), (0, 4));
        ranges.free(0, 0);
        ranges.free(a, 4);
        assert_eq!((ranges.end(), ranges.free.len()), (0, 0));
    }
}
