//! The scene held under modal screens (M6 F7): while a packet asks
//! ([`FramePacket::hold_scene`](crate::FramePacket::hold_scene)), the world isn't drawn again under the
//! interface. A game asks while a modal screen is up over a paused fight, where only ambient motion moves.
//!
//! - **The first frame of a hold is drawn whole,** as any frame is, except that post writes its picture into a
//!   texture of the target's size and format made then, rather than into the target, and the interface's pass
//!   puts that picture back before its quads (the `ui` module's "The held frame"). That frame is the hold's.
//! - **Every later frame records the interface's half alone:** its uploads, and the interface's pass over the
//!   held picture, with the insets' pictures it shows. No pass of the world's is recorded: no skinning, shadow,
//!   prepass, main pass, temporal resolve, effects or post. The world's owners take the frame as one that never
//!   ran (the renderer's `settle_last_frame`), so a frame after the hold carries on from the hold's first, as
//!   after a lost frame; what the packets changed meanwhile (instances, poses, a cut) is drawn by it.
//! - **Nor is any of the world prepared,** where the packet shows no inset (whether one redraws is the world's
//!   preparation's to say) and says nothing once: `prepare` prepares the interface alone; nothing is culled,
//!   packed, lit, shadowed or staged for upload ([`HoldStats::unprepared`]). What was freed still goes back to the
//!   device and textures still rise. A held frame's graph ages none of the pool's (`FrameGraph::mark_held`), so
//!   the frame after a long hold makes none again.
//! - **A packet that says something once has the world prepared,** though not drawn (M6 Z3): an instance added,
//!   moved, given another mesh or removed, a pose, a camera cut. Each is said to the renderer in one packet, and
//!   its owners follow it from that packet alone (an instance placed in skinning's buffers and posed, the light
//!   lists of one that moved, the cut temporal AA drops its history at), so a pause a trip ends under draws the
//!   new zone whole when it lifts. A paused world changes none of them, so its still frames stay unprepared.
//! - **A frame draws whole instead,** taking the hold again, where it can't be held as it is: the target's size
//!   changed (which `prepare` knows where its caller said the size first, as a stage does every frame,
//!   [`Renderer::set_target_size`](crate::Renderer::set_target_size); a frame no one said it of finds out at
//!   `record`, with nothing of the world prepared, and draws its interface over black once), an inset draws (a
//!   held one shows its picture), a debug view or debug lines show, the colour-vision view is on, or the tier
//!   changed (as a menu's graphics row changes it). A render scale that moves under a hold changes nothing on
//!   screen, so it takes nothing. The texture stays while the packet asks, and the hold's end frees it: the
//!   display's size at its format's bytes a pixel (4) while a hold keeps it ([`HoldStats::bytes`], the memory
//!   ledger's `held_frame_mib`).
//!
//! The arm is [`RenderSettings::hold_scene`](crate::RenderSettings::hold_scene): off, no packet holds, the
//! held frame's pipeline isn't built, and every frame is drawn as before F7.

use sapphire_rhi::wgpu;

use crate::ui::Ui;

/// The frame graph pass that clears a held frame's target to black where its picture is of another size, which
/// no one said before `prepare` ([`Renderer::set_target_size`](crate::Renderer::set_target_size)): the
/// interface draws over it, that once.
pub const HELD_CLEAR_PASS: &str = "held clear";

/// What holding the scene did on the last recorded frame (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HoldStats {
    /// Whether it put the held picture back under its interface and recorded no pass of the world's.
    pub held: bool,
    /// Whether it drew the world whole and kept what post drew: a hold's first frame.
    pub taken: bool,
    /// Frames held in a row since the hold's picture was taken.
    pub frames: u32,
    /// The passes a held frame recorded: its uploads and the interface's, and none of the world's.
    pub passes: u32,
    /// The held picture's texture, while a hold keeps one.
    pub bytes: u64,
    /// Whether the frame prepared nothing of the world either: a held frame whose packet shows no inset and says
    /// nothing once (no instance delta, pose or cut), which prepares the interface alone.
    pub unprepared: bool,
}

/// Whether the held picture is the hold's: what a frame that ran wrote, and what the last recorded frame wrote
/// before it's known to have run. Apart from the GPU objects, so its rules test without a device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Taking {
    /// Whether a frame that ran wrote it.
    taken: bool,
    /// Whether the last recorded frame wrote it: taken once it's known to have run.
    pending: bool,
}

impl Taking {
    /// The frame just recorded writes it.
    fn write(&mut self) {
        *self = Self { taken: false, pending: true };
    }

    /// What it shows was drawn another way: neither a frame that ran nor one still in flight wrote this hold's
    /// picture (as F7's review found: a tier change between a take and its settle would otherwise keep the old tier's).
    fn retake(&mut self) {
        *self = Self::default();
    }

    /// Whether the last recorded frame ran.
    fn settle(&mut self, ran: bool) {
        self.taken |= ran && self.pending;
        self.pending = false;
    }
}

/// The held picture: a texture of the target's size and format, and the interface's group reading it.
#[derive(Debug)]
struct HeldFrame {
    view: wgpu::TextureView,
    group: wgpu::BindGroup,
    size: (u32, u32),
    taking: Taking,
}

/// The hold's state across frames. See the module docs.
#[derive(Debug, Default)]
pub(crate) struct Hold {
    /// Whether the frame just prepared holds, or takes the hold's picture.
    wants: bool,
    /// Whether the frame just prepared skipped the world's preparation, so it can only hold.
    unprepared: bool,
    /// The size of the target the next frame records to, where its caller said it before `prepare`
    /// ([`Self::expect_target`]): read once, by the next [`Self::holds_unprepared`].
    target: Option<(u32, u32)>,
    frame: Option<HeldFrame>,
    stats: HoldStats,
}

impl Hold {
    /// The frame just prepared: whether its packet `asks` to hold, and whether it can (`wants`). A packet that
    /// stops asking lets the picture go; one that asks of a frame that can't hold (an inset redrawing as a drag
    /// turns it, a debug view) keeps the texture and takes the picture again once it can (a fix after F7's review).
    pub(crate) fn follow(&mut self, asks: bool, wants: bool) {
        let wants = asks && wants;
        if !asks {
            self.frame = None;
            self.stats = HoldStats::default();
        } else if !wants {
            self.retake();
            self.stats.frames = 0;
        }
        self.wants = wants;
        self.unprepared = false;
        self.stats.held = false;
        self.stats.taken = false;
        self.stats.passes = 0;
        self.stats.unprepared = false;
    }

    /// The next frame records to a target of `size`, as its caller says before `prepare`.
    pub(crate) fn expect_target(&mut self, size: (u32, u32)) {
        self.target = Some(size);
    }

    /// Whether a frame can hold before anything of the world is prepared: its packet asks and could hold
    /// (`asks`, as the renderer judges it from the packet and its own settings), the last frame held or took the
    /// picture, a frame that ran took it, and it is of the target's size where the caller said that
    /// ([`Self::expect_target`], read here once): a target of another size draws whole and takes it again.
    pub(crate) fn holds_unprepared(&mut self, asks: bool) -> bool {
        let target = self.target.take();
        asks && self.wants
            && self
                .frame
                .as_ref()
                .is_some_and(|frame| frame.taking.taken && target.is_none_or(|target| target == frame.size))
    }

    /// The frame just prepared skipped the world's preparation ([`Self::holds_unprepared`]): it holds, or, on a
    /// target of another size no one said before `prepare`, records its interface over black.
    pub(crate) fn follow_unprepared(&mut self) {
        self.follow(true, true);
        self.unprepared = true;
        self.stats.unprepared = true;
    }

    /// Whether the frame just prepared skipped the world's preparation.
    pub(crate) fn unprepared(&self) -> bool {
        self.unprepared
    }

    /// Takes the picture again with the next frame that holds: what it shows was drawn another way.
    pub(crate) fn retake(&mut self) {
        if let Some(frame) = &mut self.frame {
            frame.taking.retake();
        }
    }

    /// Whether the frame just prepared, for a target of `size`, records the interface's half alone, over the
    /// picture a frame that ran took.
    pub(crate) fn holds(&self, size: (u32, u32)) -> bool {
        self.wants && self.frame.as_ref().is_some_and(|frame| frame.taking.taken && frame.size == size)
    }

    /// Readies the picture for the frame just prepared to take, for a target of `size` and `format`, unless it
    /// doesn't hold: made at the hold's start, or when the target's size changes. Whether this frame takes it.
    pub(crate) fn take(
        &mut self,
        device: &wgpu::Device,
        ui: &Ui,
        size: (u32, u32),
        format: wgpu::TextureFormat,
    ) -> bool {
        if !self.wants {
            return false;
        }
        if self.frame.as_ref().is_none_or(|frame| frame.size != size) {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("held frame"),
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let Some(group) = ui.held_group(&view) else {
                self.frame = None;
                return false;
            };
            self.frame = Some(HeldFrame { view, group, size, taking: Taking::default() });
            self.stats.bytes = bytes(size, format);
        }
        self.frame.as_mut().expect("made above").taking.write();
        self.stats.taken = true;
        self.stats.frames = 0;
        true
    }

    /// The picture and the interface's group reading it, while a frame takes or shows it.
    pub(crate) fn picture(&self) -> Option<(&wgpu::TextureView, &wgpu::BindGroup)> {
        self.frame.as_ref().filter(|_| self.wants).map(|frame| (&frame.view, &frame.group))
    }

    /// Counts a held frame. The renderer counts the passes it records.
    pub(crate) fn held(&mut self) {
        self.stats.held = true;
        self.stats.frames += 1;
    }

    /// Whether the last recorded frame ran, before anything of the next is prepared: a picture it took is
    /// the hold's only if it did.
    pub(crate) fn settle(&mut self, ran: bool) {
        if let Some(frame) = &mut self.frame {
            frame.taking.settle(ran);
        }
    }

    pub(crate) fn stats(&self) -> HoldStats {
        self.stats
    }
}

/// The picture's bytes at `size` in `format`: its texel block's, the target's formats' 4.
fn bytes(size: (u32, u32), format: wgpu::TextureFormat) -> u64 {
    let texel = format.block_copy_size(None).unwrap_or(4);
    u64::from(size.0) * u64::from(size.1) * u64::from(texel)
}

#[cfg(test)]
mod gpu_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// With nothing to draw it with, a hold takes nothing; asked or not, `holds` needs a picture that ran.
    #[test]
    fn a_hold_needs_a_picture_a_frame_that_ran_took() {
        let mut hold = Hold::default();
        hold.follow(true, true);
        assert!(!hold.holds((4, 4)), "no picture yet");
        hold.settle(true);
        assert!(!hold.holds((4, 4)));
        hold.follow(false, true);
        assert_eq!(hold.stats(), HoldStats::default());
    }

    /// A take frame's picture is the hold's once that frame is known to have run; a retake between the two
    /// (a tier change landing after the take) leaves it the hold's never, nor one that didn't run (a fix after F7's
    /// review).
    #[test]
    fn a_picture_is_the_holds_once_its_frame_ran_and_nothing_retook_it() {
        let mut taking = Taking::default();
        taking.write();
        taking.settle(true);
        assert!(taking.taken, "a take that ran");
        taking.write();
        taking.settle(false);
        assert!(!taking.taken, "a take that was lost");
        taking.write();
        taking.retake();
        taking.settle(true);
        assert_eq!(taking, Taking::default(), "taken again: the frame that wrote it drew the tier left");
    }

    #[test]
    fn the_pictures_bytes_are_its_formats() {
        assert_eq!(bytes((4, 2), wgpu::TextureFormat::Rgba8UnormSrgb), 32);
        assert_eq!(bytes((4, 2), wgpu::TextureFormat::Rgba16Float), 64);
    }
}
