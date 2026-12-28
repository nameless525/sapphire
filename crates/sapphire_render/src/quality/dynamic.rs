//! Dynamic resolution (spec §5.12 "Quality tiers", §6.3's first response to heat): a controller
//! that lowers the render scale below the tier's base while the GPU frame runs over its budget,
//! and raises it back once there is room.
//!
//! # Model
//!
//! GPU time is taken to grow with the scene's pixel count, so each sample gives a *load*: time
//! per scene pixel, smoothed over samples. The scale moves in steps of [`STEP`] of the base (5%),
//! never below the tier's floor, and the controller holds the predicted time in a band:
//!
//! - **Down** when the smoothed time is over the budget: straight to the largest step whose
//!   predicted time is under the low-water mark (85% of the budget), at most three steps at
//!   once, so one bad estimate can't throw the picture to the floor.
//! - **Up** one step at a time, only when the step up is predicted to stay under the low-water
//!   mark, and only after the scale has held for 30 rendered frames (half a second at 60 Hz,
//!   one second at 30 Hz). A step up that fits the band
//!   can't trigger the next step down, which is why the controller doesn't oscillate: time also
//!   has a part that doesn't scale with pixels (fixed per-pass costs), which makes every
//!   prediction of a step up pessimistic and of a step down optimistic, so it settles from above
//!   instead of overshooting.
//! - **Only frames that draw the world count** ([`DynamicResolution::hold`]). One held under a modal screen, or
//!   with no world at all, takes a fraction of the time at no scale, so judging by it would raise the scale for
//!   the frames that draw again: through such frames the controller stands still, and their timings, which come
//!   back late, are never used.
//! - **After a change** it decides nothing until a sample of a frame drawn at the new scale has
//!   come back: GPU timings arrive one to three frames late, and judging the new scale by old
//!   frames is what makes naive controllers ring.
//! - **On a phone the scale goes down only for frames the GPU makes late** ([`ResolutionBudget::holds_on_pace`]). A
//!   phone lowers its GPU's clock until the frame's work nearly fills the frame, so a scene it draws with ease can
//!   read as over the budget. Judged by that alone the controller would go to its floor, and the ladder after it to
//!   a lower frame rate and tier, with no frame ever late. So there a time is over only while the frames' own
//!   lengths are on average more than 3% over their pace, and only frames whose GPU fills seven eighths of the pace
//!   count as late: one whose GPU was done sooner is late for something else, which fewer pixels don't help. (A
//!   Galaxy S10e's GPU filled 1.19 of the pace where it was the limit; in lighter views it filled at most 0.83, and
//!   frames still came up to 9% late.) Short of that a time says nothing of the room left ([`Pressure::Paced`]).
//!   The share is of the pace: a phone whose GPU does fill that much is taken to be late for it, even where
//!   something else is slower still.
//! - **A phone tries the way back up**, since such a time may never show the room there is: 600 frames after the
//!   last change, with the GPU making none late, it takes one step up. If that does make them late it goes back to
//!   where it was and waits twice as long before the next, up to 4,800 frames; a step that stands as long as its wait
//!   halves it again. So one hitch costs the picture half a minute at 60 fps, not the rest of the session, and a steady load
//!   is asked seldom.
//!
//! # The ladder above it
//!
//! The thermal ladder ([`super::ladder`]) sets a ceiling ([`DynamicResolution::set_ceiling`]): the
//! controller works between its floor and the ceiling, and a ceiling under the floor holds the scale at
//! the ceiling (Mobile-Low's 0.75 rung under its 0.85 floor). Off, the controller renders at the
//! ceiling. It tells the ladder how loaded the GPU is ([`DynamicResolution::pressure`]): over budget
//! at its lowest scale, which the ladder answers with its next rung, or the share of the budget the
//! frame takes, which says whether a rung can come back, or only that the frame keeps its pace
//! ([`Pressure::Paced`]). A frame-rate cap stretches its budgets ([`DynamicResolution::set_budget`])
//! without losing its estimate.
//!
//! Steps keep the frame graph's transient pool from making new textures for every frame: each
//! step is one new set of scene-sized targets, and the pool keeps one spare set, for 60 frames at
//! most (`sapphire_rhi::EVICT_AFTER_FRAMES`).
//!
//! # Signals
//!
//! - **GPU time** ([`ResolutionSignal::GpuTime`]): the frame graph's pass span
//!   ([`GpuTimings::span`](crate::graph::GpuTimings::span)), against the tier's GPU frame
//!   budget. It needs timestamp queries and [`GraphExecutor::set_gpu_timing`] on. While the first
//!   timings of a new executor are still on their way (at startup, after device loss) the
//!   controller waits rather than falling back: those frames' lengths include loading. A phone's frame
//!   lengths, where the app passes them, say whether an over counts (above).
//! - **Frame time** ([`ResolutionSignal::FrameTime`]), only on devices without timestamp
//!   queries: the CPU's frame time against the tier's frame. A vsync-paced frame sits at the
//!   budget whatever its headroom, so this signal counts only a missed vsync as over (115%), starts
//!   from a frame that kept its pace, as one refresh more can be the display's cadence (60 fps at 90 Hz), and
//!   raises the scale only when frames come in well under the budget (without vsync); on a paced
//!   display a scale the load lowered holds, and one a ceiling lowered goes back with the ceiling, as
//!   no frame would ever say there is room for it. It can't tell a CPU-bound frame from a GPU-bound
//!   one either, and the app passes no length for frames that weren't steady (nothing presented, or a
//!   GPU stack or renderer rebuilt).
//!
//! [`GraphExecutor::set_gpu_timing`]: crate::graph::GraphExecutor::set_gpu_timing

use std::time::Duration;

use crate::graph::GraphExecutor;

/// The scale moves in steps of this fraction of the base.
pub const STEP: f32 = 0.05;
/// How far each sample moves the smoothed load toward itself.
const SMOOTHING: f32 = 0.2;
/// Predicted times must stay under this fraction of the budget for the scale to rise, and a
/// drop aims under it. The ladder brings a rung back under it too.
pub const LOW_WATER: f32 = 0.85;
/// Where the frame-time signal counts as over: a vsync-paced frame lands right on its budget.
const FRAME_TIME_HIGH_WATER: f32 = 1.15;
/// The most steps one decision drops.
const MAX_DROP_STEPS: u32 = 3;
/// Frames the scale holds after a change before it may rise.
const RAISE_HOLD_FRAMES: u64 = 30;
/// Frames after a change of pace or scale whose lengths don't count: those under way, and the display's own time to
/// change rate.
const PACE_FRAMES: u64 = 8;
/// Frames keep their pace while their smoothed length is at most this many times it: past it, 60 frames a second lose
/// one refresh of 60 Hz in 33, and 30 one in 17.
const ON_PACE: f32 = 1.03;
/// The share of its pace a GPU fills, at least, when it is what makes a phone's frames late.
const FILLS: f32 = 0.875;
/// How far each frame's length moves that smoothed length: over about 100 frames, so a stutter of two isn't taken for
/// a load.
const LENGTH_SMOOTHING: f32 = 0.01;
/// The most that smoothed length grows to, however late the frames: 41 frames in time bring it back to [`ON_PACE`],
/// long before the ladder's next rung is due.
const BEHIND: f32 = 1.045;
/// Frames after the last change of scale or pace before a phone tries a step up, at first and at most.
const FIRST_TRY: u64 = 600;
const LAST_TRY: u64 = 4800;
/// The longest a frame counts as, in paces: one long load is one late frame.
const LONGEST: f32 = 2.0;
/// Frames whose scales are remembered for timings that come back late.
const HISTORY: usize = 8;

/// How loaded the GPU is, by a controller's last decision: what the thermal ladder reads
/// ([`super::ladder`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Pressure {
    /// At its lowest scale, this fraction of the base, and still predicted over budget.
    Over(f32),
    /// Within budget: the share of it the frame is predicted to take at the scale chosen.
    Within(f32),
    /// The frame keeps its pace, on a device that times no GPU passes, or the GPU makes none late on a phone, which
    /// may have lowered its clock to fill the frame ([`ResolutionBudget::holds_on_pace`]): how much room is left,
    /// nothing says.
    Paced,
    /// Nothing measured, or no usable time budget.
    #[default]
    Unknown,
}

/// What a controller follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolutionSignal {
    /// The frame graph's GPU pass span, against the GPU frame budget.
    GpuTime,
    /// The CPU frame time, against the frame budget, where the device has no GPU timings.
    FrameTime,
}

/// What a controller holds the frame to: the tier's budgets and how far it may lower the scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolutionBudget {
    /// The GPU frame (spec §3.1's GPU frame column).
    pub gpu_frame: Duration,
    /// The whole frame at the tier's frame rate.
    pub frame: Duration,
    /// The lowest fraction of the base scale it renders at, in (0, 1].
    pub floor: f32,
    /// Whether a GPU time over the budget counts only while it makes frames late: a phone's, whose GPU's clock follows
    /// its load (the [module docs](self)). It needs the frames' lengths ([`FrameTiming::frame_time`]): until
    /// one comes the GPU's time alone decides.
    pub holds_on_pace: bool,
}

/// One frame's measurements, as the app has them before recording the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameTiming {
    /// The frame about to be recorded, counted the way [`GraphExecutor::frames`] counts
    /// executed graphs (the next one is `frames() + 1`).
    pub frame: u64,
    /// The newest GPU timings: the frame they measured and its GPU time. `None` while the
    /// device has no timestamp queries or timing is off, and until a new executor's first
    /// timings come back.
    pub gpu: Option<(u64, Duration)>,
    /// The CPU time of the last frame, start to start. Zero for a frame that wasn't steady
    /// (nothing presented, or something rebuilt), which then counts for nothing.
    pub frame_time: Duration,
}

impl FrameTiming {
    /// The measurements `executor`, which ran the frames so far, has for the next one.
    pub fn new(executor: &GraphExecutor, frame_time: Duration) -> Self {
        Self {
            frame: executor.frames() + 1,
            gpu: executor.gpu_timings().map(|timings| (timings.frame, timings.span())),
            frame_time,
        }
    }
}

/// Enough steps to reach `floor`; the last one stops at it.
fn levels_to(floor: f32) -> u32 {
    ((1.0 - floor) / STEP - 1e-4).ceil().max(0.0) as u32
}

/// The factor `level` steps down, within `floor` and `top`.
fn factor_between(level: u32, floor: f32, top: f32) -> f32 {
    (1.0 - level as f32 * STEP).clamp(floor, top)
}

/// The whole steps that stay at or above `ceiling`.
fn levels_within(ceiling: f32) -> u32 {
    ((1.0 - ceiling) / STEP + 1e-4).floor().max(0.0) as u32
}

/// A dynamic-resolution controller (see the [module docs](self)). It is the hook later tuning
/// builds on: thermal input, per-pass budgets and an upscaler's own ranges replace the inputs and
/// constants, not the shape.
#[derive(Clone, Debug)]
pub struct DynamicResolution {
    budget: ResolutionBudget,
    /// The lowest factor the renderer can realize from the base scale ([`Self::limit_floor`]).
    limit: f32,
    /// The ladder's ceiling ([`Self::set_ceiling`]).
    ceiling: f32,
    /// The lowest factor: the budget's floor, or the ceiling under it, but never under the limit.
    floor: f32,
    /// The highest: the ceiling, or the limit over it.
    top: f32,
    /// The device times GPU passes, so the controller follows GPU time (and on a phone the frames' lengths with it).
    gpu_timings: bool,
    enabled: bool,
    /// Steps below the base: the factor is `1 − level × STEP`, within the floor and the top.
    level: u32,
    /// The level the load asked for, which a ceiling may hold the scale below.
    asked: u32,
    /// The first frame whose length counts ([`Self::forget_pace`]).
    paced_from: u64,
    /// The frames' smoothed length, in paces, while [`ResolutionBudget::holds_on_pace`] asks, where one the GPU didn't
    /// fill counts as in time: `None` until a frame had a length.
    length: Option<f32>,
    /// Whether the GPU's time was past its high mark by the last decision, on a phone [`FILLS`] of the pace: only then
    /// is a late frame the GPU's.
    fills: bool,
    /// The first frame whose length goes into it ([`Self::restart_length`]).
    lengths_from: u64,
    /// The newest frame it was told of, held ones too.
    newest: u64,
    /// The level the last step up was tried from, until it has stood for [`Self::try_after`] frames.
    tried_from: Option<u32>,
    /// Frames since the last change before the next is tried.
    try_after: u64,
    min_level: u32,
    max_level: u32,
    /// The load by its last decision, at the scale it chose.
    pressure: Pressure,
    signal: Option<ResolutionSignal>,
    /// Smoothed seconds per scene pixel for `signal`.
    load: Option<f32>,
    /// Recent frames: number, factor and scene pixels.
    history: [(u64, f32, f32); HISTORY],
    /// The newest frame a sample was taken from.
    sampled: u64,
    /// The frame the factor last changed at.
    changed_at: u64,
    changes: u64,
}

/// A controller's state, for the stats overlay (rule R9).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DynamicResolutionStats {
    pub enabled: bool,
    /// The fraction of the base scale it renders at.
    pub factor: f32,
    pub floor: f32,
    /// The ladder's ceiling on the factor.
    pub ceiling: f32,
    /// The load the ladder reads.
    pub pressure: Pressure,
    /// What it follows, once it has a sample.
    pub signal: Option<ResolutionSignal>,
    /// The time it predicts for the current scale.
    pub estimate: Option<Duration>,
    /// Its band for the signal (GPU time until it has one): it drops the scale over `high`, on a phone only for
    /// frames the GPU makes late, and raises it while the step up stays under `low`, or on a phone to try it.
    pub low: Duration,
    pub high: Duration,
    /// Scale changes since it was made.
    pub changes: u64,
}

impl DynamicResolution {
    /// A controller holding frames to `budget`, off until [`Self::set_enabled`]. `gpu_timings`
    /// says the device has timestamp queries ([`DeviceProfile::timestamps`]), so it follows GPU
    /// time; without them it follows the frame time.
    ///
    /// [`DeviceProfile::timestamps`]: super::DeviceProfile::timestamps
    pub fn new(budget: ResolutionBudget, gpu_timings: bool) -> Self {
        let floor = if budget.floor.is_finite() { budget.floor.clamp(f32::EPSILON, 1.0) } else { 1.0 };
        Self {
            budget: ResolutionBudget { floor, ..budget },
            limit: f32::EPSILON,
            ceiling: 1.0,
            floor,
            top: 1.0,
            gpu_timings,
            enabled: false,
            level: 0,
            asked: 0,
            paced_from: 0,
            length: None,
            fills: false,
            lengths_from: 0,
            newest: 0,
            tried_from: None,
            try_after: FIRST_TRY,
            min_level: 0,
            max_level: levels_to(floor),
            pressure: Pressure::Unknown,
            signal: None,
            load: None,
            history: [(0, 1.0, 0.0); HISTORY],
            sampled: 0,
            changed_at: 0,
            changes: 0,
        }
    }

    /// Holds the factor at or above `floor` as well as the budget's: what the renderer can realize
    /// from the base scale (`MIN_RENDER_SCALE / base`). Below that the scene stays the same size
    /// while the factor and its pixels went on falling, and the load came out wrong.
    pub fn limit_floor(&mut self, floor: f32) {
        self.limit = if floor.is_finite() { floor.clamp(f32::EPSILON, 1.0) } else { 1.0 };
        self.bound();
    }

    /// Holds the factor at or under `ceiling` (the ladder's [`Rung::Scale`](super::Rung::Scale)), but
    /// never under the renderer's limit. Under the budget's floor it holds the factor there.
    pub fn set_ceiling(&mut self, ceiling: f32) {
        self.ceiling = if ceiling.is_finite() { ceiling.clamp(f32::EPSILON, 1.0) } else { 1.0 };
        self.bound();
    }

    /// Holds frames to `budget` from now on, keeping the scale and the estimate: a frame-rate cap's
    /// longer frame.
    pub fn set_budget(&mut self, budget: ResolutionBudget) {
        let floor = if budget.floor.is_finite() { budget.floor.clamp(f32::EPSILON, 1.0) } else { 1.0 };
        if budget.frame != self.budget.frame {
            self.forget_pace();
            self.restart_length();
            self.restart_tries();
        }
        self.budget = ResolutionBudget { floor, ..budget };
        self.pressure = Pressure::Unknown;
        self.bound();
    }

    /// How loaded the GPU is by the last decision (see the [module docs](self)): what the thermal
    /// ladder reads. Off it measures nothing.
    pub fn pressure(&self) -> Pressure {
        if self.enabled { self.pressure } else { Pressure::Unknown }
    }

    /// The load when releasing a ladder rung. A ceiling below the tier floor holds the factor
    /// down only until the rung goes. Allow for any immediate jump in pixels before testing room.
    pub(super) fn recovery_pressure(&self, ceiling: f32) -> Pressure {
        match self.pressure() {
            Pressure::Within(share) => {
                let floor = self.budget.floor.min(ceiling).max(self.limit);
                let increase = (floor / self.factor()).max(1.0);
                Pressure::Within(share * increase * increase)
            }
            other => other,
        }
    }

    /// Fits the levels to the limit, the floor and the ceiling.
    fn bound(&mut self) {
        self.top = self.ceiling.max(self.limit);
        self.floor = self.budget.floor.min(self.top).max(self.limit);
        self.min_level = levels_within(self.top);
        self.max_level = levels_to(self.floor).max(self.min_level);
        // Timed frames raise the scale under a ceiling that went; paced ones never would, nor would a phone's whose
        // clock fills the pace.
        let times_room = self.gpu_timings && !self.budget.holds_on_pace;
        let from = if times_room { self.level } else { self.asked };
        let level = if self.enabled { from.clamp(self.min_level, self.max_level) } else { self.min_level };
        if level != self.level {
            self.level = level;
            self.tried_from = None;
            self.pressure = Pressure::Unknown;
            self.changes += 1;
            self.forget_pace();
            self.restart_length();
        }
    }

    /// Without GPU timings, drops the estimate as the ladder changes the frames' pace or pixels: a paced frame's
    /// length was its pace, not its work, and would say the next pace or scale is missed.
    fn forget_pace(&mut self) {
        if !self.gpu_timings {
            self.load = None;
            self.paced_from = self.newest_frame() + PACE_FRAMES;
        }
    }

    /// Starts the frames' length again from their pace, as it or the scale changes: what came late before says
    /// nothing of the frames after, nor do those under way.
    fn restart_length(&mut self) {
        self.length = self.length.map(|_| 1.0);
        self.lengths_from = self.newest + PACE_FRAMES;
    }

    /// Forgets how the steps up tried so far went.
    fn restart_tries(&mut self) {
        self.tried_from = None;
        self.try_after = FIRST_TRY;
    }

    /// Takes the last frame's length, if it had one. The first counts from the pace, as after a restart.
    fn follow_length(&mut self, timing: &FrameTiming) {
        if !self.budget.holds_on_pace || !self.gpu_timings || timing.frame_time.is_zero() {
            return;
        }
        // Frames before the first GPU time are a load's, and so are those under way when it comes.
        if self.signal.is_none() {
            self.lengths_from = timing.frame + PACE_FRAMES;
        }
        let paces = timing.frame_time.as_secs_f32() / self.budget.frame.as_secs_f32();
        let paces = if self.fills { paces.min(LONGEST) } else { 1.0 };
        let length = self.length.get_or_insert(1.0);
        if timing.frame > self.lengths_from && paces.is_finite() {
            *length = (*length + (paces - *length) * LENGTH_SMOOTHING).min(BEHIND);
        }
    }

    /// Whether a phone's GPU makes no frame late, by the last decision ([`ResolutionBudget::holds_on_pace`]): its time
    /// may then be its clock's doing.
    pub(super) fn keeps_pace(&self) -> bool {
        self.signal == Some(ResolutionSignal::GpuTime) && self.judges_lengths() && !self.over()
    }

    /// Whether it knows which late frames are the GPU's: on a phone that times its passes, once a frame had a length.
    pub(super) fn blames_the_gpu(&self) -> bool {
        self.gpu_timings && self.judges_lengths()
    }

    /// Whether the GPU was over by the last decision: on a phone, only if it makes frames late.
    fn over(&self) -> bool {
        let late = self.length.is_some_and(|length| length > ON_PACE);
        self.fills && (late || self.signal != Some(ResolutionSignal::GpuTime) || !self.judges_lengths())
    }

    /// Whether the frames' lengths say if a GPU time over the budget counts.
    fn judges_lengths(&self) -> bool {
        self.budget.holds_on_pace && self.length.is_some()
    }

    /// Turns the controller on or off. Off, it renders at the base scale and forgets its
    /// estimate.
    pub fn set_enabled(&mut self, enabled: bool) {
        if enabled == self.enabled {
            return;
        }
        self.enabled = enabled;
        if !enabled && self.level != self.min_level {
            self.changes += 1;
        }
        self.level = self.min_level;
        self.asked = 0;
        self.pressure = Pressure::Unknown;
        self.signal = None;
        self.load = None;
        self.restart_length();
        self.restart_tries();
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Takes the frame's measurements and returns the fraction of the base scale to render
    /// `timing.frame` at, in `[floor, 1]`. `base_pixels` is the scene's pixel count at the
    /// base scale. Call it once per recorded frame; it allocates nothing.
    ///
    /// Frame numbers that go backwards mean a new frame graph executor (after device loss): the
    /// controller keeps its scale and estimate and starts counting frames again.
    pub fn update(&mut self, timing: &FrameTiming, base_pixels: f32) -> f32 {
        self.follow_executor(timing.frame);
        if !base_pixels.is_finite() || base_pixels <= 0.0 {
            return self.factor();
        }
        if self.enabled {
            self.follow_length(timing);
        }
        if self.enabled
            && let Some((signal, time, pixels)) = self.sample(timing)
            && self.sampled >= self.paced_from
        {
            self.observe(signal, time, pixels);
            self.decide(timing.frame, base_pixels);
        }
        let factor = self.factor();
        let slot = (timing.frame % HISTORY as u64) as usize;
        self.history[slot] = (timing.frame, factor, base_pixels * factor * factor);
        factor
    }

    /// In place of [`Self::update`], for a frame that draws no world (one held under a modal screen): the
    /// controller keeps its scale, its estimate and its pressure, and takes nothing from `timing` but the frame's
    /// number. The frame never enters its history, so its own timing, which comes back later, is never used, and
    /// the hold on a raise counts only frames that draw.
    pub fn hold(&mut self, timing: &FrameTiming) {
        self.follow_executor(timing.frame);
        self.changed_at = (self.changed_at + 1).min(timing.frame);
        self.lengths_from += 1;
    }

    /// Starts the frame count again if `frame` is behind it: a new frame graph executor's.
    fn follow_executor(&mut self, frame: u64) {
        if frame < self.newest_frame() {
            self.history = [(0, 1.0, 0.0); HISTORY];
            self.sampled = 0;
            self.changed_at = 0;
            self.paced_from = 0;
            self.lengths_from = PACE_FRAMES;
        }
        self.newest = frame;
    }

    fn newest_frame(&self) -> u64 {
        self.history.iter().map(|&(frame, ..)| frame).max().unwrap_or(0)
    }

    /// The fraction of the base scale the controller renders at now.
    pub fn factor(&self) -> f32 {
        self.factor_at(self.level)
    }

    pub fn stats(&self) -> DynamicResolutionStats {
        let (low, high) = self.water_marks(self.signal.unwrap_or(ResolutionSignal::GpuTime));
        let estimate = self.load.zip(self.last_pixels()).map(|(load, pixels)| load * pixels);
        DynamicResolutionStats {
            enabled: self.enabled,
            factor: self.factor(),
            floor: self.floor,
            ceiling: self.ceiling,
            pressure: self.pressure(),
            signal: self.signal,
            estimate: estimate.and_then(|time| Duration::try_from_secs_f32(time).ok()),
            low: Duration::try_from_secs_f32(low).unwrap_or(Duration::MAX),
            high: Duration::try_from_secs_f32(high).unwrap_or(Duration::MAX),
            changes: self.changes,
        }
    }

    fn factor_at(&self, level: u32) -> f32 {
        factor_between(level, self.floor, self.top)
    }

    /// The pixels of the newest remembered frame.
    fn last_pixels(&self) -> Option<f32> {
        self.history
            .iter()
            .max_by_key(|(frame, ..)| *frame)
            .map(|&(_, _, pixels)| pixels)
            .filter(|&p| p > 0.0)
    }

    /// The newest measurement not used yet, with the scene pixels of the frame it measured.
    fn sample(&mut self, timing: &FrameTiming) -> Option<(ResolutionSignal, Duration, f32)> {
        let (signal, frame, time) = match timing.gpu {
            Some((frame, time)) => (ResolutionSignal::GpuTime, frame, time),
            // Timings are on their way; frame lengths now would include whatever held them up.
            None if self.gpu_timings => return None,
            // The last frame's length, which the frame before this one took.
            None => (ResolutionSignal::FrameTime, timing.frame.checked_sub(1)?, timing.frame_time),
        };
        if frame <= self.sampled || time.is_zero() {
            return None;
        }
        self.sampled = frame;
        // Frames older than the history are too old to say what they rendered at.
        let &(_, _, pixels) = self.history.iter().find(|(remembered, ..)| *remembered == frame)?;
        (pixels > 0.0 && (time.as_secs_f32() / pixels).is_finite()).then_some((signal, time, pixels))
    }

    fn observe(&mut self, signal: ResolutionSignal, time: Duration, pixels: f32) {
        if self.signal != Some(signal) {
            self.signal = Some(signal);
            self.load = None;
        }
        let load = time.as_secs_f32() / pixels;
        // The first length alone may be a refresh over the pace by the display's cadence: weigh it like any other.
        let paced = (signal == ResolutionSignal::FrameTime).then(|| self.budget.frame.as_secs_f32() / pixels);
        self.load = Some(match self.load.or(paced) {
            Some(smoothed) => smoothed + (load - smoothed) * SMOOTHING,
            None => load,
        });
    }

    fn decide(&mut self, frame: u64, base_pixels: f32) {
        // Judge the current scale only by frames drawn at it.
        if self.sampled < self.changed_at {
            return;
        }
        let (Some(signal), Some(load)) = (self.signal, self.load) else { return };
        let (low, high) = self.water_marks(signal);
        if low == 0.0 || !(load * base_pixels).is_finite() {
            self.pressure = Pressure::Unknown;
            return;
        }
        let (floor, top) = (self.floor, self.top);
        let time_at = |level: u32| load * base_pixels * factor_between(level, floor, top).powi(2);
        let time = time_at(self.level);
        self.fills = time > high;
        let (over, keeps_pace) = (self.over(), self.keeps_pace());
        let held = frame.saturating_sub(self.changed_at);
        // Since the frames' lengths count: a new pace starts it again, as a new scale does.
        let stood = frame.saturating_sub(self.lengths_from);
        if self.tried_from.is_some() && stood >= self.try_after {
            self.tried_from = None;
            self.try_after = (self.try_after / 2).max(FIRST_TRY);
        }
        // Whether the step up tried last didn't stand: that is no load for the ladder.
        let mut undone = false;
        let next = if over {
            if let Some(level) = self.tried_from.take() {
                undone = true;
                self.try_after = (self.try_after * 2).min(LAST_TRY);
                level
            } else {
                // The first step down whose predicted time is under the low-water mark.
                let deepest = (self.level + MAX_DROP_STEPS).min(self.max_level);
                (self.level + 1..=deepest).find(|&level| time_at(level) <= low).unwrap_or(deepest)
            }
        } else if self.level > self.min_level && held >= RAISE_HOLD_FRAMES && time_at(self.level - 1) <= low {
            self.tried_from = None;
            self.level - 1
        } else if self.level > self.min_level && stood >= self.try_after && keeps_pace {
            self.tried_from = Some(self.level);
            self.level - 1
        } else {
            self.level
        };
        if next != self.level {
            self.level = next;
            self.asked = next;
            self.changed_at = frame;
            self.changes += 1;
            self.restart_length();
        }
        // The ladder's reading, until a frame at a new scale says otherwise.
        let time = load * base_pixels * self.factor().powi(2);
        self.pressure = if self.level == self.max_level && over && time > high && !undone {
            Pressure::Over(self.factor_at(self.level))
        } else if (keeps_pace || undone) && time > low
            || signal == ResolutionSignal::FrameTime && (low..=high).contains(&time)
        {
            Pressure::Paced
        } else {
            let share = time * LOW_WATER / low;
            if share.is_finite() { Pressure::Within(share) } else { Pressure::Unknown }
        };
    }

    /// The band for `signal`, in seconds: (low, high).
    fn water_marks(&self, signal: ResolutionSignal) -> (f32, f32) {
        match signal {
            ResolutionSignal::GpuTime => {
                let budget = self.budget.gpu_frame.as_secs_f32();
                let fills = if self.judges_lengths() { self.budget.frame.as_secs_f32() * FILLS } else { 0.0 };
                (budget * LOW_WATER, budget.max(fills))
            }
            ResolutionSignal::FrameTime => {
                let budget = self.budget.frame.as_secs_f32();
                (budget * LOW_WATER, budget * FRAME_TIME_HIGH_WATER)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUDGET: ResolutionBudget = ResolutionBudget {
        gpu_frame: Duration::from_millis(12),
        frame: Duration::from_micros(16_667),
        floor: 0.7,
        holds_on_pace: false,
    };
    /// A 1080p scene at the base scale.
    const BASE_PIXELS: f32 = 1920.0 * 1080.0;

    /// A GPU whose frame takes `fixed` plus `per_pixel` for each scene pixel, and whose
    /// timings come back `delay` frames late.
    struct Gpu {
        fixed: f32,
        per_pixel: f32,
        delay: u64,
        /// Per frame: the time it took.
        times: Vec<Duration>,
    }

    impl Gpu {
        fn new(fixed_ms: f32, full_scale_ms: f32, delay: u64) -> Self {
            let per_pixel = (full_scale_ms - fixed_ms) / 1000.0 / BASE_PIXELS;
            Self { fixed: fixed_ms / 1000.0, per_pixel, delay, times: vec![Duration::ZERO] }
        }

        /// Runs frame `frame` at `factor` and returns the timing the app sees for the next.
        fn run(&mut self, frame: u64, factor: f32) -> FrameTiming {
            let pixels = BASE_PIXELS * factor * factor;
            self.times.push(Duration::from_secs_f32(self.fixed + self.per_pixel * pixels));
            let next = frame + 1;
            let measured = next.checked_sub(1 + self.delay).filter(|&f| f >= 1);
            FrameTiming {
                frame: next,
                gpu: measured.map(|f| (f, self.times[f as usize])),
                frame_time: BUDGET.frame,
            }
        }
    }

    /// Runs `frames` frames from `timing`, changing the load with `load(frame)` (a multiplier of
    /// the per-pixel cost), and returns each frame's factor.
    fn drive(
        controller: &mut DynamicResolution,
        gpu: &mut Gpu,
        frames: std::ops::Range<u64>,
        load: impl Fn(u64) -> f32,
        timing: &mut FrameTiming,
    ) -> Vec<f32> {
        let base = gpu.per_pixel;
        let mut factors = Vec::new();
        for frame in frames {
            gpu.per_pixel = base * load(frame);
            let factor = controller.update(timing, BASE_PIXELS);
            factors.push(factor);
            *timing = gpu.run(frame, factor);
        }
        gpu.per_pixel = base;
        factors
    }

    fn changes(factors: &[f32]) -> usize {
        factors.windows(2).filter(|pair| pair[0] != pair[1]).count()
    }

    #[test]
    fn invalid_sizes_and_missing_budgets_leave_the_controller_usable() {
        let timing = |frame| FrameTiming {
            frame,
            gpu: Some((frame - 1, Duration::from_millis(4))),
            ..FrameTiming::default()
        };
        let mut controller =
            DynamicResolution::new(ResolutionBudget { gpu_frame: Duration::ZERO, ..BUDGET }, true);
        controller.set_enabled(true);
        controller.update(&timing(1), BASE_PIXELS);
        controller.update(&timing(2), BASE_PIXELS);
        assert_eq!(controller.pressure(), Pressure::Unknown);
        assert_eq!(controller.factor(), 1.0);
        controller.set_budget(BUDGET);
        controller.update(&timing(3), BASE_PIXELS);
        let estimate = controller.stats().estimate.expect("measured");
        assert!(matches!(controller.pressure(), Pressure::Within(share) if share.is_finite()));
        for invalid in [f32::INFINITY, f32::NAN, 0.0, -1.0] {
            controller.update(&timing(4), invalid);
            assert_eq!(controller.stats().estimate, Some(estimate));
        }
        controller.update(&timing(5), f32::MAX);
        assert_eq!(controller.stats().estimate, None, "larger than a Duration");
        controller.update(&timing(6), BASE_PIXELS);
        assert!(controller.stats().estimate.is_some());
        controller.set_budget(ResolutionBudget { gpu_frame: Duration::MAX, ..BUDGET });
        assert_eq!(controller.stats().high, Duration::MAX);
    }

    #[test]
    fn off_it_renders_at_the_base_scale() {
        let mut controller = DynamicResolution::new(BUDGET, true);
        let mut gpu = Gpu::new(1.0, 30.0, 2);
        let mut timing = FrameTiming { frame: 1, ..FrameTiming::default() };
        let factors = drive(&mut controller, &mut gpu, 1..200, |_| 1.0, &mut timing);
        assert!(factors.iter().all(|&factor| factor == 1.0), "an overloaded GPU, but the controller is off");
        assert_eq!(controller.stats().changes, 0);
    }

    #[test]
    fn a_load_step_converges_inside_the_band_without_oscillating() {
        let mut controller = DynamicResolution::new(BUDGET, true);
        controller.set_enabled(true);
        // 9 ms at the base scale (under budget), then the per-pixel cost doubles at frame 100
        // (to about 17 ms) and drops back at frame 400.
        let mut gpu = Gpu::new(1.0, 9.0, 2);
        let mut timing = FrameTiming { frame: 1, ..FrameTiming::default() };
        let load = |frame: u64| if (100..400).contains(&frame) { 2.0 } else { 1.0 };
        let factors = drive(&mut controller, &mut gpu, 1..700, load, &mut timing);

        assert!(factors[..100].iter().all(|&factor| factor == 1.0), "no change while under budget");
        assert!(factors.iter().all(|&factor| (BUDGET.floor..=1.0).contains(&factor)), "in bounds");
        // It reacts within a few frames of the step and settles at one scale, inside the band.
        let settled = factors[130];
        assert!(settled < 1.0);
        assert!(factors[130..400].iter().all(|&factor| factor == settled), "steady, no oscillation");
        let time = |factor: f32| 1.0 + 16.0 * factor * factor;
        assert!(time(settled) <= 12.0, "{settled}: {} ms is over budget", time(settled));
        assert!(time(settled + STEP) > 12.0 * LOW_WATER, "the step up would leave the band");
        assert!(changes(&factors[100..130]) <= 2, "it drops in at most two decisions");
        // Monotonic both ways: down after the step, up after the load goes back.
        assert!(factors[100..400].windows(2).all(|pair| pair[1] <= pair[0]));
        assert!(factors[400..].windows(2).all(|pair| pair[1] >= pair[0]));
        assert_eq!(*factors.last().unwrap(), 1.0, "back at the base scale");
    }

    #[test]
    fn an_impossible_load_stops_at_the_floor() {
        let mut controller = DynamicResolution::new(BUDGET, true);
        controller.set_enabled(true);
        let mut gpu = Gpu::new(2.0, 60.0, 1);
        let mut timing = FrameTiming { frame: 1, ..FrameTiming::default() };
        let factors = drive(&mut controller, &mut gpu, 1..120, |_| 1.0, &mut timing);
        assert_eq!(*factors.last().unwrap(), BUDGET.floor);
        assert!(factors.iter().all(|&factor| factor >= BUDGET.floor));
        // Steps of at most three at a time: 1.0, 0.85, 0.7.
        assert_eq!(changes(&factors), 2, "{factors:?}");
    }

    #[test]
    fn the_floor_need_not_be_a_whole_step() {
        let mut controller = DynamicResolution::new(ResolutionBudget { floor: 0.72, ..BUDGET }, true);
        controller.set_enabled(true);
        let mut gpu = Gpu::new(2.0, 60.0, 1);
        let mut timing = FrameTiming { frame: 1, ..FrameTiming::default() };
        let factors = drive(&mut controller, &mut gpu, 1..120, |_| 1.0, &mut timing);
        assert_eq!(*factors.last().unwrap(), 0.72);
    }

    #[test]
    fn noise_around_the_budget_does_not_make_it_hunt() {
        let mut controller = DynamicResolution::new(BUDGET, true);
        controller.set_enabled(true);
        // 12.5 ms at the base scale, ±8% of pseudo-random noise per frame.
        let mut gpu = Gpu::new(1.0, 12.5, 2);
        let mut timing = FrameTiming { frame: 1, ..FrameTiming::default() };
        let mut state = 0x2545_f491_u32;
        let noise: Vec<f32> = (0..1000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                1.0 + 0.08 * (state as f32 / u32::MAX as f32 * 2.0 - 1.0)
            })
            .collect();
        let factors = drive(&mut controller, &mut gpu, 1..1000, |frame| noise[frame as usize], &mut timing);
        assert!(changes(&factors) <= 3, "{} changes", changes(&factors));
        assert!(factors[100..].iter().all(|&factor| factor == factors[100]));
    }

    /// A phone's GPU and its 60 Hz display: the clock is lowered until the work fills `fill` of the frame, as far as
    /// [`Self::SLOWEST`] of the full one, and a frame shows at the first refresh after it is done, never sooner
    /// than its pace.
    struct Phone {
        /// The work of a frame at full scale, at the full clock.
        full_ms: f32,
        fill: f32,
        frame: u64,
        /// When the GPU is done with the last frame, and when that frame shows, in refreshes.
        done: f64,
        shows: f64,
        timing: FrameTiming,
    }

    impl Phone {
        const SLOWEST: f32 = 0.4;
        /// Mobile-High's.
        const BUDGET: ResolutionBudget = ResolutionBudget {
            gpu_frame: Duration::from_millis(13),
            floor: 0.75,
            holds_on_pace: true,
            ..BUDGET
        };

        fn new(full_ms: f32) -> Self {
            let timing = FrameTiming { frame: 1, ..FrameTiming::default() };
            Self { full_ms, fill: 0.9, frame: 1, done: 0.0, shows: 0.0, timing }
        }

        /// Runs `frames` frames, each `late(frame)` ms late for reasons of its own, and returns their factors and
        /// how many came late.
        fn run(
            &mut self,
            controller: &mut DynamicResolution,
            frames: u64,
            late: impl Fn(u64) -> f32,
        ) -> (Vec<f32>, usize) {
            let (mut factors, mut missed) = (Vec::new(), 0);
            for _ in 0..frames {
                let factor = controller.update(&self.timing, BASE_PIXELS);
                factors.push(factor);
                let frame_ms = Self::BUDGET.frame.as_secs_f32() * 1000.0;
                let work = self.full_ms * factor * factor;
                let gpu_ms = work / (work / (self.fill * frame_ms)).clamp(Self::SLOWEST, 1.0);
                // It starts a frame once the last is done, two refreshes at most ahead of the display.
                let start = self.done.max(self.shows - 1.0);
                self.done = start + f64::from((gpu_ms + late(self.frame)) / frame_ms);
                let shows = (self.done - 1e-6).ceil().max(self.shows + 1.0);
                let refreshes = shows - self.shows;
                self.shows = shows;
                missed += usize::from(refreshes > 1.0);
                self.timing = FrameTiming {
                    frame: self.frame + 1,
                    gpu: Some((self.frame, Duration::from_secs_f32(gpu_ms / 1000.0))),
                    frame_time: Self::BUDGET.frame.mul_f64(refreshes),
                };
                self.frame += 1;
            }
            (factors, missed)
        }
    }

    fn on(budget: ResolutionBudget) -> DynamicResolution {
        let mut controller = DynamicResolution::new(budget, true);
        controller.set_enabled(true);
        controller
    }

    /// Work that a phone draws in time at a lowered clock reads as over the budget. It keeps its picture, and the
    /// ladder isn't pressed; judged by the GPU's time alone it would go to the floor.
    #[test]
    fn a_phone_that_lowers_its_clock_keeps_its_scale() {
        for full_ms in [8.0, 11.0, 14.0] {
            let mut controller = on(Phone::BUDGET);
            let (factors, missed) = Phone::new(full_ms).run(&mut controller, 3600, |_| 0.0);
            assert_eq!(missed, 0, "{full_ms} ms");
            assert!(factors.iter().all(|&factor| factor == 1.0), "{full_ms} ms");
            assert_eq!(controller.pressure(), Pressure::Paced, "{full_ms} ms");
            let stats = controller.stats();
            assert!(stats.estimate.expect("measured") > stats.high, "{full_ms} ms reads as over");

            let mut controller = on(ResolutionBudget { holds_on_pace: false, ..Phone::BUDGET });
            Phone::new(full_ms).run(&mut controller, 3600, |_| 0.0);
            assert_eq!(controller.factor(), 0.75, "{full_ms} ms by its time alone");
        }
    }

    /// Work past the full clock comes late: the scale goes down soon, and settles at the most whose frames come in
    /// time, trying the next now and then.
    #[test]
    fn a_phone_that_falls_behind_settles_where_its_frames_are_in_time() {
        // Of 16.7 ms at the full clock: 0.95 of the scale takes 15.8, 0.9 takes 16.2, 0.85 15.9 and 0.75 15.8.
        for (full_ms, settled) in [(17.5, 0.95), (20.0, 0.9), (22.0, 0.85), (28.0, 0.75)] {
            let mut controller = on(Phone::BUDGET);
            let mut phone = Phone::new(full_ms);
            let (factors, _) = phone.run(&mut controller, 120, |_| 0.0);
            assert!(factors[119] <= settled, "{full_ms} ms, two seconds in: {}", factors[119]);
            phone.run(&mut controller, 36_000, |_| 0.0);
            // An hour.
            let (factors, missed) = phone.run(&mut controller, 216_000, |_| 0.0);
            // A try every 4,800 frames, and back.
            assert!((88..=92).contains(&changes(&factors)), "{full_ms} ms: {}", changes(&factors));
            let there = factors.iter().filter(|&&factor| factor == settled).count();
            assert!(there >= 210_000, "{full_ms} ms: {there}");
            assert!(
                factors.iter().all(|&factor| (settled..settled + 0.051).contains(&factor)),
                "{full_ms} ms"
            );
            assert!(missed <= 500, "{full_ms} ms: {missed}");
            // Room at last: the waits shorten as each step stands.
            phone.full_ms = 9.0;
            let steps = ((1.0 - settled) / STEP).round() as u64;
            let waits: u64 = [4800, 4800, 2400, 1200, 600, 600][..=steps as usize].iter().sum();
            phone.run(&mut controller, waits + 100, |_| 0.0);
            assert_eq!(controller.factor(), 1.0, "{full_ms} ms, then 9");
        }
    }

    /// A step up tried from the floor that doesn't stand is no load for the ladder.
    #[test]
    fn a_phones_failed_step_up_presses_nothing() {
        let mut controller = on(Phone::BUDGET);
        let mut phone = Phone::new(28.0);
        phone.run(&mut controller, 600, |_| 0.0);
        let (mut tried, mut last) = (0, 0.75);
        for _ in 0..36_000 {
            let (factors, _) = phone.run(&mut controller, 1, |_| 0.0);
            tried += usize::from(factors[0] == 0.75 && last > 0.75);
            last = factors[0];
            assert_eq!(controller.pressure(), Pressure::Paced);
        }
        assert!(tried >= 7, "{tried}");
    }

    /// Frames late for something other than the GPU, which is done at four fifths of the pace: every tenth, so
    /// they never come at their pace, with a long one of the GPU's own among them now and then. No scale helps them,
    /// and one lowered before comes back.
    #[test]
    fn a_phones_late_frames_are_not_always_its_gpus() {
        let mut controller = on(Phone::BUDGET);
        let mut phone = Phone::new(11.0);
        phone.fill = 0.8;
        let late = |frame: u64| if frame.is_multiple_of(10) { 34.0 } else { 0.0 };
        let mut missed = 0;
        for frame in 1..=3600 {
            phone.full_ms = if frame % 60 == 0 { 30.0 } else { 11.0 };
            let (factors, late) = phone.run(&mut controller, 1, late);
            missed += late;
            assert_eq!(factors, [1.0], "{frame}");
        }
        assert!(missed >= 300, "{missed}");
        assert_eq!(controller.pressure(), Pressure::Paced);
        phone.full_ms = 24.0;
        phone.run(&mut controller, 60, late);
        assert!(controller.factor() < 1.0);
        phone.full_ms = 11.0;
        phone.run(&mut controller, 3600, late);
        assert_eq!(controller.factor(), 1.0);
    }

    /// A scale the ladder's ceiling lowered is back with the ceiling, and a new pace is given its time before the
    /// next step up.
    #[test]
    fn a_phones_scale_follows_its_ceiling_and_its_pace() {
        let mut controller = on(Phone::BUDGET);
        let mut phone = Phone::new(14.0);
        phone.run(&mut controller, 60, |_| 0.0);
        controller.set_ceiling(0.75);
        phone.run(&mut controller, 60, |_| 0.0);
        assert_eq!(controller.factor(), 0.75);
        controller.set_ceiling(1.0);
        assert_eq!(controller.factor(), 1.0);

        phone.full_ms = 20.0;
        phone.run(&mut controller, 7200, |_| 0.0);
        assert_eq!(controller.factor(), 0.9);
        controller.set_budget(ResolutionBudget { gpu_frame: Duration::from_millis(12), ..Phone::BUDGET });
        controller.set_budget(ResolutionBudget { frame: Duration::from_millis(17), ..Phone::BUDGET });
        let (factors, _) = phone.run(&mut controller, 600, |_| 0.0);
        assert_eq!(changes(&factors), 0);
    }

    /// One frame of ten seconds, on a GPU that fills its pace, is one late frame.
    #[test]
    fn a_phones_longest_frame_is_one_late_frame() {
        let mut controller = on(Phone::BUDGET);
        let mut phone = Phone::new(15.5);
        let (factors, missed) =
            phone.run(&mut controller, 600, |frame| if frame == 300 { 10_000.0 } else { 0.0 });
        assert_eq!((changes(&factors), missed), (0, 1));
    }

    /// A pause's frames don't bring the next step up nearer, and a pace that changes in one starts from its end.
    #[test]
    fn a_phones_pause_counts_for_no_step_up() {
        for changes_pace in [false, true] {
            let mut controller = on(Phone::BUDGET);
            let mut phone = Phone::new(24.0);
            phone.run(&mut controller, 60, |_| 0.0);
            let settled = controller.factor();
            assert!(settled < 1.0);
            phone.full_ms = 14.0;
            for _ in 0..5000 {
                controller.hold(&FrameTiming { frame: phone.frame, ..FrameTiming::default() });
                phone.frame += 1;
            }
            if changes_pace {
                controller.set_budget(ResolutionBudget { frame: Duration::from_millis(17), ..Phone::BUDGET });
            }
            let (factors, _) = phone.run(&mut controller, 500, |_| 0.0);
            assert_eq!(factors.last(), Some(&settled), "{changes_pace}");
            phone.run(&mut controller, 200, |_| 0.0);
            assert!(controller.factor() > settled, "{changes_pace}");
        }
    }

    /// A lost device's executor counts frames from the start again, and a load after it is seen as soon as ever.
    #[test]
    fn a_phones_new_executor_is_judged_afresh() {
        let mut controller = on(Phone::BUDGET);
        Phone::new(14.0).run(&mut controller, 5000, |_| 0.0);
        [0.9, 1.0].into_iter().for_each(|ceiling| controller.set_ceiling(ceiling));
        assert_eq!(controller.factor(), 1.0);
        Phone::new(28.0).run(&mut controller, 120, |_| 0.0);
        assert_eq!(controller.factor(), 0.75);
    }

    /// Waits that grew start over with the pace and with the controller, not with the budget alone, and a step under
    /// trial is forgotten with the scale it was tried from.
    #[test]
    fn a_phones_tries_start_over_with_the_pace() {
        let tried = |restart: fn(&mut DynamicResolution)| {
            let mut controller = on(Phone::BUDGET);
            let mut phone = Phone::new(20.0);
            phone.run(&mut controller, 20_000, |_| 0.0);
            assert_eq!(controller.try_after, LAST_TRY);
            restart(&mut controller);
            controller.try_after
        };
        assert_eq!(
            tried(|c| c.set_budget(ResolutionBudget { frame: Duration::from_millis(33), ..Phone::BUDGET })),
            600
        );
        assert_eq!(
            tried(
                |c| c.set_budget(ResolutionBudget { gpu_frame: Duration::from_millis(12), ..Phone::BUDGET })
            ),
            4800
        );
        assert_eq!(tried(|c| [false, true].into_iter().for_each(|on| c.set_enabled(on))), 600);

        let mut controller = on(Phone::BUDGET);
        let mut phone = Phone::new(20.0);
        for _ in 0..LAST_TRY {
            if controller.tried_from.is_none() {
                phone.run(&mut controller, 1, |_| 0.0);
            }
        }
        assert!(controller.tried_from.is_some());
        let wait = controller.try_after;
        controller.set_ceiling(0.75);
        phone.full_ms = 40.0;
        phone.run(&mut controller, 120, |_| 0.0);
        assert_eq!((controller.pressure(), controller.try_after), (Pressure::Over(0.75), wait));
    }

    /// The scale a rung lowers starts the frames' length again: those late before say nothing of it, nor do the
    /// first after dynamic resolution goes on.
    #[test]
    fn a_phones_late_frames_go_with_their_scale() {
        let mut controller = on(ResolutionBudget { floor: 0.85, ..Phone::BUDGET });
        let mut phone = Phone::new(26.0);
        phone.run(&mut controller, 120, |_| 0.0);
        assert_eq!(controller.pressure(), Pressure::Over(0.85));
        controller.set_ceiling(0.75);
        for _ in 0..120 {
            phone.run(&mut controller, 1, |_| 0.0);
            assert!(!matches!(controller.pressure(), Pressure::Over(_)), "{:?}", controller.pressure());
        }

        let mut controller = on(ResolutionBudget { floor: 0.85, ..Phone::BUDGET });
        let mut phone = Phone::new(26.0);
        phone.run(&mut controller, 120, |_| 0.0);
        phone.full_ms = 15.5;
        [false, true].into_iter().for_each(|on| controller.set_enabled(on));
        let start = phone.frame;
        let (factors, _) =
            phone.run(&mut controller, 300, |frame| if frame < start + 6 { 100.0 } else { 0.0 });
        assert!(factors.iter().all(|&factor| factor == 1.0), "{factors:?}");
    }

    /// A step up is on trial as long as the wait before it: if the load comes back within that, the scale goes back
    /// where it was, not three steps down, and the wait stays long.
    #[test]
    fn a_phones_step_up_is_on_trial_as_long_as_its_wait() {
        let mut controller = on(Phone::BUDGET);
        let mut phone = Phone::new(20.0);
        phone.run(&mut controller, 20_000, |_| 0.0);
        let settled = controller.factor();
        phone.full_ms = 15.0;
        for _ in 0..LAST_TRY {
            if controller.factor() <= settled {
                phone.run(&mut controller, 1, |_| 0.0);
            }
        }
        assert!(controller.factor() > settled);
        phone.run(&mut controller, 1000, |_| 0.0);
        phone.full_ms = 20.0;
        let (factors, _) = phone.run(&mut controller, 300, |_| 0.0);
        assert_eq!((factors[299], changes(&factors), controller.try_after), (settled, 1, LAST_TRY));
    }

    /// A load's long frames, before the GPU's first times come back, count for nothing.
    #[test]
    fn a_phones_first_frames_are_a_loads() {
        let mut controller = on(Phone::BUDGET);
        for frame in 1..200 {
            let gpu = (frame > 5).then(|| (frame - 2, Duration::from_millis(15)));
            let length = if frame < 8 { Duration::from_millis(300) } else { Phone::BUDGET.frame };
            controller.update(&FrameTiming { frame, gpu, frame_time: length }, BASE_PIXELS);
        }
        assert_eq!((controller.factor(), controller.stats().changes), (1.0, 0));

        // A tier's own controller starts in the middle of a run.
        let mut controller = on(Phone::BUDGET);
        let mut phone = Phone { frame: 50_000, ..Phone::new(15.5) };
        let (factors, _) = phone.run(&mut controller, 300, |frame| if frame < 50_008 { 100.0 } else { 0.0 });
        assert_eq!(changes(&factors), 0);
    }

    /// Once the GPU's times raise the scale, a step tried before that is done with: a new load drops the scale from
    /// where it is, not to where that step came from.
    #[test]
    fn a_phones_step_up_is_forgotten_when_there_is_room() {
        let mut controller = on(Phone::BUDGET);
        let mut phone = Phone::new(26.0);
        phone.run(&mut controller, 1200, |_| 0.0);
        phone.full_ms = 16.0;
        for _ in 0..LAST_TRY {
            if controller.tried_from.is_none() {
                phone.run(&mut controller, 1, |_| 0.0);
            }
        }
        let tried_from = controller.tried_from.map(|level| controller.factor_at(level));
        assert!(tried_from.is_some_and(|factor| factor <= 0.8), "{tried_from:?}");
        phone.full_ms = 4.0;
        phone.run(&mut controller, 300, |_| 0.0);
        assert_eq!(controller.factor(), 1.0);
        phone.full_ms = 18.0;
        phone.run(&mut controller, 120, |_| 0.0);
        assert_eq!(controller.factor(), 0.85);
    }

    /// Past its floor it presses the ladder for as long as the frames are late, and no longer than a second more.
    #[test]
    fn a_phone_past_its_floor_presses_while_its_frames_are_late() {
        let mut controller = on(Phone::BUDGET);
        let mut phone = Phone::new(40.0);
        phone.run(&mut controller, 600, |_| 0.0);
        for _ in 0..600 {
            phone.run(&mut controller, 1, |_| 0.0);
            assert_eq!(controller.pressure(), Pressure::Over(0.75));
        }
        phone.full_ms = 12.0;
        phone.run(&mut controller, 60, |_| 0.0);
        assert_eq!(controller.pressure(), Pressure::Paced);
    }

    /// Two late frames together now and then, such as a load's, are no reason to lower a scale the GPU holds. More
    /// are taken for a load, and the scale is back within a minute.
    #[test]
    fn a_phones_stutters_cost_its_scale_little() {
        let mut controller = on(Phone::BUDGET);
        let mut phone = Phone::new(11.0);
        // The frame waiting ahead of the display hides the first of them.
        let late = |frames: u64| move |frame: u64| if frame % 300 <= frames { 17.0 } else { 0.0 };
        let (factors, missed) = phone.run(&mut controller, 36_000, late(2));
        assert_eq!((missed, changes(&factors)), (240, 0));
        let (factors, _) = phone.run(&mut controller, 300, late(12));
        assert!(factors[299] < 1.0);
        let (factors, _) = phone.run(&mut controller, 3600, |_| 0.0);
        assert_eq!(factors[3599], 1.0);
    }

    /// Without its frames' lengths a phone's GPU time alone decides, as on any device.
    #[test]
    fn a_phone_without_frame_lengths_follows_its_gpus_time() {
        let mut controller = on(Phone::BUDGET);
        let time = Duration::from_millis(15);
        for frame in 2..200 {
            let timing = FrameTiming { frame, gpu: Some((frame - 1, time)), frame_time: Duration::ZERO };
            controller.update(&timing, BASE_PIXELS);
        }
        assert_eq!(controller.pressure(), Pressure::Over(0.75));
    }

    #[test]
    fn stale_and_unknown_frames_are_ignored() {
        let mut controller = DynamicResolution::new(BUDGET, true);
        controller.set_enabled(true);
        let slow = Duration::from_millis(40);
        // A timing of a frame from before the controller's history says nothing.
        let early = FrameTiming { frame: 50, gpu: Some((3, slow)), ..FrameTiming::default() };
        assert_eq!(controller.update(&early, BASE_PIXELS), 1.0);
        assert_eq!(controller.stats().signal, None);
        // A frame with no newer timing back gives nothing to go on.
        controller.update(&FrameTiming { frame: 51, ..FrameTiming::default() }, BASE_PIXELS);
        assert_eq!(controller.stats().signal, None);

        let timing = FrameTiming { frame: 52, gpu: Some((51, slow)), ..FrameTiming::default() };
        assert!(controller.update(&timing, BASE_PIXELS) < 1.0, "40 ms is far over the budget");
        let after_one = controller.stats();
        assert_eq!((after_one.signal, after_one.changes), (Some(ResolutionSignal::GpuTime), 1));
        // The same timing again, as when no newer frame has come back, counts once.
        controller.update(&FrameTiming { frame: 53, ..timing }, BASE_PIXELS);
        assert_eq!(controller.stats(), after_one);
    }

    #[test]
    fn frame_times_count_for_nothing_while_gpu_timings_are_on_their_way() {
        let mut controller = DynamicResolution::new(BUDGET, true);
        controller.set_enabled(true);
        // The first frames of an executor take loading time, but GPU timings will come.
        for frame in 1..4 {
            let timing = FrameTiming { frame, gpu: None, frame_time: Duration::from_millis(400) };
            assert_eq!(controller.update(&timing, BASE_PIXELS), 1.0);
        }
        assert_eq!(controller.stats().signal, None);
        // Without timestamp queries the same frames do count, though a frame the app had no
        // steady length for (zero) doesn't.
        let mut untimed = DynamicResolution::new(BUDGET, false);
        untimed.set_enabled(true);
        untimed.update(&FrameTiming { frame: 1, ..FrameTiming::default() }, BASE_PIXELS);
        untimed.update(&FrameTiming { frame: 2, ..FrameTiming::default() }, BASE_PIXELS);
        assert_eq!(untimed.stats().signal, None);
        for frame in 3..6 {
            untimed.update(
                &FrameTiming { frame, gpu: None, frame_time: Duration::from_millis(400) },
                BASE_PIXELS,
            );
        }
        assert!(untimed.factor() < 1.0);
    }

    /// Feeds a frame time for `frame` with no GPU timings.
    fn frame_time(controller: &mut DynamicResolution, frame: u64, time: Duration) -> f32 {
        controller.update(&FrameTiming { frame, gpu: None, frame_time: time }, BASE_PIXELS)
    }

    #[test]
    fn frame_time_counts_only_missed_vsyncs_as_over() {
        // A device without timestamp queries.
        let mut controller = DynamicResolution::new(BUDGET, false);
        controller.set_enabled(true);
        // Paced at exactly the frame: hold.
        for frame in 1..200 {
            assert_eq!(frame_time(&mut controller, frame, BUDGET.frame), 1.0);
        }
        // Every frame misses a vsync: drop.
        let mut last = 1.0;
        for frame in 200..260 {
            last = frame_time(&mut controller, frame, BUDGET.frame * 2);
        }
        assert!(last < 1.0);
        assert_eq!(controller.stats().signal, Some(ResolutionSignal::FrameTime));
        // Back to paced frames: a lowered scale holds, since a paced frame shows no headroom.
        let mut held = 0.0;
        for frame in 260..600 {
            held = frame_time(&mut controller, frame, BUDGET.frame);
        }
        assert_eq!(held, last);
        // Frames well under budget (no vsync) let it rise again.
        for frame in 600..1200 {
            held = frame_time(&mut controller, frame, BUDGET.frame / 4);
        }
        assert_eq!(held, 1.0);
    }

    /// Settled under its base, then a pause of 300 held frames of 0.2 ms each: the scale and the pressure the
    /// ladder reads stand where they were, through it and through the pause's timings that come back after it, and
    /// the world draws on at the scale it can hold.
    #[test]
    fn held_frames_are_never_measured() {
        let mut controller = DynamicResolution::new(BUDGET, true);
        controller.set_enabled(true);
        let mut gpu = Gpu::new(1.0, 18.0, 2);
        let mut timing = FrameTiming { frame: 1, ..FrameTiming::default() };
        drive(&mut controller, &mut gpu, 1..200, |_| 1.0, &mut timing);
        let settled = controller.stats();
        assert!(settled.factor < 1.0 && matches!(settled.pressure, Pressure::Within(_)), "{settled:?}");

        for frame in 200..500 {
            controller.hold(&timing);
            assert_eq!(controller.stats(), settled, "frame {frame}");
            timing = gpu.run(frame, 0.0);
            // A held frame's passes: the interface's, whatever the scene would cost.
            *gpu.times.last_mut().expect("ran") = Duration::from_micros(200);
        }
        let factors = drive(&mut controller, &mut gpu, 500..700, |_| 1.0, &mut timing);
        assert!(factors.iter().all(|&factor| factor == settled.factor), "it draws on where it was");
        assert_eq!(controller.stats().changes, settled.changes);
    }

    #[test]
    fn a_new_executor_starts_the_frame_count_again() {
        let mut controller = DynamicResolution::new(BUDGET, true);
        controller.set_enabled(true);
        let mut gpu = Gpu::new(2.0, 60.0, 1);
        let mut timing = FrameTiming { frame: 1, ..FrameTiming::default() };
        // Long enough for the first drop (frame 3), not the second.
        drive(&mut controller, &mut gpu, 1..5, |_| 1.0, &mut timing);
        let before = controller.stats();
        assert!(before.factor < 1.0 && before.factor > BUDGET.floor, "{}", before.factor);
        // After device loss the frames count from 1 again; their timings still count.
        let mut gpu = Gpu::new(2.0, 60.0, 1);
        let mut timing = FrameTiming { frame: 1, ..FrameTiming::default() };
        let factors = drive(&mut controller, &mut gpu, 1..60, |_| 1.0, &mut timing);
        assert_eq!(factors[0], before.factor, "the scale carries over");
        assert_eq!(*factors.last().unwrap(), BUDGET.floor, "and keeps following the timings");
        assert!(controller.stats().changes > before.changes);
    }

    #[test]
    fn turning_it_off_restores_the_base_scale() {
        let mut controller = DynamicResolution::new(BUDGET, true);
        controller.set_enabled(true);
        let mut gpu = Gpu::new(2.0, 60.0, 1);
        let mut timing = FrameTiming { frame: 1, ..FrameTiming::default() };
        drive(&mut controller, &mut gpu, 1..60, |_| 1.0, &mut timing);
        assert!(controller.factor() < 1.0);
        controller.set_enabled(false);
        assert_eq!(controller.update(&timing, BASE_PIXELS), 1.0);
        assert_eq!(controller.stats().estimate, None);
    }

    #[test]
    fn the_ladders_ceiling_caps_it_on_or_off_and_lowers_the_floor_with_it() {
        let mut controller = DynamicResolution::new(BUDGET, true);
        controller.set_ceiling(0.85);
        assert_eq!(controller.factor(), 0.85, "off, it draws at the ceiling");
        controller.set_enabled(true);
        let mut gpu = Gpu::new(1.0, 9.0, 2);
        let mut timing = FrameTiming { frame: 1, ..FrameTiming::default() };
        let factors = drive(&mut controller, &mut gpu, 1..200, |_| 1.0, &mut timing);
        assert!(factors.iter().all(|&factor| factor == 0.85), "under budget, it stays at the ceiling");
        // A ceiling under the budget's floor takes the floor down with it.
        controller.set_ceiling(0.6);
        assert_eq!((controller.factor(), controller.stats().floor), (0.6, 0.6));
        // The renderer's limit wins over both.
        controller.limit_floor(0.7);
        assert_eq!(controller.factor(), 0.7);
        controller.limit_floor(f32::EPSILON);
        controller.set_ceiling(1.0);
        assert_eq!(controller.stats().floor, BUDGET.floor);
    }

    #[test]
    fn pressure_is_over_only_at_the_floor_and_still_over_budget() {
        let mut controller = DynamicResolution::new(BUDGET, true);
        assert_eq!(controller.pressure(), Pressure::Unknown, "off");
        controller.set_enabled(true);
        let mut gpu = Gpu::new(2.0, 60.0, 1);
        let mut timing = FrameTiming { frame: 1, ..FrameTiming::default() };
        drive(&mut controller, &mut gpu, 1..120, |_| 1.0, &mut timing);
        assert_eq!(controller.pressure(), Pressure::Over(BUDGET.floor));
        // A light load: within, as a share of the band's low water.
        let mut controller = DynamicResolution::new(BUDGET, true);
        controller.set_enabled(true);
        let mut gpu = Gpu::new(1.0, 6.0, 1);
        let mut timing = FrameTiming { frame: 1, ..FrameTiming::default() };
        drive(&mut controller, &mut gpu, 1..120, |_| 1.0, &mut timing);
        let Pressure::Within(share) = controller.pressure() else { panic!("{:?}", controller.pressure()) };
        assert!((0.4..0.6).contains(&share), "6 ms of 12 at 85% low water: {share}");
    }

    #[test]
    fn a_new_budget_keeps_what_it_learned() {
        let mut controller = DynamicResolution::new(BUDGET, true);
        controller.set_enabled(true);
        let mut gpu = Gpu::new(1.0, 16.0, 1);
        let mut timing = FrameTiming { frame: 1, ..FrameTiming::default() };
        drive(&mut controller, &mut gpu, 1..60, |_| 1.0, &mut timing);
        let estimate = controller.stats().estimate;
        assert!(estimate.is_some() && controller.factor() < 1.0);
        // Twice the frame (a 30 fps cap): the same load is now well within it.
        let doubled = ResolutionBudget { frame: BUDGET.frame * 2, gpu_frame: BUDGET.gpu_frame * 2, ..BUDGET };
        controller.set_budget(doubled);
        assert_eq!(controller.stats().estimate, estimate);
        drive(&mut controller, &mut gpu, 60..400, |_| 1.0, &mut timing);
        assert_eq!(controller.factor(), 1.0);
    }
}
