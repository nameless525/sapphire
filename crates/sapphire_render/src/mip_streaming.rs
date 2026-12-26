//! Raising and lowering textures a level at a time (M5 M4, m5-plan §3 "Mip streaming"): the renderer's
//! half of what [`crate::Renderer::raise_texture`] and [`crate::Renderer::lower_texture`] do beyond making
//! the new texture ([`GpuTexture::raised`], [`GpuTexture::lowered`]).
//!
//! - **Off the frame's passes.** A raise or a lower runs between frames, where the app hands it the levels
//!   it loaded. Its copies go into an encoder of their own, submitted once, ahead of the next frame's
//!   ([`MipStreaming::submit`], at the top of [`crate::Renderer::prepare`]), and the new levels go with
//!   them, copied from a staging belt of its own whose buffers stay mapped and are reused (M5 M5; a queue
//!   write maps a fresh staging buffer each time, whose pages cost more to touch than the copy): no pass
//!   records any of it, and a frame lost before it ran still finds the new texture whole.
//! - **A budget a frame.** A frame may write so many bytes by raising ([`crate::Renderer::set_mip_budget`]):
//!   the app raises while [`crate::Renderer::may_raise`] says they fit, and the first raise always does,
//!   however large, as the asset server's upload budget lets one asset through.
//! - **The old texture goes when no frame reads it.** Materials bind the new one at once
//!   ([`crate::materials::Materials::rebind`]), so no frame prepared after a raise draws with the old, and
//!   it waits as freed meshes and materials do (the `retire` module) for the last frame that may read it:
//!   the one the copies are submitted with, which comes after every frame that drew it.
//! - **Nothing maps on a lost device.** The belt's buffers can't be mapped once the device is lost (wgpu
//!   panics on that, and a shipped build aborts), so the live flag (`GpuContext::lost_flag`), not the one
//!   `prepare` read, refuses a raise, and the copies and staging of raises made before the loss are dropped
//!   unsubmitted: nothing draws again, as with the mesh pool's uploads.
//! - **Off the frame's thread** (M6 J4, the `raise_staging` module). A raise may instead be staged: its new levels
//!   written into staging by an IO worker over one or more frames, and the texture raised on the frame that finds
//!   them written, with the same copies a raise on the frame records. The frame's budget counts its bytes when it's
//!   staged.
//! - **Counters** (rule R9, [`MipStreamingStats`]): raises, lowers and bytes since the last frame was
//!   prepared, the raises staged off the thread and the frames those that landed took, and what waits to be let
//!   go of: the old textures, and the new levels' staging, which the GPU reads by the same frame, with what the
//!   workers are writing (M6 X2, the memory ledger's rows).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use sapphire_assets::texture_level::TextureLevel;
use sapphire_assets::{AssetId, CpuResident};
use sapphire_rhi::wgpu;

use crate::raise_staging::{RaiseStager, Taken};
use crate::retire::Retiring;
use crate::texture::{GpuTexture, StagedLevel};

/// Bytes a frame may write by raising textures until [`crate::Renderer::set_mip_budget`] sets another: the
/// asset server's desktop upload budget, so a level it hands over in a frame is written in that frame.
pub const DEFAULT_MIP_BUDGET: u64 = 16 << 20;

/// Each staging buffer raises write their levels through (M5 M5): a 2K BC7 or ASTC 4×4 texture's level 0. The
/// belt keeps a few and reuses them; a larger level gets a buffer of its own, which the belt keeps too.
const STAGING_CHUNK: u64 = 4 << 20;

/// Raises and lowers: what they made and wrote between the last two prepared frames, what waits for its
/// frames, and the budget (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MipStreamingStats {
    /// Textures raised: each a new texture, of one level more or several. Raises staged off the frame's thread
    /// count here on the frame they land.
    pub raises: u32,
    /// Raises handed to an IO worker to stage (M6 J4), and of the raises, those that landed after it: with the
    /// frames each took from its staging to its landing, summed and the most.
    pub staged: u32,
    pub landed: u32,
    pub landed_frames: u32,
    pub landed_frames_worst: u32,
    /// Raises staged and not yet landed.
    pub in_flight: u32,
    /// Staging buffers the workers made this frame, none of them free to reuse (M6 J4).
    pub staging_made: u32,
    /// Of [`Self::staged`], raises staged again over one still in flight that was cancelled this frame: more levels
    /// come while it wrote, what's left of one a lower dropped, or one unstaged by a new version of a staged level or
    /// its unload (M6 J4). Each redoes its worker's copy.
    pub staging_restaged: u32,
    /// Textures lowered.
    pub lowers: u32,
    /// Bytes of levels written by the raises: what [`Self::budget`] holds.
    pub bytes_written: u64,
    /// Bytes of kept levels the raises and lowers copied, on the GPU.
    pub bytes_copied: u64,
    /// Materials' group 3 made again to bind the new textures.
    pub rebinds: u32,
    /// Textures replaced and let go of, now that no frame can read them.
    pub retired: u32,
    /// Textures replaced and still waiting for the last frame that may read them, and their bytes: the
    /// moment a raise holds the old texture beside the new one.
    pub retiring: u32,
    pub retiring_bytes: u64,
    /// Bytes of the staging belt the raises took whose copies the GPU may not have made yet (M6 X2): each
    /// level's rows spaced to a buffer copy's alignment (`GpuTexture::staged_bytes`), read by the frame the
    /// old texture waits for. The belt keeps its buffers for the next raises, in 4 MiB chunks or a level's
    /// own, so what it holds is at least the most this has read, rounded up to its chunks; wgpu 30 doesn't
    /// say more. With them, every buffer the workers' raises hold (M6 J4), at its real size: those being written
    /// or not yet landed, those being copied from or mapped again, and the free ones kept for the next raises.
    pub staging_bytes: u64,
    /// The bytes a frame may write by raising.
    pub budget: u64,
}

/// How a texture was replaced, for [`MipStreaming::replaced`]'s counters.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Replaced {
    /// Raised on the frame's thread, writing `written` bytes of levels through `staged` bytes of the belt.
    Raised {
        written: u64,
        staged: u64,
    },
    /// Raised from a staging buffer a worker wrote, `frames` frames after it was staged; its bytes counted then,
    /// and its buffer by the stager until it comes back ([`RaiseStager`]), so nothing more here.
    Landed {
        frames: u64,
    },
    Lowered,
}

/// What raises and lowers leave for the renderer: their copies to submit, the textures they replaced, and
/// their counters.
#[derive(Debug)]
pub(crate) struct MipStreaming {
    /// Copies recorded since the last submission.
    encoder: Option<wgpu::CommandEncoder>,
    /// The raises' new levels, on their way to the copies `encoder` records (`GpuTexture::raised`), and the frames
    /// since the frame's raise last wrote through it: after `QUIET_FRAMES` of them its chunks are let go, so the
    /// worker's arm, which never writes through it, holds none.
    staging: wgpu::util::StagingBelt,
    belt_quiet: u32,
    device: wgpu::Device,
    /// The raises staged off the frame's thread (M6 J4), and the buffers it had made at the last frame's count.
    stager: RaiseStager,
    made_counted: u64,
    /// Textures replaced, until no frame can be reading them, with the bytes the raise that replaced each
    /// staged, which the same frame reads.
    retired: Retiring<(GpuTexture, u64)>,
    retired_bytes: u64,
    staged_bytes: u64,
    budget: u64,
    /// What the counters read since the last prepared frame.
    frame: MipStreamingStats,
    /// The device's lost flag (`GpuContext::lost_flag`).
    lost: Arc<AtomicBool>,
}

impl MipStreaming {
    pub(crate) fn new(device: &wgpu::Device, lost: Arc<AtomicBool>) -> Self {
        Self {
            encoder: None,
            staging: wgpu::util::StagingBelt::new(device.clone(), STAGING_CHUNK),
            belt_quiet: 0,
            device: device.clone(),
            stager: RaiseStager::new(device, Arc::clone(&lost)),
            made_counted: 0,
            retired: Retiring::default(),
            retired_bytes: 0,
            staged_bytes: 0,
            budget: DEFAULT_MIP_BUDGET,
            frame: MipStreamingStats::default(),
            lost,
        }
    }

    /// Whether the device is lost now: then nothing may map the belt's buffers.
    pub(crate) fn lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }

    /// The encoder the next copies go into.
    pub(crate) fn encoder(&mut self, device: &wgpu::Device) -> &mut wgpu::CommandEncoder {
        self.encoder.get_or_insert_with(|| {
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("mip streaming") })
        })
    }

    /// The staging the next raise writes its levels through, and the encoder its copies go into.
    pub(crate) fn writes(
        &mut self,
        device: &wgpu::Device,
    ) -> (&mut wgpu::util::StagingBelt, &mut wgpu::CommandEncoder) {
        self.encoder(device);
        self.belt_quiet = 0;
        let encoder = self.encoder.as_mut().expect("just made");
        (&mut self.staging, encoder)
    }

    /// Submits the copies recorded since the last submission, if any, and readies their staging to be
    /// reused once the GPU has read it. On a lost device it drops them instead.
    pub(crate) fn submit(&mut self, queue: &wgpu::Queue) {
        let encoder = self.encoder.take();
        if self.lost() {
            self.stager.let_go();
            return;
        }
        let Some(encoder) = encoder else { return };
        self.staging.finish();
        queue.submit([encoder.finish()]);
        // A submit can deliver device loss. Release the charges and avoid remapping either belt.
        if self.lost() {
            self.stager.let_go();
        } else {
            self.staging.recall();
            self.stager.submitted();
        }
    }

    /// Hands a raise of texture `id`, whose top is `from_top`, to an IO worker to stage (M6 J4): `data`, its new
    /// levels, which `levels` places in a buffer, on frame `frame`. Its bytes count against this frame's budget, but
    /// for `charged` of them, counted by an earlier frame's (a raise staged again).
    pub(crate) fn stage(
        &mut self,
        id: AssetId,
        from_top: u32,
        levels: Vec<StagedLevel>,
        data: Vec<CpuResident<TextureLevel>>,
        charged: u64,
        frame: u64,
    ) {
        self.frame.staged += 1;
        let bytes = data.iter().map(|level| level.view().data().len() as u64).sum::<u64>();
        self.frame.bytes_written += bytes.saturating_sub(charged);
        if self.stager.stage(id, from_top, levels, data, frame) {
            self.frame.staging_restaged += 1;
        }
    }

    /// The raise staged for `id` ([`RaiseStager::take`]).
    pub(crate) fn take_staged(&mut self, id: AssetId, wait: bool) -> Taken {
        self.stager.take(id, wait)
    }

    /// Drops the raise staged for `id`, if any.
    pub(crate) fn cancel_staged(&mut self, id: AssetId) {
        self.stager.cancel(id);
    }

    /// Notes that the open encoder copies a landed raise's levels out of `buffer`, unmapped.
    pub(crate) fn copies_from(&mut self, buffer: wgpu::Buffer) {
        self.stager.recorded(buffer);
    }

    /// Gives back a staged raise's buffer, mapped still, that nothing will copy from.
    pub(crate) fn give_back(&mut self, buffer: wgpu::Buffer) {
        self.stager.give_back(buffer);
    }

    /// Counts a raise or a lower (`how`) that copied `copied` and rebound `rebinds` materials, and keeps `old`,
    /// which it replaced, and the raise's staging until frame `last_read` is finished.
    pub(crate) fn replaced(
        &mut self,
        old: GpuTexture,
        last_read: u64,
        how: Replaced,
        copied: u64,
        rebinds: u32,
    ) {
        let staged = match how {
            Replaced::Raised { written, staged } => {
                self.frame.raises += 1;
                self.frame.bytes_written += written;
                staged
            }
            Replaced::Landed { frames } => {
                let frames = u32::try_from(frames).unwrap_or(u32::MAX);
                self.frame.raises += 1;
                self.frame.landed += 1;
                self.frame.landed_frames = self.frame.landed_frames.saturating_add(frames);
                self.frame.landed_frames_worst = self.frame.landed_frames_worst.max(frames);
                0
            }
            Replaced::Lowered => {
                self.frame.lowers += 1;
                0
            }
        };
        self.frame.bytes_copied += copied;
        self.frame.rebinds += rebinds;
        self.retired_bytes += old.bytes();
        self.staged_bytes += staged;
        self.retired.push(last_read, (old, staged));
    }

    /// Lets go of the textures no frame up to `finished` was the last to read.
    pub(crate) fn release_finished(&mut self, finished: u64) {
        while let Some((old, staged)) = self.retired.pop_finished(finished) {
            self.retired_bytes -= old.bytes();
            self.staged_bytes -= staged;
            self.frame.retired += 1;
        }
    }

    /// Replaced textures still waiting for frames.
    pub(crate) fn retiring(&self) -> usize {
        self.retired.len()
    }

    /// Whether a raise writing `bytes` fits what's left of this frame's budget: the first always does.
    pub(crate) fn may_write(&self, bytes: u64) -> bool {
        self.frame.bytes_written == 0 || self.frame.bytes_written + bytes <= self.budget
    }

    pub(crate) fn set_budget(&mut self, bytes: u64) {
        self.budget = bytes;
        self.stager.set_budget(bytes);
    }

    pub(crate) fn pause_next_staging(&mut self) -> crate::staging_gate::Closed {
        self.stager.pause_next()
    }

    /// The staging buffers the workers' raises made since the renderer was (M6 J4's tests of their reuse).
    pub(crate) fn staging_made(&self) -> u64 {
        self.stager.made()
    }

    /// The raises staged and not yet landed, cancelled ones still writing among them, once the workers' answers are
    /// taken in (M6 J4's tests).
    pub(crate) fn staging_in_flight(&mut self) -> u32 {
        self.stager.take_written();
        self.stager.in_flight().0
    }

    /// The counters since the last prepared frame, which start again from here.
    pub(crate) fn take_stats(&mut self) -> MipStreamingStats {
        // A frame: staging nobody wrote through for a while is let go (M6 J4).
        self.stager.tick();
        self.belt_quiet = self.belt_quiet.saturating_add(1);
        if self.belt_quiet == crate::raise_staging::QUIET_FRAMES && self.encoder.is_none() {
            self.staging = wgpu::util::StagingBelt::new(self.device.clone(), STAGING_CHUNK);
        }
        let (in_flight, writing) = self.stager.in_flight();
        let made = self.stager.made();
        let staging_made = u32::try_from(made.saturating_sub(self.made_counted)).unwrap_or(u32::MAX);
        self.made_counted = made;
        let stats = MipStreamingStats {
            in_flight,
            staging_made,
            retiring: self.retired.len() as u32,
            retiring_bytes: self.retired_bytes,
            staging_bytes: self.staged_bytes + writing,
            budget: self.budget,
            ..self.frame
        };
        self.frame = MipStreamingStats::default();
        stats
    }
}
