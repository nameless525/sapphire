//! Staging a raise's new levels off the frame's thread, across frames (M6 J4): the half of a raise that
//! [`crate::Renderer::stage_raise`] hands an IO worker and [`crate::Renderer::land_raise`] finishes on a later
//! frame. M5's raise wrote its levels into the staging belt on the frame's thread, and on an update that raises
//! that copy was about half the streamer's time and its p95 (m6-handoff.md, "The streamer's CPU row").
//!
//! - **Who writes.** A worker of the job system's async compute pool (`sapphire_jobs::spawn_async`), which J3
//!   starts as `WorkerKind::Io`, at the default class: no class of its own. It copies the levels, each row spaced
//!   as a buffer copy wants it, into one mapped buffer, which it takes from the free buffers the frame handed it or,
//!   with none large enough, makes, so a fresh buffer's zero-fill (wgpu clears memory it maps at creation) is the
//!   worker's too. The copy itself stays one core's, as M5's measurement asked: splitting it across the compute
//!   pool was measured slower.
//! - **Who lands.** The frame's thread, on the first update that finds the worker done: it unmaps the buffer,
//!   makes the new texture, records the copies and rebinds, as a raise on the frame did, so the texture is swapped
//!   on the frame its copies are recorded and submitted ahead of the next frame's work.
//! - **A lost device.** The worker reads the live lost flag (`GpuContext::lost_flag`) before it makes or maps a
//!   buffer, and a buffer it can't map (made on a device lost meanwhile) is a dropped raise. A loss while it writes
//!   is safe only because wgpu-core keeps a mapped buffer's memory until the buffer is dropped, even once the loss
//!   destroys it: wgpu-core 30's `Buffer::destroy` holds a buffer mapped at the time in `destroyed_while_mapped`.
//!   **Recheck that on every wgpu upgrade** (`lost_frames`' `a_device_lost_while_a_raise_stages_drops_it_whole`
//!   holds a worker mid-write across a loss by [`gate`]). The frame never unmaps or copies from a buffer once the
//!   flag is set: the raise is dropped whole, and the texture stays at its old top. A worker that fails otherwise
//!   (a map refused, a panic caught) drops its raise too, and the streamer stages it again.
//! - **Buffers are reused.** A buffer whose copies were submitted is mapped again once the GPU has read it, as the
//!   belt's are, and goes back to the free buffers, up to four of the frame's raise budgets' bytes of them
//!   ([`RaiseStager::set_budget`]), all let go after [`QUIET_FRAMES`] frames that stage nothing. Every buffer the
//!   stager holds, free, writing or being copied from, counts at its real size in `staging_bytes`.
//! - **A raise staged again** (more levels come while it writes, or what's left of one a lower dropped) cancels the
//!   one before. The cancelled job stops at its next level, or before it makes or maps a buffer, and its buffer goes
//!   back to the free ones; the new raise keeps the first one's frame, so `landed_frames` counts the picture's wait
//!   from its first staging.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use sapphire_assets::texture_level::TextureLevel;
use sapphire_assets::{AssetId, CpuResident};
use sapphire_rhi::wgpu;

use crate::LOG_TARGET;
use crate::texture::{StagedLevel, write_rows};

/// Where a raise writes its new levels into staging (M6 J4; the sandbox's `--raise-staging`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RaiseStaging {
    /// On the frame's thread, through the renderer's staging belt, and the texture raised at once
    /// ([`crate::Renderer::raise_texture`]): M5's raise, which the arm keeps exactly.
    Frame,
    /// By an IO worker, across frames, the texture raised on the frame that finds it done
    /// ([`crate::Renderer::stage_raise`], [`crate::Renderer::land_raise`]).
    #[default]
    Worker,
}

/// What [`crate::Renderer::land_raise`] found of a raise staged off the frame's thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RaiseLanding {
    /// Its levels are still being written: the texture is as it was.
    Writing,
    /// The texture is raised, its copies recorded.
    Landed,
}

/// The least a staging buffer a worker makes holds: a 512-texel BC7 or ASTC 4×4 texture's level 0, the level the Mobile
/// tier raises most. A larger raise makes one of the next power of two, so the free buffers come in few sizes, and a
/// raise of 128 KiB or more holds at most twice its bytes (a smaller one holds the 256 KiB).
const STAGING_SIZE: u64 = 256 << 10;

/// Frames without a raise staged after which the free staging buffers are let go: five seconds at 60 frames a second.
pub(crate) const QUIET_FRAMES: u32 = 300;

/// The longest a capture's finishing waits on a worker's word before it drops the raise: a level's copy takes
/// milliseconds, so only a stuck pool reaches it.
const WAIT_BOUND: Duration = Duration::from_secs(30);

/// A raise staged and not yet landed.
#[derive(Debug)]
pub(crate) struct InFlight {
    pub(crate) id: AssetId,
    ticket: u64,
    /// The texture's top when it was staged: it lands only on a texture still there.
    pub(crate) from_top: u32,
    /// Where its levels lie in the buffer.
    pub(crate) levels: Vec<StagedLevel>,
    /// The levels' bytes.
    pub(crate) written: u64,
    /// The frame it was first staged on: that of the raise it was staged again over, if any.
    pub(crate) frame: u64,
    /// The buffer's own bytes, at its real size: the free one it takes, or the one its worker makes.
    held: u64,
    state: State,
    /// Set when it's cancelled: its worker stops at the next level.
    cancel: Arc<AtomicBool>,
}

#[derive(Debug)]
enum State {
    Writing,
    /// Cancelled while its worker wrote: its buffer goes back to the free ones when the worker is done.
    Cancelled,
    Written(wgpu::Buffer),
    /// The device was lost, or the buffer couldn't be mapped.
    Dropped,
}

/// A worker's word on a raise: the buffer holding its levels, or `None` if it dropped it.
struct Written {
    ticket: u64,
    buffer: Option<wgpu::Buffer>,
}

/// What [`RaiseStager::take`] found for a texture.
#[derive(Debug)]
pub(crate) enum Taken {
    Nothing,
    Writing,
    Written(InFlight, wgpu::Buffer),
    Dropped,
}

/// The raises staged off the frame's thread, and the buffers they write into.
#[derive(Debug)]
pub(crate) struct RaiseStager {
    device: wgpu::Device,
    lost: Arc<AtomicBool>,
    in_flight: Vec<InFlight>,
    tickets: u64,
    /// Mapped buffers for the next raises, and their bytes.
    free: Vec<wgpu::Buffer>,
    free_bytes: u64,
    /// The most bytes of free buffers kept ([`Self::set_budget`]), and the frames since a raise was staged.
    free_cap: u64,
    quiet: u32,
    /// Buffers whose copies the open encoder recorded: mapped again once it's submitted.
    recorded: Vec<wgpu::Buffer>,
    /// The bytes of buffers recorded or mapping again: neither free nor a raise's.
    out_bytes: u64,
    /// Buffers the workers made since the stager was, for the counters and the tests of their reuse.
    made: Arc<AtomicU64>,
    /// The raises cancelled since the last frame, each texture's with the frame it was first staged on: a raise
    /// staged again over one keeps its frame ([`Self::stage`]).
    cancelled: Vec<(AssetId, u64)>,
    /// Every remap returns its charge. Only a successful one returns a reusable buffer.
    remapped_to: mpsc::Sender<(u64, Option<wgpu::Buffer>)>,
    remapped: mpsc::Receiver<(u64, Option<wgpu::Buffer>)>,
    written_to: mpsc::Sender<Written>,
    written: mpsc::Receiver<Written>,
}

impl RaiseStager {
    pub(crate) fn new(device: &wgpu::Device, lost: Arc<AtomicBool>) -> Self {
        let (remapped_to, remapped) = mpsc::channel();
        let (written_to, written) = mpsc::channel();
        Self {
            device: device.clone(),
            lost,
            in_flight: Vec::new(),
            tickets: 0,
            free: Vec::new(),
            free_bytes: 0,
            free_cap: 4 * STAGING_SIZE,
            quiet: 0,
            recorded: Vec::new(),
            out_bytes: 0,
            made: Arc::default(),
            cancelled: Vec::new(),
            remapped_to,
            remapped,
            written_to,
            written,
        }
    }

    /// Hands `data`, the levels `levels` places, to an IO worker to write into staging, for the raise of texture
    /// `id` from top `from_top`, staged on frame `frame`. A raise staged for `id` already is cancelled first. Returns
    /// whether it's staged again over one cancelled since the last frame, whose first frame it keeps.
    pub(crate) fn stage(
        &mut self,
        id: AssetId,
        from_top: u32,
        levels: Vec<StagedLevel>,
        data: Vec<CpuResident<TextureLevel>>,
        frame: u64,
    ) -> bool {
        self.cancel(id);
        let over = self.cancelled.iter().position(|&(cancelled, _)| cancelled == id);
        let first = over.map(|at| self.cancelled.swap_remove(at).1);
        let frame = first.unwrap_or(frame);
        self.take_written();
        self.take_remapped();
        let staged: u64 = levels.iter().map(StagedLevel::bytes).sum();
        let written = data.iter().map(|level| level.view().data().len() as u64).sum();
        // The smallest free buffer that holds it, or none, for the worker to make one.
        let buffer = (self.free.iter().enumerate())
            .filter(|(_, buffer)| buffer.size() >= staged)
            .min_by_key(|(_, buffer)| buffer.size())
            .map(|(index, _)| index)
            .map(|index| self.free.swap_remove(index));
        let held = match &buffer {
            Some(buffer) => {
                self.free_bytes -= buffer.size();
                buffer.size()
            }
            None => buffer_size(staged),
        };
        self.quiet = 0;
        self.tickets += 1;
        let ticket = self.tickets;
        let cancel = Arc::new(AtomicBool::new(false));
        let job = Job {
            device: self.device.clone(),
            lost: Arc::clone(&self.lost),
            cancel: Arc::clone(&cancel),
            made: Arc::clone(&self.made),
            buffer,
            size: staged,
            levels: levels.clone(),
            data,
        };
        self.in_flight.push(InFlight {
            id,
            ticket,
            from_top,
            levels,
            written,
            frame,
            held,
            state: State::Writing,
            cancel,
        });
        let to = self.written_to.clone();
        sapphire_jobs::spawn_async(move || {
            // A worker always answers, so no raise waits for ever on a panic it caught.
            let buffer = std::panic::catch_unwind(AssertUnwindSafe(|| job.run())).ok().flatten();
            let _ = to.send(Written { ticket, buffer });
        });
        first.is_some()
    }

    /// The raise staged for `id`: still writing (waiting for its worker if `wait`), written, or dropped. A raise
    /// written or dropped is taken out.
    pub(crate) fn take(&mut self, id: AssetId, wait: bool) -> Taken {
        self.take_written();
        let find = |stager: &Self| {
            stager
                .in_flight
                .iter()
                .position(|raise| raise.id == id && !matches!(raise.state, State::Cancelled))
        };
        let Some(mut index) = find(self) else { return Taken::Nothing };
        while wait && matches!(self.in_flight[index].state, State::Writing) {
            // Every worker answers (`stage`), so this waits for one raise's copy, or a stuck pool's bound.
            let Ok(written) = self.written.recv_timeout(WAIT_BOUND) else {
                tracing::warn!(target: LOG_TARGET, %id, "a raise's staging didn't finish in time: dropped");
                self.in_flight[index].state = State::Cancelled;
                self.in_flight[index].cancel.store(true, Ordering::Release);
                return Taken::Nothing;
            };
            self.answer(written);
            index = find(self).expect("only the frame's thread takes a raise out");
        }
        if matches!(self.in_flight[index].state, State::Writing) {
            return Taken::Writing;
        }
        let mut raise = self.in_flight.swap_remove(index);
        match std::mem::replace(&mut raise.state, State::Dropped) {
            State::Written(buffer) => Taken::Written(raise, buffer),
            _ => Taken::Dropped,
        }
    }

    /// Drops the raise staged for `id`, if any: a buffer it wrote goes back to the free ones (mapped still), and one
    /// still being written goes back once it is.
    pub(crate) fn cancel(&mut self, id: AssetId) {
        // A raise cancelled already waits for its worker's answer ([`Self::answer`]): only the live one is dropped.
        let live = |raise: &InFlight| raise.id == id && !matches!(raise.state, State::Cancelled);
        let Some(index) = self.in_flight.iter().position(live) else { return };
        self.in_flight[index].cancel.store(true, Ordering::Release);
        self.cancelled.push((id, self.in_flight[index].frame));
        match std::mem::replace(&mut self.in_flight[index].state, State::Cancelled) {
            State::Writing => {}
            State::Written(buffer) => {
                self.in_flight.swap_remove(index);
                self.keep(buffer);
            }
            State::Cancelled | State::Dropped => {
                self.in_flight.swap_remove(index);
            }
        }
    }

    /// Sets the frame's raise budget, in bytes: the free buffers kept are four budgets' worth of bytes, however many
    /// buffers that is (at least four of the least a worker makes), so a tier that raises little holds little.
    pub(crate) fn set_budget(&mut self, budget: u64) {
        self.free_cap = budget.saturating_mul(4).max(4 * STAGING_SIZE);
        self.take_remapped();
        while self.free_bytes > self.free_cap {
            let Some(buffer) = self.free.pop() else { break };
            self.free_bytes -= buffer.size();
        }
    }

    /// A frame went by: the workers' answers are taken in, and after [`QUIET_FRAMES`] of them with nothing staged,
    /// the free buffers are let go, a cancelled raise's among them.
    pub(crate) fn tick(&mut self) {
        self.take_written();
        self.take_remapped();
        self.cancelled.clear();
        self.quiet = self.quiet.saturating_add(1);
        if self.quiet >= QUIET_FRAMES {
            self.free.clear();
            self.free_bytes = 0;
        }
    }

    /// Notes that the open encoder copies out of `buffer`, unmapped: once it's submitted, it is mapped again for
    /// the next raises ([`Self::submitted`]).
    pub(crate) fn recorded(&mut self, buffer: wgpu::Buffer) {
        self.out_bytes += buffer.size();
        self.recorded.push(buffer);
    }

    /// Gives back a buffer the stage won't copy from after all, still mapped.
    pub(crate) fn give_back(&mut self, buffer: wgpu::Buffer) {
        self.keep(buffer);
    }

    /// The encoder whose copies [`Self::recorded`] noted was submitted: each buffer is mapped again once the GPU
    /// has read it, and comes back to the free ones.
    pub(crate) fn submitted(&mut self) {
        for buffer in self.recorded.drain(..) {
            let to = self.remapped_to.clone();
            let bytes = buffer.size();
            let again = buffer.clone();
            buffer.slice(..).map_async(wgpu::MapMode::Write, move |mapped| {
                let _ = to.send((bytes, mapped.ok().map(|_| again)));
            });
        }
    }

    /// The device is lost: the buffers the dropped encoder copied from ([`Self::recorded`]) go with it, and so do the
    /// free ones and any a mapping brought back, so nothing maps or writes a buffer of the lost device again. A raise
    /// still writing is dropped whole when its worker answers ([`Self::take`]).
    pub(crate) fn let_go(&mut self) {
        self.recorded.clear();
        self.free.clear();
        self.free_bytes = 0;
        self.out_bytes = 0;
        while self.remapped.try_recv().is_ok() {}
    }

    /// Raises staged and not yet landed, cancelled ones still writing among them, and every buffer the stager
    /// holds, at its real size: theirs, the free ones and those being copied from or mapped again.
    pub(crate) fn in_flight(&self) -> (u32, u64) {
        let held: u64 = self.in_flight.iter().map(|raise| raise.held).sum();
        (self.in_flight.len() as u32, held + self.free_bytes + self.out_bytes)
    }

    /// The buffers the workers made since the stager was: a raise that takes a free one makes none.
    pub(crate) fn made(&self) -> u64 {
        self.made.load(Ordering::Acquire)
    }

    /// Takes in what the workers have finished.
    pub(crate) fn take_written(&mut self) {
        while let Ok(written) = self.written.try_recv() {
            self.answer(written);
        }
    }

    fn answer(&mut self, Written { ticket, buffer }: Written) {
        let Some(index) = self.in_flight.iter().position(|raise| raise.ticket == ticket) else { return };
        if matches!(self.in_flight[index].state, State::Cancelled) {
            self.in_flight.swap_remove(index);
            if let Some(buffer) = buffer {
                self.keep(buffer);
            }
            return;
        }
        self.in_flight[index].state = buffer.map_or(State::Dropped, State::Written);
    }

    /// Takes in the buffers the GPU has finished with, mapped again.
    fn take_remapped(&mut self) {
        while let Ok((bytes, buffer)) = self.remapped.try_recv() {
            self.out_bytes = self.out_bytes.saturating_sub(bytes);
            if let Some(buffer) = buffer {
                self.keep(buffer);
            }
        }
    }

    /// Keeps a mapped buffer for the next raises, within the cap ([`Self::set_budget`]), unless the device is lost.
    fn keep(&mut self, buffer: wgpu::Buffer) {
        if !self.lost.load(Ordering::Acquire) && self.free_bytes + buffer.size() <= self.free_cap {
            self.free_bytes += buffer.size();
            self.free.push(buffer);
        }
    }
}

/// A worker's part of a raise: its levels written into a mapped buffer.
struct Job {
    device: wgpu::Device,
    lost: Arc<AtomicBool>,
    /// Set when its raise is cancelled, and the stager's count of the buffers made.
    cancel: Arc<AtomicBool>,
    made: Arc<AtomicU64>,
    /// A free buffer, mapped, that holds `size` bytes, or none, to make one.
    buffer: Option<wgpu::Buffer>,
    size: u64,
    levels: Vec<StagedLevel>,
    data: Vec<CpuResident<TextureLevel>>,
}

impl Job {
    /// The buffer with the levels written, or `None` on a lost device. Cancelled, it stops at the next level, and
    /// hands back the free buffer it took, or makes none.
    fn run(self) -> Option<wgpu::Buffer> {
        profiling::scope!("raise staging");
        // Neither make nor map a buffer once the device is lost. A loss from here on leaves a mapped buffer's memory
        // in place until it's dropped, and one made after it doesn't map.
        if self.lost.load(Ordering::Acquire) {
            return None;
        }
        let cancelled = || self.cancel.load(Ordering::Acquire);
        if cancelled() {
            return self.buffer;
        }
        let buffer = self.buffer.unwrap_or_else(|| {
            self.made.fetch_add(1, Ordering::AcqRel);
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("raise staging"),
                size: buffer_size(self.size),
                usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: true,
            })
        });
        {
            let mut mapped = buffer.slice(..self.size).get_mapped_range_mut().ok()?;
            gate::pass();
            for (level, data) in self.levels.iter().zip(&self.data) {
                if cancelled() {
                    break;
                }
                write_rows(&mut mapped, level.offset as usize, data.view().data(), level.row, level.spaced);
            }
        }
        Some(buffer)
    }
}

/// The size of the buffer a worker makes for `staged` bytes: the least, or the next power of two.
fn buffer_size(staged: u64) -> u64 {
    staged.max(STAGING_SIZE).next_power_of_two()
}

/// A latch a test closes to hold every staging worker mid-write, its buffer mapped, until it opens it again (M6 J4's
/// lost-device test), so a loss lands while a worker writes for certain. Nothing else closes it; open, it costs a
/// worker one atomic load.
#[doc(hidden)]
pub mod gate {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Condvar, Mutex, PoisonError};
    use std::time::Duration;

    static CLOSED: AtomicBool = AtomicBool::new(false);
    static GATE: Mutex<Option<Arc<Gate>>> = Mutex::new(None);

    /// The longest [`Closed::wait_reached`] waits for a worker before it fails the test.
    const REACH_BOUND: Duration = Duration::from_secs(30);

    /// The latch: whether a worker has reached it, and whether it's open.
    #[derive(Debug, Default)]
    pub struct Gate {
        state: Mutex<(bool, bool)>,
        changed: Condvar,
    }

    /// The latch closed, until this is dropped or [`Self::open`]ed: a test that fails between the two still opens it,
    /// so no later worker waits on it.
    #[derive(Debug)]
    pub struct Closed(Arc<Gate>);

    /// Closes the latch: every staging worker from now on waits at it, mapped, until the guard opens it.
    #[must_use = "the latch opens when the guard drops"]
    pub fn close() -> Closed {
        let gate = Arc::new(Gate::default());
        *GATE.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&gate));
        CLOSED.store(true, Ordering::Release);
        Closed(gate)
    }

    impl Closed {
        /// Waits until a worker is held at the latch.
        ///
        /// # Panics
        ///
        /// If none is within 30 seconds: the worker returned before the latch, or never ran.
        pub fn wait_reached(&self) {
            let state = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
            let (_held, waited) = self
                .0
                .changed
                .wait_timeout_while(state, REACH_BOUND, |(reached, _)| !*reached)
                .unwrap_or_else(PoisonError::into_inner);
            assert!(!waited.timed_out(), "no staging worker reached the latch within {REACH_BOUND:?}");
        }

        /// Opens the latch and lets every worker held at it go on.
        pub fn open(self) {}
    }

    impl Drop for Closed {
        fn drop(&mut self) {
            CLOSED.store(false, Ordering::Release);
            *GATE.lock().unwrap_or_else(PoisonError::into_inner) = None;
            self.0.state.lock().unwrap_or_else(PoisonError::into_inner).1 = true;
            self.0.changed.notify_all();
        }
    }

    /// A worker's pass: held while the latch is closed.
    pub(crate) fn pass() {
        if !CLOSED.load(Ordering::Acquire) {
            return;
        }
        let Some(gate) = GATE.lock().unwrap_or_else(PoisonError::into_inner).clone() else { return };
        let mut state = gate.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.0 = true;
        gate.changed.notify_all();
        let _open = gate.changed.wait_while(state, |(_, open)| !*open);
    }
}
