//! Photo mode (M6 W18): the paused fight held still for a picture. Its screen is documents
//! (`content/ui/photo.ui.ron`, opened from the pause and shown alone, so the pause and the HUD under it don't
//! draw); this is what its rows do on the stage, and the picture.
//!
//! - **Still:** it stands over the paused fight, whose steps stop, so every clock a frame reads interpolates
//!   at the same alpha frame after frame (stage.md's "clocks"): time of day, the weather, wind, water and the
//!   fighters stand still. Unlike the pause it doesn't hold the drawn frame (M6 F7's hold): the camera, the
//!   look and the light move. So each frame settles eye adaptation (M6 V4) and the lens flares' eased visibility
//!   (M6 V10b) at once on what it draws (`Renderer::settle_eye`, a still preview's), since the clock they step
//!   by stands with the fight's.
//! - **The camera:** a rig round the player's head within [`MIN_DISTANCE`] and [`MAX_DISTANCE`], meeting
//!   nothing (it's presentation), turned by its row an eighth of a turn at a time and by the right stick or a
//!   wheel ([`GameMenus::turned`](game_ui::menus::GameMenus::turned)); its distance steps through three.
//! - **Choices:** focus through depth of field (M5 L8), a look laid over the world's grade, the hour, one of
//!   the weather's states (M6 W8a), shown at once through the weather's tool, and an expression held on the
//!   player's face (M6 A21's binds included). Each previews at once, and leaving puts the hour and the weather
//!   back as they were found, byte for byte, and lets the look, the focus and the face go.
//! - **The picture** ([`take_picture`]): the frame drawn again, with no interface, into a target of its own
//!   at [`picture_scale`] times the window's size, read back and encoded as PNG off the frame, then written
//!   through `sapphire_platform::save_picture`. On desktop it's twice the window's width and height, so it
//!   supersamples what the window shows: a line's width is a share of the target's height (`outline.wgsl`'s
//!   reference height), and so is depth of field's blur, so they read the same at twice the size. A phone's is
//!   the window's size.
//!
//! Nothing here reaches the simulation, so no replay moves, and nothing is kept: a picture's choices aren't
//! saved. What it draws through is declared with the game's screens
//! ([`GameShow::declare_pipelines`](sapphire_stage::SceneShow::declare_pipelines)), so opening it and every
//! choice build nothing.

use std::f32::consts::{FRAC_PI_4, TAU};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, mpsc};

use game_ui::photo::{PhotoAsk, PhotoModel};
use sapphire_core::Name;
use sapphire_look::{ColorGrade, Focus, PostParams};
use sapphire_math::{Vec2, Vec3};
use sapphire_platform::{AppInitError, Os};
use sapphire_rhi::wgpu;
use sapphire_stage::scene::Scene;
use sapphire_stage::{FrameHooks, Readback, Stage};
use sapphire_tod::weather::WeatherBlend;
use sapphire_world::tod::TodClock;
use sapphire_world::weather::WeatherHold;

use crate::LOG_TARGET;
use crate::show::GameShow;

/// The camera's distances from the player's head, by name, in metres.
pub const DISTANCES: [(&str, f32); 3] = [("close", 1.4), ("middle", 2.6), ("far", 4.4)];
/// The nearest and farthest the camera stands from the player's head.
pub const MIN_DISTANCE: f32 = 1.0;
pub const MAX_DISTANCE: f32 = 6.0;
/// The camera's pitch above the head, radians: from a little below to well above.
const PITCH: (f32, f32) = (-0.35, 1.2);
/// Radians the camera turns for a point of scroll: a wheel's notch (48 points) turns it about a tenth of a
/// radian, a stick at full tilt (900 points a second) two a second.
const TURN_PER_POINT: f32 = 1.0 / 450.0;
/// What the camera aims at, below the eyes: the chest, so a whole figure frames.
const AIM_BELOW_EYES: f32 = 0.35;

/// Where the picture is sharp, by name.
pub const FOCUSES: [&str; 3] = ["off", "character", "background"];
/// The looks over the world's grade, by name.
pub const LOOKS: [&str; 5] = ["world", "warm", "cool", "faded", "vivid"];
/// The hours, by name: `now` is the world's.
pub const HOURS: [(&str, Option<f32>); 5] =
    [("now", None), ("dawn", Some(6.5)), ("noon", Some(12.0)), ("dusk", Some(18.25)), ("night", Some(22.5))];
/// The weathers, by name and the state of the weather's document each shows: `now` is the world's. A state
/// the document hasn't is passed over ([`PhotoChoices::step`]) and not counted ([`PhotoChoices::count`]).
pub const WEATHERS: [(&str, Option<&str>); 6] = [
    ("now", None),
    ("clear", Some("clear")),
    ("overcast", Some("overcast")),
    ("rain", Some("rain")),
    ("snow", Some("snow")),
    ("mist", Some("mist")),
];
/// The expressions, by name and the VRM expression each holds: `own` is the face the fight gives.
pub const EXPRESSIONS: [(&str, Option<&str>); 6] = [
    ("own", None),
    ("happy", Some("happy")),
    ("relaxed", Some("relaxed")),
    ("surprised", Some("surprised")),
    ("star", Some("starEyes")),
    ("blush", Some("blush")),
];

/// How many frames a picture draws at its size before the one read back: what temporal AA's history and the
/// renderer's other frame-to-frame state need to settle on a still frame at a new size.
pub const PICTURE_FRAMES: u32 = 8;

/// How many times the window's width and height a picture is on `os`: twice on desktop, the window's on
/// phones, whose memory and heat a picture four times the screen's would cost.
#[must_use]
pub const fn picture_scale(os: Os) -> u32 {
    match os {
        Os::Ios | Os::Android => 1,
        Os::MacOs | Os::Windows | Os::Linux => 2,
    }
}

/// The most pixels a picture draws inside on desktop: 3840 × 2160, past which it's drawn smaller and upscaled.
pub const DESKTOP_PICTURE_PIXELS: u64 = 3840 * 2160;

/// The most pixels a picture draws inside on `os`: [`DESKTOP_PICTURE_PIXELS`] on desktop, and on phones twice what
/// the window's own frame draws inside, `window_internal` (the tier's height cap stands for their memory and heat).
#[must_use]
pub const fn picture_budget(os: Os, window_internal: u64) -> u64 {
    match os {
        Os::Ios | Os::Android => window_internal.saturating_mul(2),
        Os::MacOs | Os::Windows | Os::Linux => DESKTOP_PICTURE_PIXELS,
    }
}

/// The most pixels a picture is, out: four times [`DESKTOP_PICTURE_PIXELS`], 7680 × 4320. Twice a window bigger
/// than 4K would be past it, and is taken at the window's size, so for any window up to 7680 × 4320 what's drawn
/// inside is never under half the picture's side and its targets, readback and encoding stay within a 4K-twice
/// picture's memory (a window past that, across several monitors, is taken at once and drawn under half).
pub const MOST_PICTURE_PIXELS: u64 = 4 * DESKTOP_PICTURE_PIXELS;

/// How many times `window` a picture is: `scale`, else the largest under it whose picture fits both `most`, the
/// device's largest texture side, and [`MOST_PICTURE_PIXELS`]; 1 where none does.
#[must_use]
pub fn picture_times(window: (u32, u32), scale: u32, most: u32) -> u32 {
    let (width, height) = (window.0.max(1), window.1.max(1));
    let side_limit = most / width.max(height);
    let area = u64::from(width) * u64::from(height);
    let pixel_limit = (MOST_PICTURE_PIXELS / area).isqrt() as u32;
    scale.min(side_limit).min(pixel_limit).max(1)
}

/// The render scale a picture `size` pixels big draws at: 1, every pixel drawn, within `budget`; past it, the
/// scale that draws `budget` pixels, and temporal AA upscales the rest. Held over the tier's height cap and
/// dynamic resolution ([`sapphire_render::quality::Quality::pin_render_scale`]), which would otherwise draw a
/// picture twice the window's size from no more than the window's own pixels.
#[must_use]
pub fn picture_render_scale(size: (u32, u32), budget: u64) -> f32 {
    let pixels = f64::from(size.0) * f64::from(size.1);
    if pixels <= budget as f64 { 1.0 } else { (budget as f64 / pixels).sqrt() as f32 }
}

/// What photo mode has chosen, each a place in its list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhotoChoices {
    pub distance: usize,
    pub focus: usize,
    /// Whether the renderer currently supports focus in the main view.
    pub focus_available: bool,
    pub look: usize,
    pub hour: usize,
    pub weather: usize,
    pub expression: usize,
}

impl Default for PhotoChoices {
    /// Everything as the world has it, the camera at its middle distance.
    fn default() -> Self {
        Self { distance: 1, focus: 0, focus_available: true, look: 0, hour: 0, weather: 0, expression: 0 }
    }
}

impl PhotoChoices {
    fn follow_renderer(&mut self, settings: &sapphire_render::RenderSettings) {
        self.focus_available = settings.depth_of_field.with_temporal(settings.temporal).view;
    }

    fn focus_name(self) -> &'static str {
        if self.focus_available { FOCUSES[self.focus] } else { "unavailable" }
    }

    /// Active choices at the current tier. Keep a disabled focus row in the controller's
    /// order so its localized explanation can still be read.
    #[must_use]
    pub fn active_count(self, ask: PhotoAsk, has: impl Fn(&str) -> bool) -> usize {
        if ask == PhotoAsk::Focus && !self.focus_available { 0 } else { Self::count(ask, has) }
    }

    /// Steps the choice `ask` names on, round to its first, past any weather whose state the document hasn't
    /// (`has` says whether it has a state, by name). Nothing for a turn or a picture.
    pub fn step(&mut self, ask: PhotoAsk, has: impl Fn(&str) -> bool) {
        let count = Self::listed(ask);
        if count == 0 || (ask == PhotoAsk::Focus && !self.focus_available) {
            return;
        }
        if ask == PhotoAsk::Weather {
            // `now` is always there, so this ends.
            self.weather = (self.weather + 1) % count;
            while !shows(WEATHERS[self.weather].1, &has) {
                self.weather = (self.weather + 1) % count;
            }
            return;
        }
        let place = match ask {
            PhotoAsk::Distance => &mut self.distance,
            PhotoAsk::Focus => &mut self.focus,
            PhotoAsk::Look => &mut self.look,
            PhotoAsk::Hour => &mut self.hour,
            PhotoAsk::Weather => &mut self.weather,
            PhotoAsk::Expression => &mut self.expression,
            PhotoAsk::Turn | PhotoAsk::Capture => return,
        };
        *place = (*place + 1) % count;
    }

    /// Choice count with focus available. A weather row counts only states the document has
    /// (`has`, as for [`Self::step`]): none for a turn or a picture.
    #[must_use]
    pub fn count(ask: PhotoAsk, has: impl Fn(&str) -> bool) -> usize {
        match ask {
            PhotoAsk::Weather => WEATHERS.iter().filter(|(_, state)| shows(*state, &has)).count(),
            ask => Self::listed(ask),
        }
    }

    /// How many choices the row asking `ask` lists.
    const fn listed(ask: PhotoAsk) -> usize {
        match ask {
            PhotoAsk::Distance => DISTANCES.len(),
            PhotoAsk::Focus => FOCUSES.len(),
            PhotoAsk::Look => LOOKS.len(),
            PhotoAsk::Hour => HOURS.len(),
            PhotoAsk::Weather => WEATHERS.len(),
            PhotoAsk::Expression => EXPRESSIONS.len(),
            PhotoAsk::Turn | PhotoAsk::Capture => 0,
        }
    }

    /// Shows each choice by name in `model`, allocating nothing once the model has held a longer name.
    pub fn show(&self, model: &mut PhotoModel) {
        PhotoModel::show(&mut model.distance, "distance", DISTANCES[self.distance].0);
        PhotoModel::show(&mut model.focus, "focus", self.focus_name());
        PhotoModel::show(&mut model.look, "look", LOOKS[self.look]);
        PhotoModel::show(&mut model.hour, "hour", HOURS[self.hour].0);
        PhotoModel::show(&mut model.weather, "weather", WEATHERS[self.weather].0);
        PhotoModel::show(&mut model.expression, "expression", EXPRESSIONS[self.expression].0);
    }
}

/// Whether a weather of `state` is one to show: the world's own (`None`), or a state the document has.
fn shows(state: Option<&str>, has: impl Fn(&str) -> bool) -> bool {
    state.is_none_or(has)
}

/// What the stage had when photo mode opened, put back as it leaves.
#[derive(Clone, Debug)]
struct Found {
    clock: TodClock,
    /// The world's weather (M6 Z3): a change in flight and the surfaces' shares, which a preview of another hour
    /// would otherwise end and re-warm, each step of the hour being a jump of time of day; and the weather's tool,
    /// by its states' names, so a trip's new document finds it again or drops it.
    weather: WeatherHold,
}

/// What came of the last picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Saved {
    #[default]
    None,
    /// Drawn, and being written: another isn't taken until it's done.
    Saving,
    Done,
    /// The file is safe in the app, but gallery publication failed or was declined.
    Private,
    Failed,
}

impl Saved {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Saving => "saving",
            Self::Done => "done",
            Self::Private => "private",
            Self::Failed => "failed",
        }
    }
}

/// Completion can arrive after a lost device has replaced the show.
pub(crate) type Publication = Arc<OnceLock<Saved>>;

/// The show owns the write across visits to photo mode. A replacement show inherits its result.
#[derive(Debug, Default)]
pub(crate) struct Pictures {
    pub(crate) saved: Saved,
    writing: Option<mpsc::Receiver<Result<Publication, String>>>,
    pub(crate) publishing: Option<Publication>,
}

impl Pictures {
    /// Called every frame, waiting only when the game may stop running.
    pub(crate) fn poll(&mut self, wait: bool) {
        if let Some(job) = &self.writing {
            let result = if wait {
                job.recv().ok()
            } else {
                match job.try_recv() {
                    Ok(result) => Some(result),
                    Err(mpsc::TryRecvError::Empty) => return,
                    Err(mpsc::TryRecvError::Disconnected) => None,
                }
            };
            self.writing = None;
            match result.unwrap_or_else(|| Err("the picture job ended".to_owned())) {
                Ok(publication) => self.publishing = Some(publication),
                Err(error) => {
                    tracing::warn!(target: LOG_TARGET, %error, "a picture isn't saved");
                    self.saved = Saved::Failed;
                }
            }
        }
        // Never block on the OS asking permission. The private file is already complete.
        if let Some(&saved) = self.publishing.as_ref().and_then(|pending| pending.get()) {
            self.saved = saved;
            self.publishing = None;
        }
    }
}

/// Photo mode while its screen is up: see the [module docs](self).
#[derive(Debug)]
pub struct PhotoMode {
    choices: PhotoChoices,
    /// Round the head, from +Z toward +X, radians.
    yaw: f32,
    /// Above the head, radians.
    pitch: f32,
    found: Found,
    saved: Saved,
    /// How far the camera stood from what it aims at, last frame: where focus on the character falls.
    subject: f32,
}

impl PhotoMode {
    /// Photo mode over `scene` as it stands, the camera starting where the frame's camera looks from.
    fn open(scene: &Scene, head: Option<Vec3>) -> Self {
        let found =
            Found { clock: scene.time_of_day().clock().clone(), weather: scene.weather_system().hold() };
        let (mut yaw, mut pitch) = (0.0, 0.25);
        if let Some(aim) = head.map(aim_at) {
            let from = scene.camera().eye() - aim;
            if from.length_squared() > 1e-6 {
                let from = from.normalize();
                yaw = from.x.atan2(from.z);
                pitch = from.y.asin();
            }
        }
        Self {
            choices: PhotoChoices::default(),
            yaw,
            pitch: pitch.clamp(PITCH.0, PITCH.1),
            found,
            saved: Saved::None,
            subject: DISTANCES[PhotoChoices::default().distance].1,
        }
    }

    /// What it has chosen.
    #[must_use]
    pub const fn choices(&self) -> PhotoChoices {
        self.choices
    }

    /// What came of the last picture.
    #[must_use]
    pub const fn saved(&self) -> Saved {
        self.saved
    }

    /// The camera's eye and what it looks at, round `head`, kept [`GROUND_CLEARANCE`] over `feet`.
    #[must_use]
    pub fn view(&self, head: Vec3, feet: Vec3) -> (Vec3, Vec3) {
        let aim = aim_at(head);
        let distance = DISTANCES[self.choices.distance].1.clamp(MIN_DISTANCE, MAX_DISTANCE);
        let (yaw, pitch) = (self.yaw, self.pitch);
        let from = Vec3::new(yaw.sin() * pitch.cos(), pitch.sin(), yaw.cos() * pitch.cos());
        let mut eye = aim + from * distance;
        eye.y = eye.y.max(feet.y + GROUND_CLEARANCE);
        (eye, aim)
    }

    /// Aims `scene`'s camera round `head`, through the lens it had.
    pub(crate) fn aim(&mut self, scene: &mut Scene, head: Vec3, feet: Vec3) {
        let (eye, aim) = self.view(head, feet);
        self.subject = eye.distance(aim);
        let mut camera = scene.camera_mut();
        let projection = camera.camera_data(1.0).proj;
        let fov_y = 2.0 * (1.0 / projection.y_axis.y).atan();
        camera.set_view(eye, aim - eye, fov_y);
    }

    /// Turns the camera by `turned` points of scroll, +x to the right and +y down.
    fn turn(&mut self, turned: Vec2) {
        self.yaw = (self.yaw + turned.x * TURN_PER_POINT).rem_euclid(TAU);
        self.pitch = (self.pitch - turned.y * TURN_PER_POINT).clamp(PITCH.0, PITCH.1);
    }

    /// Lays its look and its focus over the frame's post: the world's grade warmed, cooled, faded or made
    /// vivid, on both grades a blend reads, and focus on the character, where the camera aims, or far away.
    pub fn adjust_post(&self, post: &mut PostParams) {
        let subject = self.subject;
        for grade in [&mut post.grade_a, &mut post.grade_b] {
            *grade = look(LOOKS[self.choices.look], *grade);
        }
        match self.choices.focus_name() {
            "character" => {
                post.focus = Focus { distance: subject, sharp: 0.35, near: 0.6, far: 4.0, blur: 0.012 };
            }
            "background" => {
                post.focus = Focus { distance: 40.0, sharp: 20.0, near: 30.0, far: 200.0, blur: 0.01 };
            }
            _ => {}
        }
    }
}

/// The look `name` over `grade`: the world's own, or that shifted.
fn look(name: &str, grade: ColorGrade) -> ColorGrade {
    match name {
        "warm" => {
            ColorGrade { temperature: grade.temperature + 0.35, saturation: grade.saturation * 1.05, ..grade }
        }
        "cool" => ColorGrade { temperature: grade.temperature - 0.35, tint: grade.tint + 0.05, ..grade },
        "faded" => ColorGrade {
            saturation: grade.saturation * 0.6,
            contrast: grade.contrast * 0.85,
            lift: grade.lift + Vec3::splat(0.03),
            ..grade
        },
        "vivid" => ColorGrade { saturation: grade.saturation * 1.3, contrast: grade.contrast * 1.1, ..grade },
        _ => grade,
    }
}

/// How far over the player's feet the camera's eye stays, in metres: a low pitch at a far distance would
/// otherwise put it under the ground she stands on. Not collision: walls and steps still cut in.
pub const GROUND_CLEARANCE: f32 = 0.2;

/// Where the camera aims, for a head at `head`.
fn aim_at(head: Vec3) -> Vec3 {
    head - Vec3::Y * AIM_BELOW_EYES
}

/// Opens or closes photo mode as its screen comes and goes, and does what its rows asked since the last frame:
/// the hour, the weather and the face on the stage, and a picture. `pictures` is where pictures go and the
/// window's size, which a picture is drawn at [`picture_scale`] times; with `None` (a capture that only shows the
/// screen, a test's walk) a picture's asked for and none is taken. Call it once a frame, between frames, as the
/// wardrobe is followed. `alpha` is what the frame draws at.
pub fn follow_photo<H: FrameHooks<GameShow>>(
    stage: &mut Stage<GameShow, H>,
    alpha: f32,
    pictures: Option<(&Path, (u32, u32))>,
) {
    stage.show.pictures.poll(false);
    let wanted = stage.show.shows_photo_mode();
    stage.show.settle_after_photo();
    match (wanted, stage.show.photo.is_some()) {
        (true, false) => {
            let head = stage.show.shown.fight.show.player_head(alpha);
            stage.show.photo = Some(Box::new(PhotoMode::open(&stage.scene, head)));
            // The camera jumps to photo mode's, and back as it leaves: no history is carried across either.
            stage.scene.cut_view();
            tracing::info!(target: LOG_TARGET, "photo mode opens");
        }
        (false, true) => {
            if let Some(photo) = stage.show.photo.take() {
                leave(&photo, &mut stage.scene);
                stage.scene.cut_view();
                stage.show.left_photo_mode();
                stage.show.shown.fight.show.hold_player_face(None);
                tracing::info!(target: LOG_TARGET, "photo mode closes, and the stage is as it was");
            }
            stage.show.photo_asked.clear();
            return;
        }
        (false, false) => {
            stage.show.photo_asked.clear();
            return;
        }
        (true, true) => {}
    }
    if let Some(photo) = stage.show.photo.as_deref_mut() {
        photo.choices.follow_renderer(stage.renderer.settings());
    }
    let turned = stage.show.menus().map_or(Vec2::ZERO, game_ui::menus::GameMenus::turned);
    let mut picture = false;
    for index in 0..stage.show.photo_asked.len() {
        let ask = stage.show.photo_asked[index];
        let Some(photo) = stage.show.photo.as_deref_mut() else { break };
        match ask {
            PhotoAsk::Turn => photo.yaw = (photo.yaw + FRAC_PI_4).rem_euclid(TAU),
            PhotoAsk::Capture => picture = true,
            ask => {
                let document = stage.scene.weather_system().document();
                photo.choices.step(ask, |state| document.state(state).is_some());
                apply(photo, ask, &mut stage.scene, &mut stage.show.shown.fight.show);
            }
        }
    }
    stage.show.photo_asked.clear();
    if let Some(photo) = stage.show.photo.as_deref_mut() {
        photo.turn(turned);
    }
    // One picture writes at a time, even across visits to the screen.
    let writing = stage.show.pictures.writing.is_some() || stage.show.pictures.publishing.is_some();
    if picture && writing {
        tracing::info!(target: LOG_TARGET, "a picture is still saving: this one isn't taken");
    } else if picture && pictures.is_none() {
        tracing::warn!(target: LOG_TARGET, "a picture has nowhere to go: none is taken");
        stage.show.pictures.saved = Saved::Failed;
    } else if picture && let Some((pictures, size)) = pictures {
        let scale = picture_scale(Os::CURRENT);
        let taken = take_picture(stage, alpha, size, scale);
        match taken {
            Ok(taken) => {
                stage.show.pictures.writing = Some(write_off_frame(taken, pictures.to_owned()));
                stage.show.pictures.saved = Saved::Saving;
            }
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, "a picture isn't drawn");
                stage.show.pictures.saved = Saved::Failed;
            }
        }
    }
    if let Some(photo) = stage.show.photo.as_deref_mut() {
        photo.saved = stage.show.pictures.saved;
    }
    // A still preview: the fight's clock stands while the camera, the hour and the weather move, so eye adaptation
    // (M6 V4) and the lens flares' eased visibility (M6 V10b) would never step. Each frame settles them at once on
    // what it draws, as the editor's look-dev panes do.
    stage.renderer.settle_eye();
    stage.show.show_photo_choices();
}

/// Does what stepping `ask` on chose: the hour, the weather or the face.
fn apply(photo: &PhotoMode, ask: PhotoAsk, scene: &mut Scene, fight: &mut game_combat::fight::FightShow) {
    match ask {
        PhotoAsk::Hour => match HOURS[photo.choices.hour].1 {
            Some(hours) => scene.time_of_day_mut().clock_mut().set_hours(hours),
            None => {
                // The world as found (M6 Z3): its hour, and its weather as it stood, so the way back isn't a jump;
                // then the weather row's choice over it again.
                *scene.time_of_day_mut().clock_mut() = photo.found.clock.clone();
                scene.weather_system_mut().restore_world(&photo.found.weather);
                apply(photo, PhotoAsk::Weather, scene, fight);
            }
        },
        PhotoAsk::Weather => {
            let Some(state) = WEATHERS[photo.choices.weather].1 else {
                // The world's own: the tool photo mode found, by its states' names.
                scene.weather_system_mut().restore_tool(&photo.found.weather);
                return;
            };
            let blend = scene.weather_system().document().state(state).map(WeatherBlend::settled);
            if blend.is_none() {
                tracing::info!(target: LOG_TARGET, ?state, "the weather has no such state: it's left as it is");
            } else if let Err(error) = scene.set_weather_state(blend) {
                tracing::warn!(target: LOG_TARGET, %error, "photo mode's weather isn't shown");
            }
        }
        PhotoAsk::Expression => {
            let held = EXPRESSIONS[photo.choices.expression].1.map(|expression| (Name::new(expression), 1.0));
            fight.hold_player_face(held);
        }
        PhotoAsk::Turn | PhotoAsk::Distance | PhotoAsk::Focus | PhotoAsk::Look | PhotoAsk::Capture => {}
    }
}

/// Puts back what photo mode found on `scene`: the hour, as its clock had it, the weather's tool by its states'
/// names, and the world's weather as it stood, so the way back to the hour isn't a jump (M6 Z3). A zone a trip
/// arrived in meanwhile keeps the weather it arrived in (`WeatherSystem::restore`).
fn leave(photo: &PhotoMode, scene: &mut Scene) {
    *scene.time_of_day_mut().clock_mut() = photo.found.clock.clone();
    scene.weather_system_mut().restore(&photo.found.weather);
}

/// A picture: tightly packed RGBA8 rows, sRGB.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Picture {
    /// Each `factor` × `factor` block of it averaged into one pixel, in display encoding, as the inset's resolve
    /// boxes a supersampled scene: what a picture twice the window's size looks like at the window's.
    #[must_use]
    pub fn boxed_down(&self, factor: u32) -> Self {
        let factor = factor.max(1);
        let (width, height) = (self.width / factor, self.height / factor);
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        let count = factor * factor;
        for y in 0..height {
            for x in 0..width {
                let mut sum = [0u32; 4];
                for dy in 0..factor {
                    for dx in 0..factor {
                        let at = (((y * factor + dy) * self.width + x * factor + dx) * 4) as usize;
                        for (total, value) in sum.iter_mut().zip(&self.pixels[at..at + 4]) {
                            *total += u32::from(*value);
                        }
                    }
                }
                pixels.extend(sum.map(|total| ((total + count / 2) / count) as u8));
            }
        }
        Self { width, height, pixels }
    }

    /// Encoded as PNG.
    ///
    /// # Errors
    ///
    /// The encoder's.
    pub fn png(&self) -> Result<Vec<u8>, png::EncodingError> {
        let mut bytes = Vec::new();
        encode_png(&mut bytes, self.width, self.height, &self.pixels)?;
        Ok(bytes)
    }
}

/// Writes `rgba`, tightly packed 8-bit sRGB RGBA rows, as a PNG.
///
/// # Errors
///
/// Returns the encoder's error, including any failure to finish the file.
pub fn encode_png(
    out: impl std::io::Write,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<(), png::EncodingError> {
    let mut encoder = png::Encoder::new(out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    writer.finish()
}

/// The stage's frame drawn again with no interface, at `scale` times `size`, held at most to what the device
/// takes, and read back: [`PICTURE_FRAMES`] frames, then the one read. The window's next frame draws at its own
/// size again, which drops temporal AA's history as a camera cut does.
///
/// # Errors
///
/// An empty or oversized window, or a failure from the GPU, a frame or the readback.
pub fn take_picture<H: FrameHooks<GameShow>>(
    stage: &mut Stage<GameShow, H>,
    alpha: f32,
    size: (u32, u32),
    scale: u32,
) -> Result<Picture, AppInitError> {
    let most = stage.gpu.device().limits().max_texture_dimension_2d;
    if size.0 == 0 || size.1 == 0 || size.0.max(size.1) > most {
        return Err(AppInitError::msg(format!("cannot take a picture at {} × {}", size.0, size.1)));
    }
    let asked = scale;
    let scale = picture_times(size, scale, most);
    if scale < asked {
        tracing::info!(target: LOG_TARGET, ?size, scale, "the picture is taken smaller than asked, to fit");
    }
    let (width, height) = (size.0 * scale, size.1 * scale);
    // A wide window can fit a texture but exceed the device's buffer limit even at 1×.
    let readback = Readback::try_new(&stage.gpu, width, height).map_err(AppInitError::msg)?;
    let target = stage.target(width, height, wgpu::TextureUsages::COPY_SRC);
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let base = stage.quality.tier().resolution.base_scale(size.1);
    let window = (f64::from(size.0) * f64::from(size.1) * f64::from(base * base)) as u64;
    let pinned = picture_render_scale((width, height), picture_budget(Os::CURRENT, window));
    if pinned < 1.0 {
        tracing::info!(target: LOG_TARGET, width, height, scale = pinned, "the picture is drawn smaller and upscaled");
    }
    let settle = stage.show.shows_photo_mode();
    stage.show.taking_picture = true;
    let drawn = stage.draw_aside(pinned, |stage| {
        for sample in 0..=PICTURE_FRAMES {
            // Each render consumes the request. With the clock stopped, the eye and flares must
            // still follow the resolving picture, including the frame we actually read.
            if settle {
                stage.renderer.settle_eye();
            }
            stage.render(&view, alpha, |graph, target| {
                if sample == PICTURE_FRAMES {
                    readback.record(graph, target);
                }
            })?;
        }
        stage.check_gpu()?;
        readback.read(&stage.gpu).map_err(AppInitError::msg)
    });
    stage.show.taking_picture = false;
    let mut pixels = drawn?;
    if matches!(stage.format(), wgpu::TextureFormat::Bgra8UnormSrgb | wgpu::TextureFormat::Bgra8Unorm) {
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
    }
    Ok(Picture { width, height, pixels })
}

/// Encodes `picture` and writes it into `pictures` on a job, saying how it went on the channel returned.
fn write_off_frame(picture: Picture, pictures: PathBuf) -> mpsc::Receiver<Result<Publication, String>> {
    let (sender, receiver) = mpsc::channel();
    sapphire_jobs::spawn_async(move || {
        let written = picture.png().map_err(|error| error.to_string()).and_then(|png| {
            sapphire_platform::save_picture(&pictures, &png, sapphire_time::calendar_seconds())
                .map_err(|error| error.to_string())
        });
        let published = written.map(|path| {
            tracing::info!(target: LOG_TARGET, path = %path.display(), "a picture is saved");
            let publication = Publication::default();
            let result = publication.clone();
            sapphire_platform::publish_picture(&path, move |outcome| {
                let _ = result.set(match outcome {
                    Ok(()) => Saved::Done,
                    Err(error) => {
                        tracing::warn!(target: LOG_TARGET, %error, "the picture remains private to the app");
                        Saved::Private
                    }
                });
            });
            publication
        });
        let _ = sender.send(published);
    });
    receiver
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_job_stays_busy_until_its_result_is_collected() {
        let finished = Publication::default();
        finished.set(Saved::Done).unwrap();
        for (result, expected) in [(Ok(finished), Saved::Done), (Err("full".into()), Saved::Failed)] {
            let (send, job) = mpsc::channel();
            let mut pictures = Pictures { saved: Saved::Saving, writing: Some(job), publishing: None };
            pictures.poll(false);
            assert!(pictures.writing.is_some());
            send.send(result).unwrap();
            pictures.poll(true);
            assert!(pictures.writing.is_none());
            pictures.poll(false);
            assert_eq!(pictures.saved, expected);
        }
    }

    #[test]
    fn shutdown_drains_the_file_without_waiting_for_gallery_consent() {
        let (send, job) = mpsc::channel();
        let mut pictures = Pictures { saved: Saved::Saving, writing: Some(job), publishing: None };
        let permission = Publication::default();
        send.send(Ok(permission.clone())).unwrap();
        pictures.poll(true);
        assert!(pictures.writing.is_none());
        assert_eq!(pictures.saved, Saved::Saving);
        let mut next =
            Pictures { saved: pictures.saved, publishing: pictures.publishing.clone(), writing: None };
        permission.set(Saved::Private).unwrap();
        next.poll(false);
        assert_eq!(next.saved, Saved::Private);
        assert!(next.publishing.is_none());
    }

    #[test]
    fn each_choice_comes_round_and_shows_by_its_name() {
        let mut choices = PhotoChoices::default();
        let mut model = PhotoModel::default();
        choices.show(&mut model);
        assert_eq!(model, PhotoModel::default(), "the screen's sample is what it opens with");
        let all = |_: &str| true;
        for _ in 0..HOURS.len() {
            choices.step(PhotoAsk::Hour, all);
        }
        assert_eq!(choices, PhotoChoices::default(), "round to its first");
        choices.step(PhotoAsk::Weather, all);
        choices.step(PhotoAsk::Expression, all);
        choices.step(PhotoAsk::Turn, all);
        choices.show(&mut model);
        assert_eq!(
            (model.weather.as_str(), model.expression.as_str()),
            ("photo-weather-clear", "photo-expression-happy")
        );
    }

    #[test]
    fn focus_choices_follow_the_main_view_across_tiers() {
        use sapphire_render::quality::{TierId, TierTable};
        let mut choices = PhotoChoices::default();
        let mut model = PhotoModel::default();
        let tiers = TierTable::shipped();
        choices.step(PhotoAsk::Focus, |_| true);
        for id in [TierId::MobileHigh, TierId::MobileLow] {
            choices.follow_renderer(&tiers.get(id).render_settings());
            assert_eq!(choices.active_count(PhotoAsk::Focus, |_| true), 0);
            choices.step(PhotoAsk::Focus, |_| true);
            choices.show(&mut model);
            assert_eq!(model.focus, "photo-focus-unavailable");
        }
        for id in [TierId::DesktopLow, TierId::DesktopHigh] {
            choices.follow_renderer(&tiers.get(id).render_settings());
            assert_eq!(choices.active_count(PhotoAsk::Focus, |_| true), 3);
            choices.show(&mut model);
            assert_eq!(model.focus, "photo-focus-character");
        }
    }

    /// A weather whose state the document hasn't is passed over as the row steps, and isn't counted.
    #[test]
    fn a_weather_the_document_hasnt_is_passed_over() {
        let has = |state: &str| state != "snow" && state != "clear";
        assert_eq!(PhotoChoices::count(PhotoAsk::Weather, has), WEATHERS.len() - 2);
        assert_eq!(PhotoChoices::count(PhotoAsk::Weather, |_| true), WEATHERS.len());
        assert_eq!(PhotoChoices::count(PhotoAsk::Hour, has), HOURS.len());
        let mut choices = PhotoChoices::default();
        let mut shown = Vec::new();
        for _ in 0..PhotoChoices::count(PhotoAsk::Weather, has) {
            choices.step(PhotoAsk::Weather, has);
            shown.push(WEATHERS[choices.weather].0);
        }
        assert_eq!(shown, ["overcast", "rain", "mist", "now"], "round to its first, past snow and clear");
    }

    #[test]
    fn the_camera_stays_round_the_head_within_its_reach() {
        let mode = PhotoMode {
            choices: PhotoChoices::default(),
            yaw: 0.0,
            pitch: 0.0,
            found: Found {
                clock: TodClock::new(sapphire_time::ScaledClock::new().new_local_clock(), 9.0),
                weather: sapphire_world::weather::WeatherSystem::new(
                    sapphire_world::weather::default_weather(),
                    None,
                )
                .hold(),
            },
            saved: Saved::None,
            subject: 1.0,
        };
        let (head, feet) = (Vec3::new(1.0, 1.6, -2.0), Vec3::new(1.0, 0.1, -2.0));
        let mut turned = mode;
        for step in 0..200 {
            turned.turn(Vec2::new(37.0, if step % 2 == 0 { 900.0 } else { -900.0 }));
            turned.choices.step(PhotoAsk::Distance, |_| true);
            let (eye, aim) = turned.view(head, feet);
            let reach = eye.distance(aim);
            assert!((MIN_DISTANCE..=MAX_DISTANCE).contains(&reach), "{reach}");
            assert!(
                eye.y >= feet.y + GROUND_CLEARANCE - 1e-5,
                "the eye at {eye} is under her feet at {feet}"
            );
            assert!(turned.pitch >= PITCH.0 && turned.pitch <= PITCH.1);
        }
    }

    #[test]
    fn a_look_shifts_the_grade_and_the_worlds_is_untouched() {
        let grade = PostParams::default().grade_a;
        assert_eq!(look("world", grade), grade);
        for name in &LOOKS[1..] {
            assert_ne!(look(name, grade), grade, "{name}");
        }
    }

    #[test]
    fn a_picture_boxes_down_to_the_mean_of_each_block() {
        let picture = Picture {
            width: 2,
            height: 2,
            pixels: vec![0, 0, 0, 255, 255, 255, 255, 255, 2, 4, 6, 255, 1, 1, 1, 255],
        };
        assert_eq!(picture.boxed_down(2).pixels, [65, 65, 66, 255]);
        let png = picture.png().expect("encodes");
        let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        assert_eq!(reader.info().srgb, Some(png::SrgbRenderingIntent::Perceptual));
        let mut pixels = [0; 16];
        reader.next_frame(&mut pixels).unwrap();
        assert_eq!(pixels.as_slice(), picture.pixels);
    }

    #[test]
    fn desktop_pictures_are_twice_the_window_and_phones_its_size() {
        assert_eq!(picture_scale(Os::MacOs), 2);
        assert_eq!(picture_scale(Os::Windows), 2);
        assert_eq!(picture_scale(Os::Linux), 2);
        assert_eq!(picture_scale(Os::Ios), 1);
        assert_eq!(picture_scale(Os::Android), 1);
    }

    #[test]
    fn a_picture_draws_every_pixel_within_its_budget() {
        // A 1280 x 720 window on Desktop-Low, whose 1080 rows' cap would draw its 2x picture from 1080 rows:
        // the picture's own 1440 are drawn.
        let budget = picture_budget(Os::MacOs, 1280 * 720);
        assert_eq!(picture_render_scale((2560, 1440), budget), 1.0);
        assert_eq!(picture_render_scale((3840, 2160), budget), 1.0, "a 1080p window's, every pixel");
        // A 1440p window's 2x picture draws the budget's 3840 x 2160 and is upscaled.
        let scale = picture_render_scale((5120, 2880), budget);
        assert!((scale - 0.75).abs() < 1e-6, "{scale}");
        // On a phone, twice the window's own frame: a 2532 x 1170 screen drawn at 0.75, its picture at its size.
        let window = (2532.0 * 1170.0 * 0.75 * 0.75) as u64;
        let scale = picture_render_scale((2532, 1170), picture_budget(Os::Ios, window));
        assert_eq!(scale, 1.0, "within twice the window's");
        let scale = picture_render_scale((2532, 1170), picture_budget(Os::Android, window / 4));
        assert!((scale - 0.75 * 2f32.sqrt() / 2.0).abs() < 1e-3, "{scale}");
    }

    #[test]
    fn a_picture_is_at_most_twice_4k() {
        const MOST: u32 = 16_384;
        assert_eq!(picture_times((1920, 1080), 2, MOST), 2);
        assert_eq!(picture_times((1920, 1080), u32::MAX, 3840), 2);
        assert_eq!(picture_times((3840, 2160), 2, MOST), 2, "4K's is 7680 x 4320");
        assert_eq!(picture_times((5120, 2880), 2, MOST), 1, "5K's is taken at its size");
        assert_eq!(picture_times((6016, 3384), 2, MOST), 1);
        assert_eq!(picture_times((1920, 1080), 2, 2048), 1, "the device's largest texture");
        assert_eq!(picture_times((1280, 720), 1, MOST), 1, "a phone's");
        // So what's drawn inside is never under half the picture's side.
        for window in [(1920, 1080), (2560, 1440), (3840, 2160), (5120, 2880), (6016, 3384), (7680, 4320)] {
            let times = picture_times(window, 2, MOST);
            let size = (window.0 * times, window.1 * times);
            let inside = picture_render_scale(size, picture_budget(Os::MacOs, 0));
            assert!(inside >= 0.5, "{window:?}: {inside}");
        }
        assert_eq!(picture_render_scale((5120, 2880), picture_budget(Os::MacOs, 0)), 0.75, "5K at its size");
    }

    /// A trip goes on while the game is paused, so it may arrive under photo mode (M6 Z3, from its review of the stage
    /// and game). The new zone's weather plan, laid as an arrival lays one (`set_plan`, here through the tool's plan,
    /// since a zone's cooked look needs content), is the weather once photo mode leaves: the new zone's settled state
    /// at the found hour and its shares re-warmed there, never the last zone's put back over it.
    #[test]
    fn a_trip_that_arrives_under_photo_mode_keeps_its_weather_when_it_leaves() {
        use std::sync::Arc;

        use sapphire_render::MeshHandle;
        use sapphire_world::weather::{WeatherPlan, WeatherSetup, WeatherSystem, default_weather};

        let document = default_weather();
        let state = |name: &str| document.state(name).expect("a shipped state");
        let laid = |name: &str| {
            Some(WeatherSetup { document: Arc::clone(&document), plan: WeatherPlan::always(state(name)) })
        };
        let mut scene =
            Scene::with_character(MeshHandle::from_raw(0), [[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]], false);
        let mut fight = game_combat::fight::FightShow::default();
        let frame = |scene: &mut Scene, fight: &mut game_combat::fight::FightShow| {
            scene.frame_packet(1.0, Some((64, 36)), fight);
            scene.end_frame();
        };
        // A rainy zone, the game paused in it.
        scene.set_tool_weather_plan(laid("rain"));
        for _ in 0..3 {
            frame(&mut scene, &mut fight);
        }
        let mut photo = PhotoMode::open(&scene, None);
        photo.choices.step(PhotoAsk::Hour, |_| true);
        apply(&photo, PhotoAsk::Hour, &mut scene, &mut fight);
        frame(&mut scene, &mut fight);
        // The trip arrives in a snowy one, drawn under photo mode's hour.
        scene.set_tool_weather_plan(laid("snow"));
        frame(&mut scene, &mut fight);
        leave(&photo, &mut scene);
        frame(&mut scene, &mut fight);
        let mut fresh = WeatherSystem::new(Arc::clone(&document), WeatherPlan::always(state("snow")).into());
        let found = scene.weather_system().clock().expect("resolved");
        fresh.resolve(found, Vec3::ZERO, None);
        assert_eq!(
            scene.weather_system().blend(),
            Some(WeatherBlend::settled(state("snow"))),
            "the new zone's"
        );
        assert_eq!(scene.weather_system().shares(), fresh.shares(), "re-warmed as it arrived");
    }

    /// The hour row stepped away and round to "now" shows the world as photo mode found it (M6 Z3, a fix after
    /// its second review): a change in flight and the shares as they were, as a scene that never opened
    /// photo mode draws them, not the found hour arrived at again as a jump.
    #[test]
    fn the_hour_round_to_now_shows_the_weather_as_found() {
        use std::sync::Arc;

        use sapphire_render::MeshHandle;
        use sapphire_world::weather::{WeatherOverride, WeatherPlan, WeatherSetup, default_weather};

        let document = default_weather();
        let state = |name: &str| document.state(name).expect("a shipped state");
        let frame = |scene: &mut Scene, fight: &mut game_combat::fight::FightShow| {
            scene.frame_packet(1.0, Some((64, 36)), fight);
            scene.end_frame();
        };
        // A clear zone, then rain asked for over 60 s, 30 s of it played before the pause.
        let paused = |fight: &mut game_combat::fight::FightShow| {
            let mut scene =
                Scene::with_character(MeshHandle::from_raw(0), [[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]], false);
            let plan = WeatherPlan::always(state("clear"));
            scene.set_tool_weather_plan(Some(WeatherSetup { document: Arc::clone(&document), plan }));
            for _ in 0..3 {
                frame(&mut scene, fight);
            }
            let rain = WeatherOverride { state: state("rain"), seconds: Some(60.0) };
            scene.weather_system_mut().set_override(Some(rain)).expect("a state");
            for tick in 0..1_800 {
                scene.step();
                if tick % 6 == 5 {
                    frame(&mut scene, fight);
                }
            }
            scene
        };
        let mut fight = game_combat::fight::FightShow::default();
        let mut never = paused(&mut fight);
        let mut scene = paused(&mut fight);
        let blend = scene.weather_system().blend().expect("a blend");
        assert!(blend.weight > 0.0 && blend.weight < 1.0, "a change in flight: {blend:?}");
        let mut photo = PhotoMode::open(&scene, None);
        photo.choices.step(PhotoAsk::Hour, |_| true);
        apply(&photo, PhotoAsk::Hour, &mut scene, &mut fight);
        frame(&mut scene, &mut fight);
        for _ in 1..HOURS.len() {
            photo.choices.step(PhotoAsk::Hour, |_| true);
        }
        assert_eq!(HOURS[photo.choices.hour].1, None, "round to now");
        apply(&photo, PhotoAsk::Hour, &mut scene, &mut fight);
        frame(&mut scene, &mut fight);
        for _ in 0..2 {
            frame(&mut never, &mut fight);
        }
        assert_eq!(scene.weather_system().blend(), never.weather_system().blend(), "the change as it was");
        assert_eq!(
            scene.weather_system().shares(),
            never.weather_system().shares(),
            "the shares as they were"
        );
    }
}
