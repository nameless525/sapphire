//! Bringing streamed textures to the top the stage wants of them, a level at a time (M5 M4, m5-plan §3
//! "Mip streaming").
//!
//! A large texture is cooked as a tail and a level asset for each level above it
//! (`sapphire_assets::texture`'s "Tails"). What loads a texture as a dependency, a material, loads its tail
//! alone, so a material is ready, and draws, once its textures' tails are. [`TextureLevels`] is what the
//! stage then does for each texture on the renderer:
//!
//! - **What it wants.** A top for each texture: the one asked for ([`crate::Content::want_texture_top`],
//!   M5's seam) or, until something asks, level 0, the whole texture, while a material on the renderer
//!   binds it; its tail's own top once none does, so its levels go back and its tail can go too.
//! - **Raising.** It loads the levels between the texture's top and the wanted one through the asset
//!   server, holding their handles, keeps each as it arrives ([`sapphire_assets::Upload::keep`]), and,
//!   once the levels just above the texture's top have come, raises it by them, several at once as one new
//!   texture ([`Renderer::raise_texture`]), as the renderer's budget for the frame allows
//!   ([`Renderer::may_raise`]). The renderer rebinds the materials that hold it.
//! - **Lowering.** A wanted top under the texture's lowers it at once ([`Renderer::lower_texture`]), and
//!   the levels it dropped go back to the server ([`AssetServer::unload`]): a level is uploaded once, so
//!   one the server still held as uploaded would never come again. The rule both ways is that a level is
//!   on the GPU, or kept on its way there, exactly while this holds a handle to it, and a level the server
//!   lets go of takes the texture under it.
//! - **Hot reload.** A level's new version is written over the one on the GPU
//!   ([`Renderer::rewrite_texture_level`]); a tail's of the same shape is written in place by the stage, and
//!   one of another shape makes a new texture, whose levels are asked for again ([`TextureLevels::reshaped`]).
//!
//! It runs at the end of [`crate::Content::update`], after the frame's uploads, within the renderer's
//! budget for raising, which is the renderer's own: the asset server's upload budget admits a level's bytes
//! to the frame, and this one its copy into a new texture. A capture, which must see every texture whole,
//! finishes them before each frame ([`crate::Content::finish_texture_levels`]).
//!
//! # The streamer (M5 M5)
//!
//! With streaming on ([`crate::Content::set_texture_streaming`]) the top wanted of each texture comes from
//! what the views draw rather than from its being bound:
//!
//! - **What the views read.** The renderer's estimate ([`Renderer::texture_coverage`]) bounds how finely
//!   the last frame read each texture; the finest level it can read, less [`MARGIN`], is the texture's
//!   need. With every need resident a frame is the frame with whole textures. A texture a material binds
//!   in a slot that never streams ([`sapphire_render::texture_streams`]: ramps, the face's shadow map,
//!   masks, matcaps, the sky's maps), or one held whole ([`crate::Content::keep_textures_whole`]: the
//!   party, an inset's or a timeline's framed characters), needs level 0. One the views didn't read needs
//!   only its tail.
//! - **Raise promptly, lower lazily.** The top held follows a finer need at once; it follows a coarser one
//!   only once the need, less a further [`LOWER_SLACK`] of a level, has stayed coarser for [`LOWER_AFTER`]
//!   estimates, and then to the finest of them. A camera resting on a level's threshold changes nothing.
//! - **The pool is hard.** What the textures hold, tails and levels, on the GPU and on their way, never
//!   passes the pool ([`TextureStreaming::pool`]). Where the tops held would, the streamer plans coarser
//!   ones, a level at a time, lowering first what's wanted least: a texture the views stopped reading, the
//!   longest unseen first; then a top held finer than its need, the widest surplus first, which costs nothing
//!   on screen, so no texture goes under its need while another holds more than its own (M5 Z2); then the one
//!   lowered least below its top held, so blur spreads a level at a time;
//!   then, of two alike, the one it lowered last frame; then the one read most coarsely (by its top held,
//!   never the need, which follows every estimate); then the largest. A texture held whole goes last. What
//!   it can't afford stays wanted, as debt.
//! - **The pool's plan remembers.** A texture the pool held coarser than its top stays at that plan: it
//!   rises only while the pool keeps room for another such level beside the plan, and only once every texture
//!   it ranks as more wanted has risen (one held whole goes last, also here), or once [`LOWER_AFTER`]
//!   estimates have passed and it tries its top again, losing ties to those it didn't lower. So a need
//!   wobbling across a level under a binding pool never swaps two textures' levels from frame to frame. Its
//!   levels still go back to the server as it lowers: one the server kept would be found ready and never
//!   handed over again, and keeping it here would take the pool's room as the GPU's level did.
//! - **A frame's work is bounded.** Each frame starts loading the levels of at most [`MAX_STARTS`]
//!   textures and the tier's raise budget in bytes ([`TextureStreaming::raise`], within the server's upload
//!   budget), the widest gap between top and need first, then the nearest; one held whole goes first and at
//!   a high priority, outside the count. It raises within the same budget (the renderer's
//!   [`Renderer::set_mip_budget`]) and lowers at most [`MAX_LOWERS`] textures, the greatest rank first; a
//!   level starts only if it fits the pool beside what the textures hold once the frame's lowers are done,
//!   so lowers that wait their turn never take the pool past its bound.
//! - **What it costs** is the streamer's work and the renderer's estimate, which the stage asks for at the
//!   top of its loading ([`Renderer::estimate_texture_coverage`]): both are timed
//!   ([`TextureStreamingStats::time`], [`TextureStreamingStats::coverage_time`]), against spec §3.2's
//!   streaming row.
//! - **Debt.** A texture is in debt while its top is coarser than its need; its debt is the frames it has
//!   been, which [`TextureStreamingStats`] reports with the levels raised and lowered and the bytes held.
//! - **Waits** ([`TextureWaits`], m5-plan exit test 2). A wait starts when a texture is needed finer than it
//!   held at the last update and ends when its debt is paid; its length in frames goes to a fixed histogram
//!   (0 to 31, and 32 or more) where the debt resets. The exit test reads every wait
//!   ([`TextureStreamingStats::all_waits`]): a surface the pool holds coarser is blurred all the same. Each
//!   wait has a kind that says why it was long: the pool held it at some frame
//!   ([`TextureStreamingStats::pool_waits`]), or it waited only for its levels
//!   ([`TextureStreamingStats::waits`]). Waits still open are counted at each update with the longest of
//!   them, so a texture starved for good shows. The histograms add up from the renderer's first update or
//!   the last [`crate::Content::start_texture_waits_over`] (the bench calls it at each phase's start); a wait
//!   open across it lands after it, with its whole length. They take no bytes a texture beyond a flag and
//!   the top last counted (and, since M6 J4, a `u32` for its GPU top while a raise is staged), and a branch a
//!   texture an update.
//! - **A capture that streams** ([`crate::CaptureTextures::Settled`]) brings each texture to the plan for the
//!   frame drawn before, unbudgeted, before it draws: what a player sees once streaming settles.
//!
//! # The streamer's CPU (M6 J4)
//!
//! - **Idle textures may be skipped** ([`StreamerWalk::Skip`], an arm: since M6 J4b the default walks every
//!   texture, the skip killed by its line). A texture at its plan, out of debt, with no level asked for, come,
//!   lost or being staged, whose choice another estimate like the last would leave as it is (no lowering counting
//!   down, no pool's plan remembered), is idle: no update's walk visits it, and the sums the plan and the count
//!   read keep its share. Whatever could change it wakes it first: an estimate that reads it at other levels, or
//!   reads it now and didn't then or the other way round (the update's one pass over the estimate's list against
//!   the last), a material binding it or letting it go, an ask, an arrival, a level or tail unloaded or reshaped,
//!   its being held whole or let go, and a plan over the pool, which wakes every texture.
//!   An unread idle texture's count of estimates unseen catches up as it wakes, the only field an estimate moves.
//!   Every choice is the walk's over every texture ([`StreamerWalk::All`], the default), update for update: a
//!   recorded walk holds the two in step.
//! - **A raise's copy is staged off the frame's thread** ([`RaiseStaging::Worker`], the default): an IO worker
//!   writes the levels into staging ([`Renderer::stage_raise`]), and a later update raises the texture by them
//!   ([`Renderer::land_raise`]), as a raise on the frame did at once; their bytes count against the frame's
//!   budget when they're staged. A raise in flight is dropped when the texture lowers or the plan lets its levels
//!   go, and a capture's unbudgeted finishing waits for one and raises on the frame. The plan reads a raise in
//!   flight as landed; the count doesn't: its texture stays in debt, its wait open, until the raise lands, so the
//!   waits and debts say what the player sees. Each wait ends up to a landing later than on the frame's arm, never
//!   sooner, and waits the frame's arm closes within a landing of the next one opening run together as one, so
//!   the histograms can count fewer, longer waits; a raise's frames in flight count as raise-budget holds.
//! - **Counters:** the textures the last update walked and skipped ([`TextureStreamingStats::walked`]), and the
//!   renderer's own for the raises staged and landed ([`sapphire_render::MipStreamingStats`]).

use std::collections::{BTreeMap, HashMap};

use sapphire_assets::texture::TextureDesc;
use sapphire_assets::texture_level::{ArchivedTextureLevel, TextureLevel};
use sapphire_assets::{
    AssetId, AssetKind, AssetServer, AssetSlot, CpuResident, Handle, LoadPriority, LoadState, Upload,
    UploadError,
};
use sapphire_render::texture::GpuTexture;
use sapphire_render::{
    DEFAULT_MIP_BUDGET, RaiseLanding, RaiseStaging, Renderer, StreamedTops, TextureCoverage,
    TextureCoverageFrame,
};
use sapphire_time::Stopwatch;

use crate::LOG_TARGET;
use crate::content::Held;

/// Levels taken off the estimate's finest level before it's a need: room for the GPU's own rounding of
/// the level it reads, so the picture is the whole textures' (the readback tests).
pub(crate) const MARGIN: f32 = 0.5;

/// A further share of a level a need must be coarser by before the top held is lowered to it.
pub(crate) const LOWER_SLACK: f32 = 0.5;

/// Estimates a need must stay coarser than the top held before it's lowered: a second and a half at 60
/// frames a second.
pub(crate) const LOWER_AFTER: u32 = 90;

/// Textures a frame may start loading levels for, at most.
pub(crate) const MAX_STARTS: usize = 16;

/// Textures a frame may lower, at most: a lower makes a texture and records its copies, about 3 µs on an M5,
/// so a frame's lowers stay near 0.1 ms, and the 300 a jump into a full pool asks for take ten frames. The
/// rest wait their turn, the most wanted lowered first, and what the pool can't hold yet doesn't start.
pub(crate) const MAX_LOWERS: usize = 32;

/// Levels a texture can have above its smallest, for [`Wanted::lowered_at`]: a side of 32,768 texels.
const MAX_LEVELS: usize = 16;

/// Updates within which a level raised again after it was lowered off counts as churn
/// ([`TextureStreamingStats::reraised_bytes`]): five seconds at 60 frames a second (M5 Z2).
pub const RERAISE_WITHIN: u32 = 300;

/// Bytes of levels a frame may raise while a zone arrives under its wipe, in place of the tier's raise budget
/// (M5 Z2): nothing is on screen to hitch, so the first view's levels come as fast as the mesh pool gives
/// back what the last zone held under the same wipe, 64 MiB a frame. The asset server's upload budget still
/// bounds what a frame starts.
pub const ARRIVAL_RAISE: u64 = 64 << 20;

/// Updates (frames) with a fresh estimate, at most, that a zone's arrival waits for its textures to be at their plan
/// (M5 Z2); a frame that draws no world estimates nothing, so a pause over the arrival doesn't count (M6 Z3). Past it the
/// wipe lifts with them where they are, counted ([`ArrivalWaits::held_to_bound`]) and logged, so no streamer
/// fault keeps a player on a wipe. 300 is twice what the slowest tier's asset server needs to upload its whole
/// pool at its upload budget (Mobile-High's 600 MiB at 4 MiB a frame, 150 frames; a desktop's 2,560 MiB at 16
/// MiB, 160): five seconds at 60 frames a second, ten at 30.
pub const ARRIVAL_HOLD: u32 = 300;

/// The raise budget a frame goes at: the tier's, or the wipe's while a zone arrives.
fn raise_budget(streaming: TextureStreaming, arriving: bool) -> u64 {
    if arriving { streaming.raise.max(ARRIVAL_RAISE) } else { streaming.raise }
}

/// Frames past which a wait fails exit test 2's rule ("within 30 frames"), for [`WaitReasons::long`].
pub const LONG_WAIT: u32 = 30;

/// What held a wait for a texture's level longest (M5 Z2), for [`WaitReasons`]: the frame's start budget (its
/// levels not yet asked for: [`MAX_STARTS`], the bytes a frame may start, or the pool's room for them), the
/// loading (asked for, being read, decoded or queued for upload), the raise budget (come, and waiting for the
/// frame's bytes of raises; on the worker arm, [`RaiseStaging::Worker`], also a raise's frames in flight until it
/// lands, M6 J4); or the pool, while the views' needs fit it, or while they want more than it holds. A wait the
/// pool held at any frame is the pool's, of the second kind if the views wanted more at any of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitReason {
    StartBudget,
    Loading,
    RaiseBudget,
    PoolViewsFit,
    PoolViewsOver,
}

impl WaitReason {
    pub const ALL: [Self; 5] =
        [Self::StartBudget, Self::Loading, Self::RaiseBudget, Self::PoolViewsFit, Self::PoolViewsOver];

    /// Its name on the bench's lines.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::StartBudget => "start_budget",
            Self::Loading => "loading",
            Self::RaiseBudget => "raise_budget",
            Self::PoolViewsFit => "pool_views_fit",
            Self::PoolViewsOver => "pool_views_over",
        }
    }
}

/// Completed waits that took a frame or more, by what held them longest ([`WaitReason`], by index), all of them
/// and those over [`LONG_WAIT`] frames; counted as [`TextureWaits`] are, from the same start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WaitReasons {
    pub waited: [u32; 5],
    pub long: [u32; 5],
}

/// Which textures the streamer's update walks (M6 J4; the sandbox's `--streamer-walk`, `dev` builds alone).
/// Every texture is the default since M6 J4b: the skip was killed by its line (under 20% of the textures idle on
/// the budget district's tour); it stays as the `skip` arm, held in step with the walk by the recorded walk's
/// test, so a timed run can price it against the walk over every texture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StreamerWalk {
    /// Every texture, every update: M5's walk, and the default.
    #[default]
    All,
    /// Only the textures with something to do, while streaming (the module docs, "The streamer's CPU").
    Skip,
}

/// How the streamer chooses ([`crate::Content::set_texture_streaming`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureStreaming {
    /// Bytes the textures may hold on the GPU and on their way, tails and levels: the tier's zone texture
    /// pool (spec §3.4, `texture_pool_mib`), unless a run sets another.
    pub pool: u64,
    /// Bytes of levels a frame may write raising textures, and start loading: the tier's
    /// `texture_raise_kib`. The first raise of a frame goes whatever its size.
    pub raise: u64,
}

/// What the streamer did last frame and holds (rule R9), from [`crate::Content::texture_streaming_stats`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextureStreamingStats {
    /// Streaming is on: off, every texture a material binds is wanted whole.
    pub streaming: bool,
    /// The pool, in bytes (0 with streaming off).
    pub pool: u64,
    /// Bytes the textures on the renderer hold, tails and levels, with the levels on their way: never more
    /// than the pool, while streaming, unless the tails alone are ([`Self::tails`]).
    pub resident: u64,
    /// The tails' share of [`Self::resident`]: what the streamer can't lower.
    pub tails: u64,
    /// Textures on the renderer, and those wanted whole whatever the views read.
    pub textures: u32,
    pub held_whole: u32,
    /// Textures whose top is coarser than what the views read, and the most frames one has been.
    pub in_debt: u32,
    pub worst_debt: u32,
    /// Textures the pool keeps coarser than their need: debt that waiting won't pay.
    pub over_pool: u32,
    /// Bytes the textures would hold at their needs, tails and levels: what the views would have the pool
    /// hold (0 with streaming off). Over the pool, the pool binds.
    pub wanted: u64,
    /// Levels raised and lowered this frame, over every texture: the frame's totals, its update's pass and
    /// every pass a capture's or a counting bench's finishing adds ([`crate::Content::finish_texture_levels`]),
    /// not the last pass's.
    pub levels_raised: u32,
    pub levels_lowered: u32,
    /// Textures whose levels this frame started loading, summed over its passes the same way.
    pub started: u32,
    /// Textures waiting to be lowered past [`MAX_LOWERS`].
    pub lowers_waiting: u32,
    /// What the last update's work on levels took on the calling thread: choosing, lowering, asking and
    /// raising, the renderer's copies and writes recorded. With [`Self::coverage_time`] it is what streaming
    /// adds to a frame's CPU (spec §3.2's streaming row).
    pub time: std::time::Duration,
    /// Of [`Self::time`], what the raises took on the renderer: making the textures, copying the levels
    /// into staging, recording the copies and rebinding.
    pub raising: std::time::Duration,
    /// What the renderer's estimate of the last frame's coverage took
    /// ([`Renderer::estimate_texture_coverage`]), at the top of the update, on the calling thread.
    pub coverage_time: std::time::Duration,
    /// Textures the last update's walk visited, and those it skipped as idle (M6 J4, [`StreamerWalk`]): with
    /// [`StreamerWalk::All`], or streaming off, it walks every one.
    pub walked: u32,
    pub skipped: u32,
    /// Waits for a level that the pool never held: a texture needed finer than it held, waiting only for its
    /// levels to load and raise. m5-plan exit test 2's "within 30 frames" reads every wait, these and
    /// [`Self::pool_waits`] together ([`Self::all_waits`]); the kinds say why a wait was long.
    pub waits: TextureWaits,
    /// Waits the pool held at any frame: long because the pool kept the texture coarser, not the loads.
    pub pool_waits: TextureWaits,
    /// What held the completed waits of both kinds longest, counted from the same start (M5 Z2).
    pub reasons: WaitReasons,
    /// Bytes of levels raised from the same start, on the GPU's count, and of them the levels raised again within
    /// [`RERAISE_WITHIN`] updates of being lowered off: the churn, levels traded back and forth (M5 Z2).
    pub raised_bytes: u64,
    pub reraised_bytes: u64,
    /// Updates at which the pool couldn't hold what the streamer can't lower, the tails and what the server
    /// holds beside them, since the streamer started: a pool too small for the content, a configuration error,
    /// logged at its first (M5 Z2). The pool is over by the rest, which no plan can take back.
    pub tails_over_pool: u32,
    /// Waits opened while a zone arrived ([`crate::Content::open_textures_as_arrival`], or a trip's wipe): the
    /// arrival's load, which the wipe covers, counted apart from [`Self::waits`] and [`Self::pool_waits`] and
    /// never in their histograms or [`Self::reasons`] (M5 Z2). Exit test 2 reads "a surface newly in view".
    pub arrival: ArrivalWaits,
}

/// Waits opened while a zone arrived (M5 Z2, [`TextureStreamingStats::arrival`]), counted from the same start
/// as the other waits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArrivalWaits {
    /// Completed, and of them over [`LONG_WAIT`] frames.
    pub completed: u32,
    pub long: u32,
    /// Still open at the last update, and the longest of them, in frames.
    pub open: u32,
    pub longest_open: u32,
    /// The update the first view's textures were first at their plan, ending the arrival a bench opened with
    /// (`Content::end_texture_arrival`); 0 while it hasn't.
    pub arrived_at: u32,
    /// Arrivals, a trip's or a bench's opening, whose textures weren't at their plan after [`ARRIVAL_HOLD`]
    /// updates, so the hold let them go there: a streamer fault, which a run should read as one.
    pub held_to_bound: u32,
}

impl TextureStreamingStats {
    /// Every wait, of both kinds: what exit test 2 reads.
    #[must_use]
    pub fn all_waits(&self) -> TextureWaits {
        let (waits, pool) = (self.waits, self.pool_waits);
        TextureWaits {
            frames: std::array::from_fn(|bin| waits.frames[bin].saturating_add(pool.frames[bin])),
            open: waits.open + pool.open,
            longest_open: waits.longest_open.max(pool.longest_open),
        }
    }
}

/// Bins of [`TextureWaits::frames`]: 0 to 1,023 frames, and the last for 1,024 or more, 17 seconds at 60 frames
/// a second: wide enough that a paced walk's 99th percentile is read, not clamped at the bins' end (M5 Z2).
pub const WAIT_BINS: usize = 1025;

/// Waits of one kind for a texture's level (m5-plan exit test 2). A wait starts at the update a texture is
/// needed finer than it held at the last, and ends at the first its top reaches what it needs, its debt
/// paid; its length is the updates in between it was in debt: 0 when its levels came the same update.
/// Completed waits add up from the renderer's first update, or from the last
/// [`crate::Content::start_texture_waits_over`] (a new renderer starts over too); open ones are counted afresh
/// each update, so a wait open across a start over lands after it, with its whole length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureWaits {
    /// Completed waits by their length in frames: bin `k` for `k`, the last for [`WAIT_BINS`] - 1 or more.
    pub frames: [u32; WAIT_BINS],
    /// Waits still open at the last update, and the longest of them, in frames: one that never ends shows
    /// here.
    pub open: u32,
    pub longest_open: u32,
}

impl Default for TextureWaits {
    fn default() -> Self {
        Self { frames: [0; WAIT_BINS], open: 0, longest_open: 0 }
    }
}

impl TextureWaits {
    /// Waits completed.
    #[must_use]
    pub fn completed(&self) -> u32 {
        self.frames.iter().sum()
    }

    /// The bin of the completed waits' `share` percentile (0.99 for the 99th; nearest rank), `None` with no
    /// waits completed. The last bin, [`WAIT_BINS`] - 1, reads as that many frames or more.
    #[must_use]
    pub fn percentile(&self, share: f64) -> Option<u32> {
        let completed = u64::from(self.completed());
        let rank = ((share.clamp(0.0, 1.0) * completed as f64).ceil() as u64).max(1);
        let mut below = 0;
        (0..WAIT_BINS as u32).find(|&bin| {
            below += u64::from(self.frames[bin as usize]);
            completed > 0 && below >= rank
        })
    }

    /// The bin of the longest completed wait, `None` with none.
    #[must_use]
    pub fn worst(&self) -> Option<u32> {
        (0..WAIT_BINS as u32).rev().find(|&bin| self.frames[bin as usize] > 0)
    }

    fn complete(&mut self, frames: u32) {
        let bin = &mut self.frames[(frames as usize).min(WAIT_BINS - 1)];
        *bin = bin.saturating_add(1);
    }

    fn still_open(&mut self, frames: u32) {
        self.open += 1;
        self.longest_open = self.longest_open.max(frames);
    }
}

/// One texture's state, for the scale views (m5-plan X1), from [`crate::Content::texture_levels`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureLevelState {
    /// The top the views want (0 is the whole texture), the one it has on the GPU, and its tail's.
    pub wanted: u32,
    pub resident: u32,
    pub tail: u32,
    /// Frames its top has been coarser than wanted.
    pub debt: u32,
}

/// What the stage wants of its streamed textures, and holds of their levels, on one renderer.
#[derive(Default)]
pub(crate) struct TextureLevels {
    textures: BTreeMap<AssetId, Wanted>,
    /// Tops asked for ([`crate::Content::want_texture_top`]), which outlast a renderer.
    asked: BTreeMap<AssetId, u32>,
    /// Levels let go of, which go back to the server once nothing here holds them again.
    give_back: Vec<(AssetId, u32)>,
    /// The streamer, while streaming is on; it outlasts a renderer.
    streaming: Option<TextureStreaming>,
    /// The coverage estimate last read ([`sapphire_render::TextureCoverageFrame::frame`]).
    seen: u64,
    stats: TextureStreamingStats,
    /// Scratch, kept so a steady frame allocates nothing.
    order: Vec<(Rank, AssetId)>,
    /// Levels the last [`Self::follow`] raised or lowered, and textures it started loading levels for: none,
    /// and with nothing on its way a capture's finishing is as settled as it gets.
    progress: u32,
    /// Budgeted updates on this renderer, from 1, for when each level was lowered off
    /// ([`Wanted::lowered_at`]).
    updates: u32,
    /// A zone is arriving under its wipe: raises go at [`ARRIVAL_RAISE`] a frame ([`Self::set_arriving`]).
    arriving: bool,
    /// A bench opened as an arrival ([`Self::open_as_arrival`]), until the first view's textures are first at
    /// their plan: arriving all the same.
    opening: bool,
    /// Budgeted updates with a fresh estimate the arrival under way has waited, 0 with none: [`Self::at_plan`] holds
    /// it no longer than [`ARRIVAL_HOLD`]. And [`Self::estimates`] at the last of them.
    arrival_updates: u32,
    arrival_estimates: u32,
    /// Which textures an update walks, and where a raise stages its levels (M6 J4); both outlast a renderer.
    walk: StreamerWalk,
    staging: RaiseStaging,
    /// While the walk skips ([`Self::skipping`]): the textures it visits, every one not idle ([`Wanted::idle`]),
    /// and the idle ones' share of the sums the plan and the count read.
    busy: Busy,
    idle: IdleSums,
    /// Fresh estimates the plan has read: an idle texture the views don't read counts those it slept through as
    /// unseen when it wakes.
    estimates: u32,
    /// The textures the last fresh estimate read, in ID order, while the walk skips: one that's gone from the next
    /// is woken.
    last_read: Vec<AssetId>,
    /// While the walk skips, the textures held whole this frame and the last ([`Self::hold_whole_now`]): only one
    /// that changes is woken.
    whole_now: Vec<AssetId>,
    whole_before: Vec<AssetId>,
    /// Textures whose raise in flight must be dropped, at the next [`Self::follow`]: their staged levels were let go
    /// of where no renderer was at hand.
    cancels: Vec<AssetId>,
    /// Scratch: textures the walk let go of.
    gone: Vec<AssetId>,
}

/// The idle textures' share of an update's sums (M6 J4): what the plan adds of each texture for the bytes it holds
/// and wants, and the count for what's resident.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct IdleSums {
    textures: u32,
    held_whole: u32,
    /// Bytes on the GPU (which is all an idle texture holds), of its tail, and at its need.
    held: u64,
    tails: u64,
    wanted: u64,
}

impl IdleSums {
    fn add(&mut self, idle: &Idle) {
        self.textures += 1;
        self.held_whole += u32::from(idle.held_whole);
        (self.held, self.tails, self.wanted) =
            (self.held + idle.held, self.tails + idle.tails, self.wanted + idle.wanted);
    }

    fn take(&mut self, idle: &Idle) {
        self.textures -= 1;
        self.held_whole -= u32::from(idle.held_whole);
        (self.held, self.tails, self.wanted) =
            (self.held - idle.held, self.tails - idle.tails, self.wanted - idle.wanted);
    }
}

/// An idle texture's share of the sums, as it went idle, and how it catches up as it wakes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Idle {
    held: u64,
    tails: u64,
    wanted: u64,
    held_whole: bool,
    /// The views didn't read it, so each estimate it sleeps through is one more unseen, from estimate `since`.
    unread: bool,
    since: u32,
}

/// What the last fresh estimate read of a texture whose choice follows the views (M6 J4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Reading {
    /// None followed since it took the views' choice: an ask, a hold whole or no material decided it.
    #[default]
    Unknown,
    /// The levels it was read at, its need's and the slack's ([`read_levels`]), or `None` unread.
    Read(Option<(u32, u32)>),
}

/// One texture's levels.
#[derive(Default)]
struct Wanted {
    /// Materials on the renderer that bind the texture.
    users: u32,
    /// Of [`Self::users`], bindings in slots that never stream (M5 M5).
    whole_users: u32,
    /// Held whole this frame ([`crate::Content::keep_textures_whole`]).
    whole_now: bool,
    /// The streamer's choice for it.
    choice: Choice,
    /// Levels asked of the server, held while they're on their way or on the GPU.
    handles: BTreeMap<u32, Handle<TextureLevel>>,
    /// Levels the server handed over, waiting for the levels between them and the texture's top.
    arrived: BTreeMap<u32, Arrived>,
    /// The version of each level above the tail on the GPU.
    written: BTreeMap<u32, Version>,
    /// The deepest level that failed to load or raise: the texture stays under it until its tail changes.
    failed: Option<u32>,
    /// The deepest level the server let go of while it was on the GPU: the texture goes under it.
    lost: Option<u32>,
    /// The update each level was last lowered off (0 for never), by level: what a raise reads to count the
    /// churn ([`TextureStreamingStats::reraised_bytes`]).
    lowered_at: [u32; MAX_LEVELS],
    /// What [`TextureLevels::plan`] read of it on the renderer at its start, and the finest level it held, for
    /// the plan's later passes, which change neither (M5 Z2: each looked them up again); after the walk of
    /// [`TextureLevels::follow`], what it left on the renderer, for the count straight after it.
    shape: Option<Shape>,
    lowest: u32,
    /// Its bytes from each top down, for its whole texture's shape.
    bytes: LevelBytes,
    /// What the last fresh estimate read of it, while its choice follows the views (M6 J4).
    reading: Reading,
    /// Idle, its share of the sums, while the walk skips (M6 J4).
    idle: Option<Idle>,
    /// The top a raise staged off the frame's thread takes it to, until it lands or is dropped (M6 J4).
    staging: Option<u32>,
    /// Its top on the GPU after the walk's last visit: what the count reads for its debt while a raise is staged,
    /// since the player sees the level only once it lands (M6 J4).
    on_gpu: u32,
}

/// A texture's bytes from each top to its tail's end ([`bytes_from`] for every top), summed once for the shape
/// they're for and read by the plan and the count at every update (M5 Z2: each summed its levels again).
#[derive(Clone, Copy, Default)]
struct LevelBytes {
    whole: Option<TextureDesc>,
    from: [u64; MAX_LEVELS + 1],
}

impl LevelBytes {
    /// Sums them for `whole`, unless that's the shape they're for.
    fn follow(&mut self, whole: &TextureDesc) {
        if self.whole == Some(*whole) {
            return;
        }
        let mut from = [0; MAX_LEVELS + 1];
        for level in (0..(whole.mip_level_count as usize).min(MAX_LEVELS)).rev() {
            from[level] = from[level + 1] + whole.level_byte_len(level as u32);
        }
        *self = Self { whole: Some(*whole), from };
    }

    /// The bytes from `top` down, as [`bytes_from`] counts them, of the shape last followed.
    fn from(&self, top: u32) -> u64 {
        match self.whole {
            Some(whole) if whole.mip_level_count as usize > MAX_LEVELS => bytes_from(&whole, top),
            _ => self.from.get(top as usize).copied().unwrap_or(0),
        }
    }
}

/// What the streamer chose for one texture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Choice {
    /// The finest top the views read it at: 0 for one held whole, its tail's for one unseen.
    need: u32,
    /// The top held, by hysteresis; `None` before the first estimate, which is its tail.
    target: Option<u32>,
    /// Estimates in a row its need has been coarser than `target` by the slack, and the finest of them.
    coarser: u32,
    coarser_finest: u32,
    /// Estimates since the views last read it.
    unseen: u32,
    /// The top planned within the pool this frame.
    planned: u32,
    /// The pool's last plan for it, while that was coarser than its target.
    pool: Option<PoolLowered>,
    /// Frames its top has been coarser than its need.
    debt: u32,
    /// The pool held it coarser than its need at some frame of its debt ([`TextureStreamingStats::pool_waits`]).
    debt_held: bool,
    /// Its top at the last count: needed finer than that, it's waiting.
    counted_top: u32,
    /// Its missing levels may start loading this frame, and how urgently.
    start: Option<LoadPriority>,
    /// It may lower to its plan this frame ([`MAX_LOWERS`]).
    lower: bool,
    /// Frames of its open wait each loads' reason held it: the start budget, the loading, the raise budget.
    held_by: [u16; 3],
    /// The pool held it at a frame of its open wait while the views wanted more than the pool.
    held_over: bool,
    /// Its open wait opened while a zone arrived: the arrival's ([`TextureStreamingStats::arrival`]).
    arrival: bool,
}

/// A plan the pool held coarser than a texture's target: where the next frame's plan starts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PoolLowered {
    planned: u32,
    /// Estimates since it last tried its target: at [`LOWER_AFTER`] it tries again.
    estimates: u32,
}

impl Choice {
    /// What held its open wait longest: the pool if it held it at any frame, else the loads' reason that held it
    /// the most frames, the earliest of a tie.
    fn reason(&self) -> WaitReason {
        match (self.debt_held, self.held_over) {
            (true, true) => WaitReason::PoolViewsOver,
            (true, false) => WaitReason::PoolViewsFit,
            (false, _) => {
                let [start, loading, raise] = self.held_by;
                if start >= loading && start >= raise {
                    WaitReason::StartBudget
                } else if loading >= raise {
                    WaitReason::Loading
                } else {
                    WaitReason::RaiseBudget
                }
            }
        }
    }

    /// The top it would plan with the pool's room: its target, under the level `floor` that failed, no deeper
    /// than `above`.
    fn base(&self, above: u32, floor: u32) -> u32 {
        self.target.unwrap_or(above).max(floor).min(above)
    }

    /// [`Self::follow_levels`] by the finest level the views read the texture at, or `None` if they didn't.
    #[cfg(test)]
    fn follow(&mut self, finest: Option<f32>, above: u32) {
        self.follow_levels(read_levels(finest, above), above);
    }

    /// Follows a fresh estimate by the levels it read the texture at (its need's and the slack's, [`read_levels`]),
    /// or `None` if the views didn't read it, with `above` levels above its tail. The need follows at once, and the
    /// top held by hysteresis: at once to a finer need, to a coarser one only after [`LOWER_AFTER`] estimates
    /// coarser by [`LOWER_SLACK`] too, and then to the finest of them.
    fn follow_levels(&mut self, read: Option<(u32, u32)>, above: u32) {
        let (need, slack) = match read {
            Some(levels) => {
                self.unseen = 0;
                levels
            }
            None => {
                self.unseen = self.unseen.saturating_add(1);
                (above, above)
            }
        };
        self.need = need;
        // Estimated from here on, read or not: a texture the views don't read targets its tail, so one never
        // drawn (a material's slot no view reads) is at its plan once its tail is in (M5 Z2).
        let target = *self.target.get_or_insert(above);
        if need < target {
            (self.target, self.coarser) = (Some(need), 0);
        } else if slack > target {
            self.coarser_finest = if self.coarser == 0 { slack } else { self.coarser_finest.min(slack) };
            self.coarser += 1;
            if self.coarser >= LOWER_AFTER {
                (self.target, self.coarser) = (Some(self.coarser_finest), 0);
            }
        } else {
            self.coarser = 0;
        }
    }

    /// Whether another estimate reading it at `read` ([`Self::follow_levels`]) would change nothing of it but its
    /// count of estimates unseen (M6 J4's idle texture).
    fn steady(&self, read: Option<(u32, u32)>, above: u32) -> bool {
        let mut next = *self;
        next.follow_levels(read, above);
        next.unseen = self.unseen;
        next == *self
    }
}

/// The levels an estimate reading a texture's finest level at `finest` (`None`: unread) gives
/// [`Choice::follow_levels`], with `above` levels above its tail: its need's, and the one the need must be coarser
/// than by the slack.
fn read_levels(finest: Option<f32>, above: u32) -> Option<(u32, u32)> {
    finest.map(|finest| (level(finest - MARGIN, above), level(finest - MARGIN - LOWER_SLACK, above)))
}

/// Which texture the pool lowers first: the greatest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Rank {
    /// Not held whole.
    streams: bool,
    /// Estimates the views haven't read it.
    unseen: u32,
    /// Levels its plan is finer than its need: a top hysteresis holds that the views don't read, which the pool
    /// takes before it puts any texture under its need, since lowering it costs nothing on screen (M5 Z2).
    surplus: u32,
    /// Levels its plan is below its target, reversed: the least lowered first.
    lowered: std::cmp::Reverse<u32>,
    /// The pool lowered it last frame: of two alike, the same one goes again, so they don't take turns.
    lowered_last: bool,
    /// The top held for it by hysteresis: the most coarsely read first. Never the need itself, which follows
    /// each estimate and would turn the order over with a wobble across a level.
    read: u32,
    /// Bytes its top planned level holds.
    bytes: u64,
}

/// The least of three maps' first keys under `top`, or `top` with none ([`Wanted::lowest_held`]).
fn lowest_of(firsts: [Option<&u32>; 3], top: u32) -> u32 {
    firsts.into_iter().flatten().copied().min().map_or(top, |lowest| lowest.min(top))
}

/// What the streamer's plan reads of a texture on the renderer ([`TextureLevels::plan`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Shape {
    /// The whole texture's shape.
    whole: TextureDesc,
    /// Its top on the GPU, and the levels above its tail.
    top: u32,
    above: u32,
}

impl Shape {
    pub(crate) fn of(texture: &GpuTexture) -> Self {
        Self { whole: texture.whole(), top: texture.top(), above: texture.above() }
    }
}

/// Which version of a level the server handed over.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Version {
    slot: AssetSlot,
    generation: u32,
}

struct Arrived {
    version: Version,
    level: CpuResident<TextureLevel>,
}

impl Wanted {
    /// Held whole: by a slot that never streams, or this frame's [`TextureLevels::hold_whole_now`].
    fn held_whole(&self) -> bool {
        self.whole_users > 0 || self.whole_now
    }

    /// The top it stays under, below the deepest level that failed, no deeper than `above`.
    fn floor(&self, above: u32) -> u32 {
        self.failed.map_or(0, |failed| failed + 1).min(above)
    }

    /// Whether a level is held here: asked for, arrived or on the GPU.
    fn holds(&self, index: u32) -> bool {
        self.handles.contains_key(&index)
            || self.arrived.contains_key(&index)
            || self.written.contains_key(&index)
    }

    /// The finest level under `top` it holds ([`Self::holds`]), or `top` with none: the least key of its three
    /// maps, each kept in order, so it costs three lookups, not three for each level from 0 (M5 Z2).
    fn lowest_held(&self, top: u32) -> u32 {
        lowest_of([self.handles.keys().next(), self.arrived.keys().next(), self.written.keys().next()], top)
    }

    /// Lets go of every level it holds or has asked for that `keep` refuses, for the server to have back.
    fn let_go(&mut self, texture: AssetId, keep: impl Fn(u32) -> bool, give_back: &mut Vec<(AssetId, u32)>) {
        let dropped = |index: &u32| !keep(*index);
        give_back.extend(self.handles.keys().copied().filter(dropped).map(|index| (texture, index)));
        give_back.extend(self.arrived.keys().copied().filter(dropped).map(|index| (texture, index)));
        self.handles.retain(|index, _| keep(*index));
        self.arrived.retain(|index, _| keep(*index));
    }
}

impl TextureLevels {
    /// For a new renderer, which holds nothing yet: the tops asked for stay asked for, and the streamer as it
    /// was.
    pub(crate) fn for_new_renderer(&self) -> Self {
        Self {
            asked: self.asked.clone(),
            streaming: self.streaming,
            walk: self.walk,
            staging: self.staging,
            ..Self::default()
        }
    }

    /// Walks only the textures with something to do, or every one (M6 J4's arm).
    pub(crate) fn set_walk(&mut self, walk: StreamerWalk) {
        self.walk = walk;
        self.wake_all();
        // Nothing rests on a reading the skip's own estimates didn't take: until the next fresh one, each is unknown.
        for wanted in self.textures.values_mut() {
            wanted.reading = Reading::Unknown;
        }
        self.last_read.clear();
    }

    /// Stages raises off the frame's thread, or writes them on it (M6 J4's arm). A raise in flight still lands.
    pub(crate) fn set_raise_staging(&mut self, staging: RaiseStaging) {
        self.staging = staging;
    }

    /// Whether the update walks only the textures with something to do: [`StreamerWalk::Skip`], while streaming.
    fn skipping(&self) -> bool {
        self.walk == StreamerWalk::Skip && self.streaming.is_some()
    }

    /// Gives `texture` something to do, while the walk skips: the next update visits it, an idle one woken first.
    fn wake(&mut self, texture: AssetId) {
        if !self.skipping() {
            return;
        }
        if let Some(wanted) = self.textures.get_mut(&texture) {
            woken(wanted, &mut self.idle, self.estimates);
        }
        self.busy.insert(texture);
    }

    /// Wakes every texture: the walk visits them all from here, or with it walking all, nothing is idle.
    fn wake_all(&mut self) {
        let skipping = self.skipping();
        let Self { textures, busy, idle, estimates, whole_now, whole_before, .. } = self;
        busy.clear();
        whole_before.clear();
        whole_now.clear();
        for (&id, wanted) in textures.iter_mut() {
            woken(wanted, idle, *estimates);
            if skipping {
                busy.insert(id);
                if wanted.whole_now {
                    whole_now.push(id);
                }
            }
        }
        debug_assert_eq!(*idle, IdleSums::default(), "every idle texture's share was taken back");
    }

    /// A material on the renderer binds `texture`, in a slot that never streams if `whole`.
    pub(crate) fn bind(&mut self, texture: AssetId, whole: bool) {
        let wanted = self.textures.entry(texture).or_default();
        wanted.users += 1;
        wanted.whole_users += u32::from(whole);
        self.wake(texture);
    }

    /// A material that bound `texture` (in a slot that never streams if `whole`) left the renderer, or binds
    /// others now.
    pub(crate) fn unbind(&mut self, texture: AssetId, whole: bool) {
        if let Some(wanted) = self.textures.get_mut(&texture) {
            wanted.users = wanted.users.saturating_sub(1);
            wanted.whole_users = wanted.whole_users.saturating_sub(u32::from(whole));
            self.wake(texture);
        }
    }

    /// Streams textures by what the views draw within `streaming`'s pool, or with `None` wants every texture a
    /// material binds whole, as before the streamer.
    pub(crate) fn set_streaming(&mut self, streaming: Option<TextureStreaming>) {
        self.streaming = streaming;
        self.wake_all();
    }

    pub(crate) fn streaming(&self) -> Option<TextureStreaming> {
        self.streaming
    }

    /// Holds `texture` whole this frame, or lets it stream again: [`crate::Content::keep_textures_whole`]'s,
    /// marked afresh before each [`Self::follow`]. While the walk skips, only a texture that changes is woken,
    /// and one held last frame and not this is let go at the follow ([`Self::settle_whole_now`]).
    pub(crate) fn clear_whole_now(&mut self) {
        if self.skipping() {
            std::mem::swap(&mut self.whole_now, &mut self.whole_before);
            self.whole_now.clear();
            return;
        }
        for wanted in self.textures.values_mut() {
            wanted.whole_now = false;
        }
    }

    pub(crate) fn hold_whole_now(&mut self, texture: AssetId) {
        if self.skipping() {
            self.whole_now.push(texture);
            if self.textures.get(&texture).is_some_and(|wanted| !wanted.whole_now) {
                self.wake(texture);
            }
        }
        if let Some(wanted) = self.textures.get_mut(&texture) {
            wanted.whole_now = true;
        }
    }

    /// While the walk skips: lets go of the textures held whole last frame and not this one, waking each.
    fn settle_whole_now(&mut self) {
        if self.whole_before.is_empty() {
            return;
        }
        self.whole_now.sort_unstable();
        self.whole_now.dedup();
        // Kept, so a steady frame allocates nothing.
        let mut before = std::mem::take(&mut self.whole_before);
        for &id in &before {
            if self.whole_now.binary_search(&id).is_err()
                && self.textures.get(&id).is_some_and(|wanted| wanted.whole_now)
            {
                self.wake(id);
                if let Some(wanted) = self.textures.get_mut(&id) {
                    wanted.whole_now = false;
                }
            }
        }
        before.clear();
        self.whole_before = before;
    }

    pub(crate) fn stats(&self) -> TextureStreamingStats {
        self.stats
    }

    /// Starts the completed waits over ([`TextureWaits`]); open ones go on, to land when they end.
    pub(crate) fn start_waits_over(&mut self) {
        start_waits_over(&mut self.stats);
    }

    /// Has `renderer` estimate the coverage of the frame it recorded last, while streaming, and times it:
    /// at the top of an update, before uploads change what the frame's draws refer to.
    pub(crate) fn estimate(&mut self, renderer: &mut Renderer) {
        if self.streaming.is_none() {
            self.stats.coverage_time = std::time::Duration::ZERO;
            return;
        }
        let stopwatch = Stopwatch::start();
        renderer.estimate_texture_coverage();
        self.stats.coverage_time = stopwatch.elapsed();
    }

    /// Each texture on the renderer's state, in ID order (for the scale views, m5-plan X1).
    pub(crate) fn states<'a>(
        &'a self,
        textures: &'a HashMap<AssetId, Held<GpuTexture>>,
    ) -> impl Iterator<Item = (AssetId, TextureLevelState)> + 'a {
        self.textures.iter().filter_map(move |(&id, wanted)| {
            let texture = &textures.get(&id)?.object;
            let wanted_top = match self.streaming {
                Some(_) => wanted.choice.need.min(texture.above()),
                None => wanted_top(&self.asked, id, wanted, texture.above()),
            };
            Some((
                id,
                TextureLevelState {
                    wanted: wanted_top,
                    resident: texture.top(),
                    tail: texture.above(),
                    debt: wanted.choice.debt,
                },
            ))
        })
    }

    /// The streamed textures' tops for the renderer's texture view (M5 X1): while the streamer is on,
    /// each texture it streams this frame (not held whole, with levels above its tail, bound in a slot
    /// that streams), the top its views want and the one on the GPU; nothing with streaming off.
    pub(crate) fn streamed_tops<'a>(
        &'a self,
        textures: &'a HashMap<AssetId, Held<GpuTexture>>,
    ) -> impl Iterator<Item = (AssetId, StreamedTops)> + 'a {
        // As `update` holds a texture whole: any user that needs it whole, or a cut.
        let streams = |wanted: &Wanted| wanted.users > 0 && wanted.whole_users == 0 && !wanted.whole_now;
        self.states(textures)
            .filter(move |(id, state)| {
                self.streaming.is_some() && state.tail > 0 && self.textures.get(id).is_some_and(streams)
            })
            .map(|(id, state)| (id, StreamedTops { wanted: state.wanted, resident: state.resident }))
    }

    /// Asks for `texture` at `top`, or with `None` gives it back to the stage's choice.
    pub(crate) fn ask(&mut self, texture: AssetId, top: Option<u32>) {
        match top {
            Some(top) => self.asked.insert(texture, top),
            None => self.asked.remove(&texture),
        };
        self.wake(texture);
    }

    /// Takes `level`, which the server hands over in `upload`, for `texture`, the GPU texture it's a level
    /// of if that's on the renderer: a level the texture holds is written over if this is a new version,
    /// and any other is kept until the texture can rise to it.
    pub(crate) fn arrive(
        &mut self,
        upload: Upload<'_>,
        level: &ArchivedTextureLevel,
        texture: Option<&GpuTexture>,
        renderer: &mut Renderer,
    ) -> Result<(), UploadError> {
        let version = Version { slot: upload.slot(), generation: upload.generation() };
        let index = level.level();
        self.textures.entry(level.texture()).or_default();
        self.wake(level.texture());
        let wanted = self.textures.get_mut(&level.texture()).expect("just made");
        // A new version of a level a raise in flight stages: that raise is dropped, and this one raises.
        if wanted.staging.is_some_and(|staged| index >= staged) && wanted.arrived.contains_key(&index) {
            unstage(level.texture(), wanted, &mut self.cancels);
        }
        if let Some(texture) = texture.filter(|texture| (texture.top()..texture.above()).contains(&index)) {
            // Sent again, for a renderer kept, it's the version written.
            if wanted.written.get(&index).is_some_and(|written| {
                written.slot == version.slot && written.generation >= version.generation
            }) {
                return Ok(());
            }
            renderer.rewrite_texture_level(texture, level)?;
            wanted.written.insert(index, version);
            return Ok(());
        }
        let level = upload.keep::<TextureLevel>().ok_or("a texture level that isn't one")?;
        wanted.arrived.insert(index, Arrived { version, level });
        Ok(())
    }

    /// The tail of `texture` was replaced by one of another shape (hot reload): the levels held for the
    /// old one go back, and are asked for again, as the new tail's levels.
    pub(crate) fn reshaped(&mut self, texture: AssetId) {
        self.wake(texture);
        if let Some(wanted) = self.textures.get_mut(&texture) {
            unstage(texture, wanted, &mut self.cancels);
            wanted.let_go(texture, |_| false, &mut self.give_back);
            wanted.written.clear();
            (wanted.failed, wanted.lost) = (None, None);
        }
    }

    /// The tail of `texture` came to the renderer, or a new version of it: the walk visits it.
    pub(crate) fn tail_arrived(&mut self, texture: AssetId) {
        self.wake(texture);
    }

    /// The server unloaded asset `id` in `slot`: a texture's tail, which takes what's held of its levels
    /// with it, or a level, which takes the texture under it.
    pub(crate) fn unloaded(&mut self, id: AssetId, slot: AssetSlot) {
        self.wake(id);
        if let Some(mut wanted) = self.textures.remove(&id) {
            unstage(id, &mut wanted, &mut self.cancels);
            wanted.let_go(id, |_| false, &mut self.give_back);
            // A material that binds it still counts, for when it comes again.
            if wanted.users > 0 {
                let users =
                    Wanted { users: wanted.users, whole_users: wanted.whole_users, ..Wanted::default() };
                self.textures.insert(id, users);
            }
            return;
        }
        let mut changed = std::mem::take(&mut self.gone);
        for (&texture, wanted) in &mut self.textures {
            let (handles, arrived) = (wanted.handles.len(), wanted.arrived.len());
            wanted.handles.retain(|_, handle| handle.id() != id);
            wanted.arrived.retain(|_, arrived| arrived.version.slot != slot);
            let lost =
                wanted.written.iter().filter(|(_, written)| written.slot == slot).map(|(&index, _)| index);
            if let Some(index) = lost.max() {
                wanted.written.remove(&index);
                wanted.lost = wanted.lost.max(Some(index));
            }
            if arrived != wanted.arrived.len() {
                // A staged level may be the one gone: its raise is dropped.
                unstage(texture, wanted, &mut self.cancels);
            }
            if (handles, arrived) != (wanted.handles.len(), wanted.arrived.len()) || wanted.lost.is_some() {
                changed.push(texture);
            }
        }
        for &texture in &changed {
            self.wake(texture);
        }
        changed.clear();
        self.gone = changed;
    }

    /// Keeps only what the server still holds, by `resident`: a renderer set aside while a new one was
    /// tried missed what the server unloaded meanwhile.
    pub(crate) fn take_stale(&mut self, resident: impl Fn(AssetId) -> bool) {
        self.wake_all();
        for (&texture, wanted) in &mut self.textures {
            unstage(texture, wanted, &mut self.cancels);
            let gone: Vec<u32> = wanted
                .written
                .keys()
                .copied()
                .filter(|&index| !resident(TextureLevel::id(texture, index)))
                .collect();
            if let Some(&deepest) = gone.last() {
                wanted.lost = wanted.lost.max(Some(deepest));
            }
            for index in gone {
                wanted.written.remove(&index);
            }
            wanted.arrived.retain(|&index, _| resident(TextureLevel::id(texture, index)));
        }
    }

    /// Brings each texture in `textures` toward its wanted top: lowers it now, asks the server for the
    /// levels it lacks, and raises it by those that have come, within the renderer's budget for the frame
    /// unless `unlimited`. Gives back to the server what it let go of. Returns the bytes the textures hold
    /// now, less what they held.
    pub(crate) fn follow(
        &mut self,
        textures: &mut HashMap<AssetId, Held<GpuTexture>>,
        server: &mut AssetServer,
        renderer: &mut Renderer,
        unlimited: bool,
    ) -> i64 {
        let stopwatch = Stopwatch::start();
        for id in self.cancels.drain(..) {
            renderer.cancel_raise(id);
        }
        if self.skipping() {
            self.settle_whole_now();
        }
        // A capture's finishing goes to the plan, unbudgeted, while streaming (a capture that streams), and
        // whole otherwise (the stage turns a whole capture's streamer off).
        let streaming = self.streaming;
        let arriving = self.arriving || self.opening;
        renderer.set_mip_budget(
            streaming.map_or(DEFAULT_MIP_BUDGET, |streaming| raise_budget(streaming, arriving)),
        );
        let started = match streaming {
            Some(streaming) => {
                let start_bytes = if unlimited {
                    u64::MAX
                } else {
                    server.budgets().upload_per_frame.min(raise_budget(streaming, arriving))
                };
                self.choose(textures, renderer, server, streaming, start_bytes)
            }
            None => 0,
        };
        if !unlimited {
            self.updates = self.updates.wrapping_add(1).max(1);
        }
        let update = self.updates;
        let skipping = self.skipping();
        let staging = if unlimited { RaiseStaging::Frame } else { self.staging };
        let Self { textures: wants, asked, give_back, busy, gone, idle, .. } = self;
        let (walked, skipped) =
            if skipping { (busy.len() as u32, idle.textures) } else { (wants.len() as u32, 0) };
        let (mut raised, mut lowered) = (0, 0);
        let (mut raised_bytes, mut reraised_bytes) = (0, 0);
        let mut raising = std::time::Duration::ZERO;
        let mut change = 0;
        let mut visit = |id: AssetId, wanted: &mut Wanted| {
            let Some(texture) = textures.get_mut(&id).map(|held| &mut held.object) else {
                wanted.shape = None;
                // Its tail isn't on the renderer: what's held of its levels waits for it while a material
                // binds it.
                if wanted.users == 0 {
                    wanted.let_go(id, |_| false, give_back);
                }
                return wanted.users > 0;
            };
            let before = (texture.bytes(), texture.top());
            let above = texture.above();
            let (top, start, may_lower) = match streaming {
                Some(_) => (wanted.choice.planned, wanted.choice.start, wanted.choice.lower),
                None => (wanted_top(asked, id, wanted, above), Some(LoadPriority::Normal), true),
            };
            // A level the server let go of takes the texture under it now; the plan waits its turn.
            let lost = wanted.lost.take().map_or(0, |lost| lost + 1);
            let floor = if may_lower { top.max(lost) } else { lost }.min(above);
            // A raise in flight counts as landed, as the frame's raise would have (M6 J4). Where the frame's arm
            // would lower the raised texture, the raise is dropped, the texture lowered from the top it holds, and
            // what's left of the raise staged again, its bytes counted once already.
            let dropped = wanted.staging.filter(|&staged| staged < floor);
            if dropped.is_some() {
                renderer.cancel_raise(id);
                wanted.staging = None;
            }
            if texture.top() < floor
                && let Err(error) = renderer.lower_texture(id, texture, floor)
            {
                tracing::warn!(target: LOG_TARGET, %id, %error, "a texture couldn't be lowered");
            }
            let on_gpu = wanted.staging.unwrap_or(texture.top());
            wanted.written.retain(|&index, _| index >= on_gpu);
            // What's on the GPU above the plan stays held until its lower.
            let kept = top.min(on_gpu);
            wanted.let_go(id, |index| (kept..above).contains(&index), give_back);
            ask_levels(id, wanted, top, on_gpu, start, server, give_back);
            let raising_from = Stopwatch::start();
            if raise(id, wanted, texture, top, dropped, renderer, unlimited, staging, give_back) {
                raising += raising_from.elapsed();
            }
            change += texture.bytes() as i64 - before.0 as i64;
            let after = texture.top();
            // Which levels went and came, for the churn's count: the update each level was lowered off, and the
            // bytes of those raised again within `RERAISE_WITHIN` updates of it.
            for index in before.1..after {
                if let Some(stamp) = wanted.lowered_at.get_mut(index as usize) {
                    *stamp = update;
                }
            }
            for index in after..before.1 {
                let bytes = texture.whole().level_byte_len(index);
                raised_bytes += bytes;
                let lowered_at = wanted.lowered_at.get(index as usize).copied().unwrap_or(0);
                if lowered_at > 0 && update.wrapping_sub(lowered_at) <= RERAISE_WITHIN {
                    reraised_bytes += bytes;
                }
            }
            raised += before.1.saturating_sub(after);
            lowered += after.saturating_sub(before.1);
            wanted.shape = Some(Shape { top: wanted.staging.unwrap_or(texture.top()), ..Shape::of(texture) });
            wanted.on_gpu = texture.top();
            // Nothing binds it and nothing's held of it: it's at its tail, with nothing left to do.
            wanted.users > 0 || !wanted.handles.is_empty() || !wanted.arrived.is_empty()
        };
        if skipping {
            for &id in busy.iter() {
                if !wants.get_mut(&id).is_some_and(|wanted| visit(id, wanted)) {
                    gone.push(id);
                }
            }
            for id in gone.drain(..) {
                wants.remove(&id);
                busy.remove(&id);
            }
        } else {
            wants.retain(|&id, wanted| visit(id, wanted));
        }
        self.progress = raised + lowered + started;
        let Self { textures: wants, asked, stats, busy, idle, .. } = self;
        // The budgeted pass is a frame's first, its update's; an unbudgeted one finishes the same frame.
        add_pass(stats, !unlimited, [raised, lowered, started]);
        stats.raised_bytes += raised_bytes;
        stats.reraised_bytes += reraised_bytes;
        count(wants, skipping.then_some(&*busy), idle, asked, streaming, arriving, stats);
        if !unlimited {
            (stats.walked, stats.skipped) = (walked, skipped);
        }
        if skipping {
            self.rest();
        }
        if !unlimited {
            self.stats.raising = raising;
            self.stats.time = stopwatch.elapsed();
        }
        if !unlimited {
            self.step_arrival(arriving, |id| textures.get(&id).map(|held| Shape::of(&held.object)));
        }
        let Self { textures: wants, give_back, .. } = self;
        for (texture, index) in std::mem::take(give_back) {
            // Let go of and asked for again since, it stays. One the server can't unload yet (loading, or
            // held elsewhere) comes back as an arrival nothing wants, or is found ready and never handed over
            // when it's asked for again, and goes back then.
            if !wants.get(&texture).is_some_and(|wanted| wanted.holds(index)) {
                server.unload(TextureLevel::id(texture, index));
            }
        }
        change
    }

    /// The streamer's half of a frame (see the module docs), from the renderer's last estimate: [`Self::plan`].
    fn choose(
        &mut self,
        textures: &HashMap<AssetId, Held<GpuTexture>>,
        renderer: &Renderer,
        server: &AssetServer,
        streaming: TextureStreaming,
        start_bytes: u64,
    ) -> u32 {
        let shape = |id: AssetId| textures.get(&id).map(|held| Shape::of(&held.object));
        let in_use = server.in_use(AssetKind::Texture);
        self.plan(shape, renderer.texture_coverage(), streaming, start_bytes, in_use)
    }

    /// Each texture's need from `coverage`, the top held by hysteresis, the plan within `streaming`'s pool (with
    /// what the pool lowered last frame), and which textures may start loading levels, within `start_bytes`.
    /// `shape` says what each texture on the renderer is, and `in_use` what the asset server's textures' pool
    /// holds now ([`AssetServer::in_use`]), the one count of it: what of that this doesn't hold (tails still
    /// loading, levels let go of that the server can't unload yet) takes the pool's room first. Returns how many
    /// textures may start.
    fn plan(
        &mut self,
        shape: impl Fn(AssetId) -> Option<Shape>,
        coverage: TextureCoverageFrame<'_>,
        streaming: TextureStreaming,
        start_bytes: u64,
        in_use: u64,
    ) -> u32 {
        let fresh = coverage.frame != self.seen;
        self.seen = coverage.frame;
        let skipping = self.skipping();
        if fresh && skipping {
            self.wake_read(coverage.textures);
        }
        self.estimates = self.estimates.wrapping_add(u32::from(fresh));
        // The idle textures' shares, which no walk visits (none walking all).
        let IdleSums { held, tails, wanted: wanted_bytes, .. } = self.idle;
        let (mut total, mut tails, mut wanted_bytes, mut counted) = (held, tails, wanted_bytes, held);
        self.order.clear();
        let mut pool_kept = false;
        let Self { textures, busy, asked, .. } = self;
        each(textures, skipping.then_some(&*busy), |id, wanted| {
            // A raise in flight plans as landed (M6 J4), as `follow` holds it.
            wanted.shape =
                shape(id).map(|texture| Shape { top: wanted.staging.unwrap_or(texture.top), ..texture });
            let Some(texture) = wanted.shape else { return };
            let (above, whole) = (texture.above, texture.whole);
            let floor = wanted.floor(above);
            let held_whole = wanted.held_whole();
            // What it holds as the server counts it: on the GPU, and its levels on their way.
            let lowest = wanted.lowest_held(texture.top);
            wanted.lowest = lowest;
            wanted.bytes.follow(&whole);
            counted += wanted.bytes.from(lowest);
            let choice = &mut wanted.choice;
            (choice.start, choice.lower) = (None, false);
            if wanted.users == 0 {
                (choice.need, choice.target, choice.coarser) = (above, Some(above), 0);
                wanted.reading = Reading::Unknown;
            } else if let Some(&top) = asked.get(&id) {
                (choice.need, choice.target, choice.coarser) = (top.min(above), Some(top.min(above)), 0);
                wanted.reading = Reading::Unknown;
            } else if held_whole {
                (choice.need, choice.target, choice.coarser) = (0, Some(0), 0);
                wanted.reading = Reading::Unknown;
            } else if fresh {
                let read = coverage.textures.binary_search_by(|entry| entry.texture.cmp(&id)).ok();
                let finest = read.map(|index| {
                    finest_level(coverage.textures[index].uv_per_pixel, whole.width.min(whole.height))
                });
                let levels = read_levels(finest, above);
                choice.follow_levels(levels, above);
                wanted.reading = Reading::Read(levels);
            } else if choice.target.is_none() {
                // Not estimated yet (a run's first update, before any frame is drawn): it needs its tail until
                // the views have read it, so it isn't waiting, nor held by the pool (M5 Z2).
                choice.need = above;
            }
            let choice = &mut wanted.choice;
            // One the pool lowered keeps last frame's plan until it may rise (below), or until it tries its
            // target again. One held whole doesn't: it goes last, so every frame's plan lowers each streamed
            // texture first, and a plan it kept would hold it down in their place.
            let base = choice.base(above, floor);
            pool_kept |= choice.pool.is_some();
            choice.planned = match choice.pool {
                Some(pool) if pool.estimates < LOWER_AFTER && !held_whole => pool.planned.clamp(base, above),
                _ => base,
            };
            total += wanted.bytes.from(choice.planned);
            tails += wanted.bytes.from(above);
            wanted_bytes += wanted.bytes.from(choice.need.max(floor).min(above));
        });
        // The pool's room is the server's (M5 Z2): what its textures' pool holds that these don't, tails still
        // loading and levels let go of that it can't unload yet, comes off the pool first, so a plan and its
        // starts fit beside everything the server holds. A pool too small for the tails and that is a
        // configuration error, counted and logged, which no plan can take back.
        let room = streaming.pool.saturating_sub(in_use.saturating_sub(counted));
        if tails > room {
            if self.stats.tails_over_pool == 0 {
                tracing::error!(
                    target: LOG_TARGET,
                    pool = streaming.pool,
                    tails,
                    outside = in_use.saturating_sub(counted),
                    "the texture pool can't hold the streamed textures' tails and what the server holds beside \
                     them: it is too small for this content"
                );
            }
            self.stats.tails_over_pool = self.stats.tails_over_pool.saturating_add(1);
        }
        // Over the pool: lower plans a level at a time, the greatest rank first. Any texture may lower, so every one
        // is woken first, as the walk over every texture would have found it.
        let over = total > room;
        if over && skipping {
            self.wake_all();
        }
        if over {
            for (&id, wanted) in &self.textures {
                let Some(texture) = wanted.shape else { continue };
                if wanted.choice.planned < texture.above {
                    self.order.push((rank(&texture, &wanted.choice, wanted.held_whole()), id));
                }
            }
            let mut heap = std::collections::BinaryHeap::from(std::mem::take(&mut self.order));
            while total > room
                && let Some((_, id)) = heap.pop()
            {
                let Some(wanted) = self.textures.get_mut(&id) else { continue };
                let Some(texture) = wanted.shape else { continue };
                let held_whole = wanted.held_whole();
                let choice = &mut wanted.choice;
                total -= texture.whole.level_byte_len(choice.planned);
                choice.planned += 1;
                if choice.planned < texture.above {
                    heap.push((rank(&texture, choice, held_whole), id));
                }
            }
            self.order = heap.into_vec();
        }
        // Under it: what the pool lowered rises toward its target, the most wanted first, a level at a time while
        // the pool keeps room for one more such level beside the plan, so a rise never makes the next frame's
        // plan lower another texture in its place. One that can't rise holds back every one after it: a less
        // wanted texture never takes room a more wanted one waits for (one held whole goes last).
        // With nothing the pool lowered last frame and nothing lowered now, every plan is at its base: nothing
        // rises, and every remembered lowering stays none (M5 Z2: the two passes are skipped, the result the same).
        // An idle texture is at its base with no plan remembered, so these passes leave it as it is.
        let pool_planned = pool_kept || over;
        self.order.clear();
        let Self { textures, busy, order, .. } = self;
        let walk = skipping.then_some(&*busy);
        if pool_planned {
            each(textures, walk, |id, wanted| {
                let Some(texture) = wanted.shape else { return };
                let choice = &wanted.choice;
                if choice.planned > choice.base(texture.above, wanted.floor(texture.above)) {
                    order.push((rank(&texture, choice, wanted.held_whole()), id));
                }
            });
        }
        self.order.sort_unstable();
        'rise: for &(_, id) in &self.order {
            let Some(wanted) = self.textures.get_mut(&id) else { continue };
            let Some(texture) = wanted.shape else { continue };
            let base = wanted.choice.base(texture.above, wanted.floor(texture.above));
            let choice = &mut wanted.choice;
            while choice.planned > base {
                let level = texture.whole.level_byte_len(choice.planned - 1);
                if total + 2 * level > room {
                    break 'rise;
                }
                total += level;
                choice.planned -= 1;
            }
        }
        // What the pool lowered, for the next frame's plan, with the estimates since it last tried its target.
        let Self { textures, busy, order, idle, .. } = self;
        let walk = skipping.then_some(&*busy);
        if pool_planned {
            each(textures, walk, |_, wanted| {
                let Some(texture) = wanted.shape else { return };
                let base = wanted.choice.base(texture.above, wanted.floor(texture.above));
                let choice = &mut wanted.choice;
                choice.pool = (choice.planned > base).then(|| {
                    let estimates = match choice.pool {
                        Some(pool) if pool.estimates < LOWER_AFTER => pool.estimates + u32::from(fresh),
                        _ => 0,
                    };
                    PoolLowered { planned: choice.planned, estimates }
                });
            });
        }
        // Which textures lower this frame: the greatest rank first, at most `MAX_LOWERS`. `held` is what the
        // textures hold, on the GPU and on their way, once those lowers are done.
        order.clear();
        let mut held = idle.held;
        each(textures, walk, |id, wanted| {
            let Some(texture) = wanted.shape else { return };
            let top = texture.top;
            held += wanted.bytes.from(wanted.lowest);
            if top < wanted.choice.planned {
                order.push((rank(&texture, &wanted.choice, wanted.held_whole()), id));
            }
        });
        self.order.sort_unstable_by(|a, b| b.cmp(a));
        let lowers = self.order.len().min(MAX_LOWERS);
        for &(_, id) in &self.order[..lowers] {
            let Some(wanted) = self.textures.get_mut(&id) else { continue };
            let Some(texture) = wanted.shape else { continue };
            let top = texture.top;
            let lowest = wanted.lowest;
            // A level still loading can't go back to the server yet, so its room isn't free this frame.
            let loading: u64 = (lowest..top)
                .filter(|index| wanted.handles.contains_key(index) && !wanted.arrived.contains_key(index))
                .map(|index| texture.whole.level_byte_len(index))
                .sum();
            held -= wanted.bytes.from(lowest) - wanted.bytes.from(wanted.choice.planned) - loading;
            wanted.choice.lower = true;
        }
        self.stats.lowers_waiting = (self.order.len() - lowers) as u32;
        // Which textures start loading levels: those held whole first, then the widest gap, then the nearest;
        // each only if its levels fit the pool beside what's held.
        let Self { textures, busy, order, .. } = self;
        order.clear();
        each(textures, skipping.then_some(&*busy), |id, wanted| {
            let Some(texture) = wanted.shape else { return };
            let planned = wanted.choice.planned;
            let missing: u64 = (planned..texture.top)
                .filter(|&index| !wanted.holds(index))
                .map(|index| texture.whole.level_byte_len(index))
                .sum();
            if missing > 0 {
                let gap = texture.top - planned;
                let rank = Rank {
                    streams: !wanted.held_whole(),
                    unseen: 0,
                    surplus: 0,
                    lowered: std::cmp::Reverse(gap),
                    lowered_last: false,
                    read: wanted.choice.target.unwrap_or(texture.above),
                    bytes: missing,
                };
                order.push((rank, id));
            }
        });
        self.order.sort_unstable();
        let (mut bounded, mut bytes, mut started) = (0, 0u64, 0);
        for &(rank, id) in &self.order {
            let urgent = !rank.streams;
            if !urgent && (bounded >= MAX_STARTS || (bounded > 0 && bytes + rank.bytes > start_bytes)) {
                continue;
            }
            if held + rank.bytes > room {
                continue;
            }
            if !urgent {
                bounded += 1;
                bytes += rank.bytes;
            }
            if let Some(wanted) = self.textures.get_mut(&id) {
                wanted.choice.start = Some(if urgent { LoadPriority::High } else { LoadPriority::Normal });
                held += rank.bytes;
                started += 1;
            }
        }
        self.stats.pool = streaming.pool;
        self.stats.tails = tails;
        self.stats.wanted = wanted_bytes;
        started
    }

    /// The levels a capture waits for: asked for and not yet come.
    pub(crate) fn waiting(&self) -> Vec<Handle<TextureLevel>> {
        let mut waiting = Vec::new();
        for wanted in self.textures.values() {
            for (index, handle) in &wanted.handles {
                if !wanted.arrived.contains_key(index) && !wanted.written.contains_key(index) {
                    waiting.push(handle.clone());
                }
            }
        }
        waiting
    }

    /// Whether every texture in `textures` is at its wanted top, or as near as the levels that failed let it.
    pub(crate) fn settled(&self, textures: &HashMap<AssetId, Held<GpuTexture>>) -> bool {
        self.textures.iter().all(|(&id, wanted)| {
            textures.get(&id).is_none_or(|held| {
                let (top, above) = (held.object.top(), held.object.above());
                match self.streaming {
                    // At its plan: no lower waits its turn, and no level it plans for is missing.
                    Some(_) => top == wanted.choice.planned.min(above),
                    None => top <= wanted_top(&self.asked, id, wanted, above),
                }
            })
        })
    }

    /// Whether a zone's arrival may lift its wipe as far as textures go (M5 Z2): while streaming, every texture
    /// `shape` says is on the renderer is at its plan, the first view's levels in; with streaming off, or a pool
    /// too small for the tails ([`TextureStreamingStats::tails_over_pool`], which no plan settles), at once; and
    /// after [`ARRIVAL_HOLD`] updates of an arrival whatever they hold, so no fault holds a wipe for ever.
    pub(crate) fn at_plan(&self, shape: impl Fn(AssetId) -> Option<Shape>) -> bool {
        self.streaming.is_none()
            || self.stats.tails_over_pool > 0
            || self.arrival_updates >= ARRIVAL_HOLD
            || self.plan_reached(shape)
    }

    /// Counts a budgeted update of the arrival under way, if `arriving`, that a fresh estimate came before (a frame
    /// held under a pause makes none, and no plan can settle without one): one whose textures `shape` says aren't
    /// at their plan by its [`ARRIVAL_HOLD`]th update is let go there ([`Self::at_plan`]), counted and logged once.
    fn step_arrival(&mut self, arriving: bool, shape: impl Fn(AssetId) -> Option<Shape>) {
        let fresh = std::mem::replace(&mut self.arrival_estimates, self.estimates) != self.estimates;
        if arriving && !fresh {
            return;
        }
        self.arrival_updates = if arriving { self.arrival_updates.saturating_add(1) } else { 0 };
        if self.arrival_updates == ARRIVAL_HOLD && self.streaming.is_some() && !self.plan_reached(shape) {
            self.stats.arrival.held_to_bound += 1;
            tracing::warn!(
                target: LOG_TARGET,
                updates = ARRIVAL_HOLD,
                "an arrival's textures weren't at their plan within its bound: its wipe lifts with them where they are"
            );
        }
    }

    /// Whether every texture `shape` says is on the renderer has been estimated and is at its plan.
    fn plan_reached(&self, shape: impl Fn(AssetId) -> Option<Shape>) -> bool {
        // One on the renderer the views haven't estimated yet plans its tail only for want of a reading: not at
        // its plan until they have, which the next estimate does, whether they read it or not.
        self.textures.iter().all(|(&id, wanted)| {
            shape(id).is_none_or(|texture| {
                // A raise in flight reads as landed, as the plan reads it (M6 J4).
                let top = wanted.staging.unwrap_or(texture.top);
                wanted.choice.target.is_some() && top == wanted.choice.planned.min(texture.above)
            })
        })
    }

    /// Opens a bench's walk as an arrival (M5 Z2): its first load is the one a trip's wipe covers in the game, so
    /// until [`Self::end_arrival`] the levels raise at [`ARRIVAL_RAISE`] and waits that open are the arrival's
    /// ([`TextureStreamingStats::arrival`]).
    pub(crate) fn open_as_arrival(&mut self) {
        self.opening = true;
        self.stats.arrival.arrived_at = 0;
    }

    /// Ends the arrival [`Self::open_as_arrival`] opened, noting the update it ended at.
    pub(crate) fn end_arrival(&mut self) {
        if self.opening {
            self.opening = false;
            self.stats.arrival.arrived_at = self.updates.max(1);
        }
    }

    /// Whether an arrival [`Self::open_as_arrival`] opened goes on.
    pub(crate) fn opening(&self) -> bool {
        self.opening
    }

    /// A zone is arriving, under its wipe ([`crate::Content::textures_at_plan`]): the raise budget is the wipe's,
    /// [`ARRIVAL_RAISE`], until it has arrived, and then play's again.
    pub(crate) fn set_arriving(&mut self, arriving: bool) {
        self.arriving = arriving;
    }

    /// Whether the last [`Self::follow`] raised, lowered or started anything.
    pub(crate) fn progressed(&self) -> bool {
        self.progress > 0
    }

    /// The skip walk's half of a fresh estimate (M6 J4): wakes each idle texture it reads at other levels than the
    /// last estimate did, or reads and the last didn't, or the other way round, by one pass over its list beside the
    /// last one's. An idle texture's choice follows the views, so an estimate reading it as before leaves it as it is
    /// but for its count of estimates unseen ([`Choice::steady`]).
    fn wake_read(&mut self, reads: &[TextureCoverage]) {
        let Self { textures, busy, idle, last_read, estimates, .. } = self;
        let mut look = |id: AssetId, uv_per_pixel: Option<f32>| {
            let Some(wanted) = textures.get_mut(&id).filter(|wanted| wanted.idle.is_some()) else { return };
            // Held whole or asked for: no estimate moves it.
            let (Reading::Read(was), Some(texture)) = (wanted.reading, wanted.shape) else { return };
            let finest =
                uv_per_pixel.map(|uv| finest_level(uv, texture.whole.width.min(texture.whole.height)));
            if read_levels(finest, texture.above) != was {
                woken(wanted, idle, *estimates);
                busy.insert(id);
            }
        };
        let (mut last, mut now) = (last_read.iter().copied().peekable(), reads.iter().peekable());
        loop {
            match (last.peek().copied(), now.peek().copied()) {
                (None, None) => break,
                (Some(was), Some(read)) if was == read.texture => {
                    look(was, Some(read.uv_per_pixel));
                    last.next();
                    now.next();
                }
                (Some(was), Some(read)) if was > read.texture => {
                    look(read.texture, Some(read.uv_per_pixel));
                    now.next();
                }
                (Some(was), _) => {
                    look(was, None);
                    last.next();
                }
                (None, Some(read)) => {
                    look(read.texture, Some(read.uv_per_pixel));
                    now.next();
                }
            }
        }
        last_read.clear();
        last_read.extend(reads.iter().map(|read| read.texture));
    }

    /// The skip walk's end of an update (M6 J4): each texture it visited that is now idle leaves the walk, its share
    /// kept in the sums, until something wakes it.
    fn rest(&mut self) {
        let Self { textures, busy, idle, asked, estimates, .. } = self;
        busy.retain(|&id| {
            let Some(wanted) = textures.get_mut(&id) else { return false };
            let Some(share) = idle_share(wanted, asked.contains_key(&id), *estimates) else { return true };
            idle.add(&share);
            // As the next plan would leave them, which no walk visits now.
            (wanted.choice.start, wanted.choice.lower) = (None, false);
            // What it holds is its top, and nothing finer it held as the update began: a plan over the pool wakes
            // it past the pass that works this out.
            wanted.lowest = wanted.shape.map_or(wanted.lowest, |texture| texture.top);
            wanted.idle = Some(share);
            false
        });
    }

    /// Every texture's choice, an idle one's count of estimates unseen caught up, as a walk over every texture
    /// would have it, and whether it's idle (M6 J4's tests).
    #[cfg(test)]
    fn choices(&self) -> impl Iterator<Item = (AssetId, Choice, bool)> + '_ {
        self.textures.iter().map(|(&id, wanted)| {
            let mut choice = wanted.choice;
            if let Some(idle) = wanted.idle.filter(|idle| idle.unread) {
                choice.unseen = choice.unseen.saturating_add(self.estimates.wrapping_sub(idle.since));
            }
            (id, choice, wanted.idle.is_some())
        })
    }
}

/// `wanted`'s share of the sums if it's idle after an update's walk and count (M6 J4): at its plan and out of debt,
/// holding nothing but its levels on the GPU, nothing lost or staged, no plan remembered, no lowering counting down,
/// and with its choice decided by an ask (`asked`), a hold whole, or the views, in which case another estimate like
/// the last must leave it as it is. `None` if it's not.
fn idle_share(wanted: &Wanted, asked: bool, estimates: u32) -> Option<Idle> {
    let texture = wanted.shape?;
    let choice = &wanted.choice;
    let at_rest = wanted.users > 0
        && wanted.handles.is_empty()
        && wanted.arrived.is_empty()
        && wanted.lost.is_none()
        && wanted.staging.is_none()
        && choice.pool.is_none()
        && choice.coarser == 0
        && choice.debt == 0
        && choice.planned == texture.top
        && choice.counted_top == texture.top;
    if !at_rest {
        return None;
    }
    let unread = if asked || wanted.held_whole() {
        false
    } else {
        let Reading::Read(read) = wanted.reading else { return None };
        if choice.target.is_none() || !choice.steady(read, texture.above) {
            return None;
        }
        read.is_none()
    };
    let floor = wanted.floor(texture.above);
    Some(Idle {
        held: wanted.bytes.from(texture.top),
        tails: wanted.bytes.from(texture.above),
        wanted: wanted.bytes.from(choice.need.max(floor).min(texture.above)),
        held_whole: wanted.held_whole(),
        unread,
        since: estimates,
    })
}

/// The top wanted of `texture`, with `above` levels above its tail: the one asked for, or the whole
/// texture, while a material binds it; its tail's once none does. A level that failed keeps it under.
fn wanted_top(asked: &BTreeMap<AssetId, u32>, texture: AssetId, wanted: &Wanted, above: u32) -> u32 {
    if wanted.users == 0 {
        return above;
    }
    let floor = wanted.failed.map_or(0, |failed| failed + 1);
    asked.get(&texture).copied().unwrap_or(0).max(floor).min(above)
}

/// The finest level a texture `size` texels on its shorter side is read at, by the estimate's `uv_per_pixel`:
/// minus infinity for one read whole.
fn finest_level(uv_per_pixel: f32, size: u32) -> f32 {
    if uv_per_pixel > 0.0 { (uv_per_pixel * size as f32).log2() } else { f32::NEG_INFINITY }
}

/// The coarsest top that reads level `finest` or finer, no deeper than `above`.
fn level(finest: f32, above: u32) -> u32 {
    if finest >= 0.0 { (finest.floor() as u32).min(above) } else { 0 }
}

/// Bytes a texture of shape `whole` holds with its top at `top`.
fn bytes_from(whole: &TextureDesc, top: u32) -> u64 {
    (top..whole.mip_level_count).map(|level| whole.level_byte_len(level)).sum()
}

/// Where a texture with `choice` stands in the order the pool lowers plans in.
fn rank(texture: &Shape, choice: &Choice, held_whole: bool) -> Rank {
    let read = choice.target.unwrap_or(texture.above);
    Rank {
        streams: !held_whole,
        unseen: choice.unseen,
        surplus: choice.need.saturating_sub(choice.planned),
        lowered: std::cmp::Reverse(choice.planned.saturating_sub(read)),
        lowered_last: choice.pool.is_some(),
        read,
        bytes: texture.whole.level_byte_len(choice.planned),
    }
}

/// Adds a pass's levels raised and lowered and textures started to the frame's, `first` starting the frame's
/// over ([`TextureStreamingStats::levels_raised`]).
fn add_pass(stats: &mut TextureStreamingStats, first: bool, [raised, lowered, started]: [u32; 3]) {
    if first {
        (stats.levels_raised, stats.levels_lowered, stats.started) = (0, 0, 0);
    }
    stats.levels_raised += raised;
    stats.levels_lowered += lowered;
    stats.started += started;
}

/// The frame's counters: bytes held, debt and what's held whole. A texture's debt counts the frames its top
/// has been coarser than what's wanted of it: its need while streaming, its wanted top otherwise.
/// While the walk skips, `busy` are the textures it visits, and `idle` the shares of those it doesn't, which are
/// out of debt (M6 J4).
fn count(
    wants: &mut BTreeMap<AssetId, Wanted>,
    busy: Option<&Busy>,
    idle: &IdleSums,
    asked: &BTreeMap<AssetId, u32>,
    streaming: Option<TextureStreaming>,
    arriving: bool,
    stats: &mut TextureStreamingStats,
) {
    let (mut resident, mut tails, mut count, mut held_whole) =
        (idle.held, idle.tails, idle.textures, idle.held_whole);
    let (mut in_debt, mut worst_debt, mut over_pool) = (0, 0, 0);
    for waits in [&mut stats.waits, &mut stats.pool_waits] {
        (waits.open, waits.longest_open) = (0, 0);
    }
    (stats.arrival.open, stats.arrival.longest_open) = (0, 0);
    // The views want more than the pool: this frame's plan, made before the count.
    let views_over = streaming.is_some() && stats.wanted > stats.pool;
    each(wants, busy, |id, wanted| {
        // What the walk just left on the renderer (M5 Z2: the count looked each texture up again).
        let Some(texture) = wanted.shape else { return };
        let above = texture.above;
        count += 1;
        held_whole += u32::from(wanted.users > 0 && (wanted.whole_users > 0 || wanted.whole_now));
        wanted.bytes.follow(&texture.whole);
        tails += wanted.bytes.from(above);
        // On the GPU, and levels on their way down to the top planned.
        let top = texture.top;
        let lowest_held = wanted.lowest_held(top);
        // The debt is what the player sees: a raise staged and not landed leaves the texture in debt, its wait
        // open, until it lands (M6 J4), though the plan reads it as landed.
        let shown = if wanted.staging.is_some() { wanted.on_gpu.max(top) } else { top };
        resident += wanted.bytes.from(lowest_held);
        let need = match streaming {
            Some(_) => wanted.choice.need.min(above),
            None => wanted_top(asked, id, wanted, above),
        };
        let floor = wanted.failed.map_or(0, |failed| failed + 1).min(above);
        let required = need.max(floor);
        let pool_held = streaming.is_some() && wanted.choice.planned > required;
        // What holds it this frame, if it's waiting: its next level come and not raised, asked for and not come,
        // or not asked for yet; or the pool, while the views want more than it holds.
        if shown > required {
            let choice = &mut wanted.choice;
            if pool_held {
                choice.held_over |= views_over;
            } else {
                let next = shown - 1;
                let by = if wanted.arrived.contains_key(&next) {
                    2
                } else {
                    usize::from(wanted.handles.contains_key(&next))
                };
                choice.held_by[by] = choice.held_by[by].saturating_add(1);
            }
        }
        if wait(&mut wanted.choice, shown, required, pool_held, arriving, stats) {
            in_debt += 1;
            worst_debt = worst_debt.max(wanted.choice.debt);
            over_pool += u32::from(pool_held);
        }
    });
    *stats = TextureStreamingStats {
        streaming: streaming.is_some(),
        pool: streaming.map_or(0, |streaming| streaming.pool),
        resident,
        tails,
        textures: count,
        held_whole,
        in_debt,
        worst_debt,
        over_pool,
        ..*stats
    };
}

/// Empties the completed waits' histograms of both kinds, leaving the open waits, which each count recounts.
fn start_waits_over(stats: &mut TextureStreamingStats) {
    for waits in [&mut stats.waits, &mut stats.pool_waits] {
        waits.frames = [0; WAIT_BINS];
    }
    (stats.reasons, stats.raised_bytes, stats.reraised_bytes) = (WaitReasons::default(), 0, 0);
    (stats.arrival.completed, stats.arrival.long) = (0, 0);
}

/// Counts a texture's debt at an update, with its top at `top` and what it needs at `required`, and its wait
/// ([`TextureWaits`]): in debt, an open wait, of the pool's kind if `pool_held` this frame or any frame
/// before in the wait; out of it, a wait completed if it was in debt or is needed finer than it held at
/// the last count. A wait that opens while `arriving` is the arrival's, counted apart from both kinds. Returns
/// whether it's in debt.
fn wait(
    choice: &mut Choice,
    top: u32,
    required: u32,
    pool_held: bool,
    arriving: bool,
    stats: &mut TextureStreamingStats,
) -> bool {
    let in_debt = top > required;
    // A wait opens at its first frame in debt, or when it's needed finer than it held with its levels come at
    // once (a wait of 0 frames).
    if choice.debt == 0 && (in_debt || required < choice.counted_top) {
        choice.arrival = arriving;
    }
    if in_debt {
        choice.debt = choice.debt.saturating_add(1);
        choice.debt_held |= pool_held;
    }
    if choice.arrival {
        let arrival = &mut stats.arrival;
        if in_debt {
            arrival.open += 1;
            arrival.longest_open = arrival.longest_open.max(choice.debt);
        } else if choice.debt > 0 || required < choice.counted_top {
            arrival.completed = arrival.completed.saturating_add(1);
            arrival.long += u32::from(choice.debt > LONG_WAIT);
        }
    } else {
        let waits = if choice.debt_held { &mut stats.pool_waits } else { &mut stats.waits };
        if in_debt {
            waits.still_open(choice.debt);
        } else {
            if choice.debt > 0 || required < choice.counted_top {
                waits.complete(choice.debt);
            }
            if choice.debt > 0 {
                let reason = choice.reason();
                stats.reasons.waited[reason as usize] += 1;
                stats.reasons.long[reason as usize] += u32::from(choice.debt > LONG_WAIT);
            }
        }
    }
    if !in_debt {
        (choice.debt, choice.debt_held, choice.held_by, choice.held_over) = (0, false, [0; 3], false);
        choice.arrival = false;
    }
    choice.counted_top = top;
    in_debt
}

/// Asks the server for `texture`'s levels from `top` to `on_gpu`, the texture's top, that aren't on their
/// way, the nearest first, at `start`'s priority; with `None`, it asks for none it hasn't already. A level
/// that failed stops the texture under it; one the server says is ready but never handed over here (it was
/// uploaded for another renderer) goes back, to be asked for again.
fn ask_levels(
    texture: AssetId,
    wanted: &mut Wanted,
    top: u32,
    on_gpu: u32,
    start: Option<LoadPriority>,
    server: &mut AssetServer,
    give_back: &mut Vec<(AssetId, u32)>,
) {
    for index in (top..on_gpu).rev() {
        if wanted.failed.is_some_and(|failed| index <= failed) {
            break;
        }
        if let Some(handle) = wanted.handles.get(&index) {
            match server.state(handle) {
                LoadState::Loading => {}
                LoadState::Ready if wanted.arrived.contains_key(&index) => {}
                LoadState::Ready => {
                    wanted.handles.remove(&index);
                    give_back.push((texture, index));
                }
                LoadState::Failed(error) => {
                    tracing::warn!(target: LOG_TARGET, %texture, level = index, %error, "a texture level failed");
                    wanted.handles.remove(&index);
                    wanted.failed = Some(index);
                    give_back.push((texture, index));
                }
            }
            continue;
        }
        let Some(priority) = start else { continue };
        match server.load_with::<TextureLevel>(TextureLevel::id(texture, index), priority) {
            Ok(handle) => {
                wanted.handles.insert(index, handle);
            }
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %texture, level = index, %error, "a texture level can't load");
                wanted.failed = Some(index);
            }
        }
    }
}

/// Raises `texture`, asset `id`, by the levels that have come just above its top, no higher than `top`, if
/// the frame's budget allows: at once on the frame's thread, or with [`RaiseStaging::Worker`] staged by a worker
/// and landed by a later update (M6 J4). A raise in flight lands first, waiting for its worker if `unlimited` (a
/// capture's finishing, which raises on the frame), and the levels come above it are raised in the same call, as
/// the frame's arm raises them: staged on from a landed raise; or, while it's writing, staged again with them, its
/// own levels' bytes counted once already, as are those of a raise `dropped` at its staged top by a lower this
/// update. So on the walk's own paths the top the plan reads (the staged one) is the frame's arm's, update for update,
/// whenever the worker lands. Three rare paths unstage the whole raise instead, so the next plan reads the GPU top
/// for an update and the raise staged again is charged in full: a new version of a staged level (hot reload), a
/// staged level unloaded (a pack's removal), and a worker's failure in play (`RaiseDropped`). Returns whether it
/// tried.
#[expect(clippy::too_many_arguments, reason = "the walk's state for one texture, split by field")]
fn raise(
    id: AssetId,
    wanted: &mut Wanted,
    texture: &mut GpuTexture,
    top: u32,
    dropped: Option<u32>,
    renderer: &mut Renderer,
    unlimited: bool,
    staging: RaiseStaging,
    give_back: &mut Vec<(AssetId, u32)>,
) -> bool {
    let mut tried = false;
    // The levels from here to the texture's top were counted against an earlier update's budget.
    let mut charged = dropped;
    if let Some(staged) = wanted.staging {
        tried = true;
        let on_gpu = texture.top();
        match renderer.land_raise(id, texture, unlimited) {
            Ok(RaiseLanding::Writing) => charged = Some(staged),
            Err(sapphire_render::RenderError::RaiseDropped(_)) => {
                // Its staging was dropped (a worker that failed, or a capture's wait that ran out): the levels stay
                // come, raised on the frame now by a capture, and staged again by the next update otherwise. Never
                // the texture's failure.
                wanted.staging = None;
                tracing::debug!(target: LOG_TARGET, %id, "a staged raise was dropped; raising it again");
                if !unlimited {
                    return true;
                }
            }
            landed => {
                wanted.staging = None;
                raised(id, wanted, staged..on_gpu, landed.map(|_| ()), give_back);
            }
        }
    }
    let on_gpu = texture.top();
    let Some(new_top) = (top..on_gpu).rev().take_while(|index| wanted.arrived.contains_key(index)).last()
    else {
        return tried;
    };
    if wanted.staging.is_some_and(|staged| new_top >= staged) {
        // Writing still, and nothing's come above it.
        return true;
    }
    let charged = charged.unwrap_or(on_gpu).clamp(new_top, on_gpu);
    let levels: Vec<&ArchivedTextureLevel> =
        (new_top..on_gpu).map(|index| wanted.arrived[&index].level.view()).collect();
    let size =
        |levels: &[&ArchivedTextureLevel]| levels.iter().map(|level| level.data().len() as u64).sum::<u64>();
    let (bytes, counted) = (size(&levels[..]), size(&levels[(charged - new_top) as usize..]));
    let fresh = bytes - counted;
    if !unlimited && fresh > 0 && !renderer.may_raise(fresh) {
        return tried;
    }
    if staging == RaiseStaging::Worker {
        drop(levels);
        let data: Vec<CpuResident<TextureLevel>> =
            (new_top..on_gpu).map(|index| wanted.arrived[&index].level.clone()).collect();
        // Staging it again cancels the raise writing, if any.
        match renderer.stage_raise(id, texture, &data, counted) {
            Ok(()) => wanted.staging = Some(new_top),
            Err(error) => {
                if wanted.staging.take().is_some() {
                    renderer.cancel_raise(id);
                }
                raised(id, wanted, new_top..on_gpu, Err(error), give_back);
            }
        }
        return true;
    }
    if wanted.staging.take().is_some() {
        // Staged before the arm switched to the frame's: raised here whole instead.
        renderer.cancel_raise(id);
    }
    let result = renderer.raise_texture(id, texture, &levels);
    drop(levels);
    raised(id, wanted, new_top..on_gpu, result, give_back);
    true
}

/// Notes a raise of texture `id` by `levels`: written to the GPU, or, failed, the texture kept under them and
/// what's held above its top given back.
fn raised(
    id: AssetId,
    wanted: &mut Wanted,
    levels: std::ops::Range<u32>,
    result: Result<(), sapphire_render::RenderError>,
    give_back: &mut Vec<(AssetId, u32)>,
) {
    let on_gpu = levels.end;
    match result {
        Ok(()) => {
            for index in levels {
                // A staged raise's levels stay come until it lands (`unstage` drops it otherwise).
                if let Some(arrived) = wanted.arrived.remove(&index) {
                    wanted.written.insert(index, arrived.version);
                }
            }
        }
        Err(error) => {
            tracing::warn!(target: LOG_TARGET, %id, %error, "a texture couldn't be raised");
            wanted.failed = Some(on_gpu - 1);
            wanted.let_go(id, |index| index >= on_gpu, give_back);
        }
    }
}

/// Drops the raise in flight for texture `id`, if any, by `cancels` (the next [`TextureLevels::follow`]
/// tells the renderer): its staged levels are being let go of.
fn unstage(id: AssetId, wanted: &mut Wanted, cancels: &mut Vec<AssetId>) {
    if wanted.staging.take().is_some() {
        cancels.push(id);
    }
}

/// Wakes `wanted` if it's idle: its share leaves `sums`, and the estimates it slept through, `estimates` less those
/// it went idle at, count as unseen if the views didn't read it.
fn woken(wanted: &mut Wanted, sums: &mut IdleSums, estimates: u32) {
    if let Some(idle) = wanted.idle.take() {
        sums.take(&idle);
        if idle.unread {
            let slept = estimates.wrapping_sub(idle.since);
            wanted.choice.unseen = wanted.choice.unseen.saturating_add(slept);
        }
    }
}

/// The textures the skip walk visits (M6 J4), in ID order: a sorted vector, so a frame whose textures wake and rest
/// reuses its room rather than allocating a tree's nodes.
#[derive(Debug, Default)]
struct Busy(Vec<AssetId>);

impl Busy {
    fn insert(&mut self, id: AssetId) {
        if let Err(at) = self.0.binary_search(&id) {
            self.0.insert(at, id);
        }
    }

    fn remove(&mut self, id: &AssetId) {
        if let Ok(at) = self.0.binary_search(id) {
            self.0.remove(at);
        }
    }

    fn iter(&self) -> std::slice::Iter<'_, AssetId> {
        self.0.iter()
    }

    fn len(&self) -> usize {
        self.0.len()
    }

    fn clear(&mut self) {
        self.0.clear();
    }

    fn retain(&mut self, keep: impl FnMut(&AssetId) -> bool) {
        self.0.retain(keep);
    }
}

impl<'a> IntoIterator for &'a Busy {
    type Item = &'a AssetId;
    type IntoIter = std::slice::Iter<'a, AssetId>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// Visits each texture of `textures` the walk visits, in ID order: every one, or with `busy`, those alone.
fn each(
    textures: &mut BTreeMap<AssetId, Wanted>,
    busy: Option<&Busy>,
    mut visit: impl FnMut(AssetId, &mut Wanted),
) {
    match busy {
        None => {
            for (&id, wanted) in textures.iter_mut() {
                visit(id, wanted);
            }
        }
        Some(busy) => {
            for &id in busy {
                if let Some(wanted) = textures.get_mut(&id) {
                    visit(id, wanted);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
