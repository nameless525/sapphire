//! Delayed GPU counters. Only a recorded copy may map, and only once the renderer knows it submitted
//! that frame. A late mapping keeps its own slot (and the draw metadata that goes with it) until read.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use sapphire_rhi::wgpu;

const FREE: u8 = 0;
const COPIED: u8 = 1;
const MAPPING: u8 = 2;
const MAPPED: u8 = 3;

#[derive(Debug, Default)]
struct Flight {
    frame: u64,
    state: Arc<AtomicU8>,
}

impl Flight {
    fn free(&self) -> bool {
        self.state.load(Ordering::Acquire) == FREE
    }

    fn copied(&self) {
        debug_assert!(self.free());
        self.state.store(COPIED, Ordering::Release);
    }

    /// Only this callback can release a mapping in flight. A skipped frame can discard a recorded
    /// copy, but never a previous frame's mapping. On failure there is nothing to read or unmap.
    fn settle(&self, submitted: bool) -> Option<impl FnOnce(bool) + use<>> {
        if self.state.load(Ordering::Acquire) != COPIED {
            return None;
        }
        if !submitted {
            self.state.store(FREE, Ordering::Release);
            return None;
        }
        self.state.store(MAPPING, Ordering::Release);
        let state = Arc::clone(&self.state);
        Some(move |ok| state.store(if ok { MAPPED } else { FREE }, Ordering::Release))
    }

    /// Always release the mapping, even when a newer frame has already come back.
    fn collect(&self, latest: u64, read: impl FnOnce(), unmap: impl FnOnce()) {
        if self.state.load(Ordering::Acquire) == MAPPED {
            if self.frame > latest {
                read();
            }
            unmap();
            self.state.store(FREE, Ordering::Release);
        }
    }
}

/// One counter's readback ring. The counter supplies its per-frame data and decodes its own bytes.
#[derive(Debug)]
pub(crate) struct Readbacks<T> {
    slots: Vec<Slot<T>>,
    current: Option<usize>,
    frames: u64,
}

#[derive(Debug)]
pub(crate) struct Slot<T> {
    pub(crate) buffer: wgpu::Buffer,
    pub(crate) data: T,
    flight: Flight,
}

impl<T> Slot<T> {
    /// Called from the pass recording the last copy, before submission is known.
    pub(crate) fn copied(&self) {
        self.flight.copied();
    }
}

impl<T: Default> Readbacks<T> {
    pub(crate) fn new(device: &wgpu::Device, count: usize, label: &str, size: u64) -> Self {
        let slots = (0..count)
            .map(|_| Slot {
                buffer: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                data: T::default(),
                flight: Flight::default(),
            })
            .collect();
        Self { slots, current: None, frames: 0 }
    }

    pub(crate) fn settle(&mut self, submitted: bool) {
        for slot in &self.slots {
            if let Some(done) = slot.flight.settle(submitted) {
                slot.buffer.map_async(wgpu::MapMode::Read, .., move |result| done(result.is_ok()));
            }
        }
    }

    /// Decode only successful, newer samples. A full ring skips this frame without waiting on the GPU.
    pub(crate) fn begin(
        &mut self,
        mut latest: u64,
        mut decode: impl FnMut(u64, &T, &[u8]),
    ) -> Option<&mut T> {
        for slot in &self.slots {
            slot.flight.collect(
                latest,
                || {
                    if let Ok(bytes) = slot.buffer.get_mapped_range(..) {
                        latest = slot.flight.frame;
                        decode(latest, &slot.data, &bytes);
                    }
                },
                || slot.buffer.unmap(),
            );
        }
        self.frames += 1;
        self.current = self.slots.iter().position(|slot| slot.flight.free());
        let slot = &mut self.slots[self.current?];
        slot.flight.frame = self.frames;
        Some(&mut slot.data)
    }

    pub(crate) fn current(&self) -> Option<&Slot<T>> {
        Some(&self.slots[self.current?])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unsubmitted_copy_and_a_failed_map_release_without_a_read() {
        let slot = Flight::default();
        assert!(slot.settle(true).is_none(), "no copy recorded");
        slot.copied();
        assert!(slot.settle(false).is_none());
        assert!(slot.free());
        slot.copied();
        slot.settle(true).unwrap()(false);
        assert!(slot.free());
        slot.collect(0, || panic!("failed read"), || panic!("failed unmap"));
    }

    #[test]
    fn a_late_readback_stays_busy_then_unmaps_without_replacing_the_newer_frame() {
        let ring = [1, 2, 3].map(|frame| Flight { frame, ..Flight::default() });
        let [late, recent, failed] = ring.each_ref().map(|slot| {
            slot.copied();
            slot.settle(true).unwrap()
        });
        assert!(!ring.iter().any(Flight::free), "saturated");
        assert!(ring[0].settle(false).is_none(), "a skipped frame cannot cancel a previous map");
        assert!(!ring[0].free());
        failed(false);
        assert!(ring[2].free());
        recent(true);
        assert!(!ring[1].free());
        let mut latest = 0;
        ring[1].collect(latest, || latest = ring[1].frame, || {});
        assert_eq!(latest, 2);
        ring[1].copied();
        late(true);
        let mut unmapped = false;
        ring[0].collect(latest, || panic!("stale frame"), || unmapped = true);
        assert!(unmapped && ring[0].free());
        assert!(!ring[1].free(), "the older callback cannot release another copy");
    }
}
