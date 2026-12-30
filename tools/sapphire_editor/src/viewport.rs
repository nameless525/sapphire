//! The viewport: the real renderer, through `sapphire_stage`, in a pane, on the window's device.
//!
//! There's one route through the renderer, the stage's: [`stand`] makes the stage a game's fight stands on, and
//! [`StageView::draw`] hands it a texture of the pane's size. A frame runs in this order: egui's pass says where
//! the pane is ([`ViewportPane`], which holds nothing of the GPU's), the stage draws at that size, and egui
//! paints. So a resize shows in its own frame. Nothing here steps a simulation at rest, and a stage draws only
//! when something's changed, until temporal AA has settled: an editor left open costs what it did.
//!
//! A run ([`crate::play`]) is another stage, made fresh: what stood goes first, the fight starts on a snapshot's
//! moves, the game's bindings play it, and stopping it or a tab away stands the viewport again. It holds copies, so
//! nothing a game does can reach a document.
//!
//! A zone (M3 E5) stands another stage, with no fight: each placement drawn on its own as its shape's mesh from an
//! editor's cook ([`sapphire_stage::scene::Scene::lay_out_zone`]), where the document has it now, the gizmo on
//! the one selected and every object's marks ([`ZoneMarks`], M6 T9a), drawn by the stage's debug draws, and what
//! the zone pane's toggles have on over them ([`ZoneOverlay`], M6 T11: the navmesh, the colliders and the cook's
//! refusals, [`crate::overlay`]). An edit moves an instance: nothing is cooked, loaded or built. The character
//! stands at the zone's origin, for a measure of size.
//!
//! A foliage document (M6 G2c) stands a zone's stage too, with the cell its pane shows drawn in 3D: the
//! cook's set of the cell in the renderer's foliage field ([`sapphire_stage::Content::preview_zone_field`]),
//! as a zone's streamer places a cell, every grass chunk at once, among the zone's own meshes there laid out
//! as a zone's are ([`crate::foliage::FoliagePreview`]). A new cook, a cell picked or another document draws
//! it again; the view starts over the cell's plants, and a new cook of the same cell keeps where it looks.
//! The pane's Viewport row sets the renderer's preview of the field on that stage alone
//! ([`sapphire_render::FieldPreview`]: a level forced, the canopy proxies drawn); another stands the stage
//! again, so the view settles from nothing as a capture with the same preview does, rather than on the
//! history the old one drew.
//!
//! A screen (M3 E5) stands a stage with no fight, and draws over it as the game does, through `game_ui`'s
//! [`ScreenStack`], loaded from the cook and then shown as its document reads now, with the stand-in values the
//! screen pane holds ([`crate::screen`]), over the flat color the game's screens' goldens stand behind them. A
//! screen with a 3D inset shows the stage's character in it, as the character screen does. Its frame is the
//! aspect's size, not the pane's, shown whole in the pane: what a capture at that size draws. An edit makes a
//! new tree, and nothing's loaded or built.
//!
//! A timeline (M3 E5) plays on the stage a fight stands on, as the game plays it: cooked from its document,
//! from its start on a fresh stage, a frame of [`crate::app::RATE`] at a time with nothing drawn, to the
//! playhead, which then draws as any change does. So the frame at a playhead is the frame a capture at that
//! time draws. Forward, it plays on; back, or after an edit, it starts over on a fresh stage. The view can't
//! turn: the timeline's camera is the view. A timeline a zone's scenario lists (M6 T16b) plays on that scenario's
//! fight instead, stood in its zone by the game's own route ([`stand_zone_fight`]). Piloting takes the view over from
//! the timeline's camera where it is, turned and dollied as a view from outside is, at the roll the camera lane
//! holds, with the selected camera key's frustum and targets drawn ([`ShotMarks`]) and its targets dragged; a key
//! from view keys it. Piloting stopped stands a fresh stage again, so the frame is a capture's once more.
//!
//! A day or a light rig library (M6 T15a) stands the look-dev stage by its one path
//! ([`sapphire_stage::lookdev::stand`]), from the description a plain `sapphire_sandbox --look-dev <shot> --capture`
//! stands by, on the window's device, at the look pane's shot, tier and hour, running on the document as it reads
//! now ([`crate::look`]): an edit hands the stage its new value ([`sapphire_stage::lookdev::show`]), and nothing's
//! cooked or loaded. What the new value draws that the old didn't (a day gone wet) is declared and built off the
//! frame, and no frame draws until it's in. The frames of a change show it at once, on the history they had; once
//! it's held still for a settle, the renderer's frame history starts again ([`sapphire_render::Renderer::build_tier`]
//! at the tier it has, built off the frame) and the view settles anew from nothing, as a capture's does, so the frame
//! it rests on is the capture's frame to the pixel; a new size does the same. A tier change builds the new tier's
//! renderer off the frame while the old one draws (M4 T3's change in place), and takes it when it's built: nothing
//! builds on a frame. Picking the tier that draws before it lands lets it go; one that can't be built is refused,
//! and the picker goes back. Another shot stands the stage again.
//!
//! An effects library (M6 T14) stands the same stage the same way, at the effects pane's shot and tier and at
//! [`crate::effects::HOUR`], with an effect still at its playhead in front of the character
//! ([`sapphire_stage::scene::Scene::preview_effect`]): stepped from its start at the fixed step, in the tier's budget,
//! so a time reached forward or by a scrub back draws one frame. The stage declares what the whole library can draw,
//! so another effect or time builds nothing; a library that draws more builds it off the frame first. What it draws
//! is counted for the pane by the renderer, as any frame's effects are ([`sapphire_render::VfxRenderStats`]).
//!
//! Everything on the GPU is the window's to drop: a lost device takes the [`StageView`] with it, and the next
//! is made from what the editor holds, which is the documents. `tests/viewport.rs` and
//! `tests/viewport_stage.rs` hold what makes it right, on a real GPU and with no window.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use game_combat::combat::{CombatOption, read_bindings};
use game_combat::documents::FightDocuments;
use game_combat::fight::{Fight, fight_stage};
use game_ui::screen::{ScreenStack, StackSetup};
use sapphire_assets::manifest::{self, Manifest};
use sapphire_assets::ui::{UiDocument, UiModel};
use sapphire_assets::{AssetChange, AssetId};
use sapphire_controls::CombatControls;
use sapphire_gameplay::ActorId;
use sapphire_gameplay::replay::{LiveMoves, RunStart};
use sapphire_input::InputMap;
use sapphire_look::{UiDrawList, UiPageState};
use sapphire_math::{Vec2, Vec3};
use sapphire_moves::MoveSet;
use sapphire_platform::{AppInitError, Event, Host, Timestamp, WindowEvent};
use sapphire_render::quality::{OcclusionSetting, QualitySettings, Switch, TierId};

use sapphire_render::{
    AdaptationStats, CameraData, DebugView, Msaa, PipelineInventory, PostVariants, RenderSettings, Renderer,
    TierBuild, TierRefused, VfxFrame, VfxRenderStats, WarmUpRequest,
};
use sapphire_rhi::GpuContext;
use sapphire_rhi::wgpu;
use sapphire_sequencer::Origin;
use sapphire_stage::bodies::{Finished, List, Posing};
use sapphire_stage::lookdev;
use sapphire_stage::scene::{LaidOut, Scene, TownLook};
use sapphire_stage::vfx::EffectAt;
use sapphire_stage::{
    CaptureTextures, Content, ContentChanges, FrameLaps, Placing, SceneShow, Stage, StageDesc,
};
use sapphire_time::{FixedStepConfig, FixedStepDriver, Stopwatch};
use sapphire_timeline::{CameraKey, FocusOn, Timeline};
use sapphire_ui::Atlas;
use sapphire_vfx::VfxBudget;
use sapphire_zone::foliage::{ArchivedScatterSet, Placed};
use sapphire_zone::grid::CellCoord;
use sapphire_zone::{ScatterSet, ZoneDocument};

use crate::brush::Disc;
use crate::foliage::FoliagePreview;
use crate::gizmo::{Gizmo, ViewCamera};
use crate::look::{LookShot, LookShown, LookView};
use crate::markers::{Frustum, ZoneObjects};
use crate::overlay::{OverlayDrawn, ZoneOverlay};
use crate::play::{PlayRequest, Snapshot};
use crate::screen::{ScreenShown, StandIn, model_of};
use crate::sequence::View;
use crate::terrain::OpenTile;
use sapphire_render::FieldPreview;

/// The format a viewport draws in: an sRGB target, which encodes what post returns (`post.wgsl`).
pub const VIEWPORT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// The format egui samples it in. `egui_wgpu` takes a native texture's values as sRGB-encoded already, and
/// documents `Rgba8Unorm` only, so it needs a plain view of the same bytes. An sRGB view decodes on
/// sampling, and egui then treats the linear values as encoded: the frame comes out too dark.
pub const VIEWPORT_SAMPLED_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Where in a pane a viewport shows, and the size of texture that fills it: on whole pixels, since a pane's edges
/// fall between them when its shares do, and a frame sampled off the grid moves every pixel in it.
#[must_use]
pub fn on_pixels(pane: egui::Rect, pixels_per_point: f32) -> (egui::Rect, (u32, u32)) {
    use egui::emath::GuiRounding as _;
    let rect = pane.round_to_pixels(pixels_per_point);
    let size = rect.size() * pixels_per_point;
    (rect, (size.x.round() as u32, size.y.round() as u32))
}

/// A frame of `size` pixels in `pane`, whole: centred, as large as fits, its shape kept.
#[must_use]
pub fn fit(pane: egui::Rect, (width, height): (u32, u32)) -> egui::Rect {
    let scale = (pane.width() / width as f32).min(pane.height() / height as f32);
    egui::Rect::from_center_size(pane.center(), egui::vec2(width as f32, height as f32) * scale)
}

/// The frames a shot is framed for (M6 T16b): a desktop's or a console's 16:9, a phone held wide (19.5:9, as most
/// recent phones are) and a tablet's 4:3, each by its name and a colour of its own.
pub const SAFE_FRAMES: [(&str, f32, egui::Color32); 3] = [
    ("16:9", 16.0 / 9.0, egui::Color32::from_rgb(240, 240, 240)),
    ("19.5:9", 19.5 / 9.0, egui::Color32::from_rgb(120, 200, 255)),
    ("4:3", 4.0 / 3.0, egui::Color32::from_rgb(255, 200, 90)),
];

/// How much of a safe frame's width and height its title-safe area keeps: 90%, an inset of 5% on each side. That's
/// the graphics-safe area of SMPTE ST 2046-1 and EBU R 95 for 16:9 television, taken here for every aspect; recalled
/// from those standards, not checked against their text.
pub const TITLE_SAFE: f32 = 0.9;

/// Where a safe frame of `aspect` lies over a stage's `frame` (M6 T16b), and whether it reaches past the frame's
/// sides. The camera keeps its vertical field of view whatever the screen's shape (it widens, never crops its
/// height), so a screen of any aspect shows the frame's full height: each safe frame is the frame's height tall
/// and `aspect` times that wide, centred. One narrower than the frame shows what its screen crops at the sides; one
/// wider shows more than the stage renders, so it's drawn clipped at the frame's sides and said to reach past them.
#[must_use]
pub fn safe_frame(frame: egui::Rect, aspect: f32) -> (egui::Rect, bool) {
    let outer =
        egui::Rect::from_center_size(frame.center(), egui::vec2(frame.height() * aspect, frame.height()));
    (outer, outer.width() > frame.width() + 0.5)
}

/// Draws [`SAFE_FRAMES`] over a stage's `frame`, each where [`safe_frame`] puts it, with its title-safe area
/// ([`TITLE_SAFE`]) dashed inside it, clipped to the frame. It's the pane's own drawing, on egui's painter: nothing
/// of it reaches the stage's frame.
pub fn draw_safe_frames(painter: &egui::Painter, frame: egui::Rect) {
    let painter = painter.with_clip_rect(frame.intersect(painter.clip_rect()));
    for (row, (name, aspect, color)) in SAFE_FRAMES.into_iter().enumerate() {
        let (outer, past) = safe_frame(frame, aspect);
        let stroke = egui::Stroke::new(1.0, color);
        painter.rect_stroke(outer, 0.0, stroke, egui::StrokeKind::Inside);
        let inner = egui::Rect::from_center_size(outer.center(), outer.size() * TITLE_SAFE);
        let corners = [inner.left_top(), inner.right_top(), inner.right_bottom(), inner.left_bottom()];
        for (at, corner) in corners.iter().enumerate() {
            let edge = [*corner, corners[(at + 1) % 4]];
            painter.add(egui::Shape::dashed_line(&edge, stroke, 6.0, 4.0));
        }
        let (label, at) = if past {
            (format!("{name}, reaches past the pane"), egui::pos2(frame.left(), inner.top()))
        } else {
            (name.to_owned(), inner.left_top())
        };
        // Every frame is as tall as the pane, so their names stand a row apart.
        let at = at + egui::vec2(3.0, 2.0 + 13.0 * row as f32);
        painter.text(at, egui::Align2::LEFT_TOP, label, egui::FontId::monospace(11.0), color);
    }
}

/// What a viewport stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stood {
    Fight,
    /// A zone's scenario's fight, in its zone, for a timeline that scenario lists (M6 T16b).
    ZoneFight(&'static str),
    Zone,
    /// A foliage document's cell, in its zone (M6 G2c).
    Field,
    Screen,
}

/// Inputs that can change whether a preview stands on the current cook.
#[derive(PartialEq)]
enum Preview {
    Stage(Stood),
    Look(LookView, AssetId, Arc<TownLook>, Option<EffectAt>),
}

impl Preview {
    /// The effect's playhead is left out: a stage that failed would be made again each tick it plays.
    fn look(view: LookView, character: AssetId, look: &Arc<TownLook>, effect: Option<EffectAt>) -> Self {
        Self::Look(view, character, Arc::clone(look), effect.map(|effect| EffectAt { ticks: 0, ..effect }))
    }
}

/// The look-dev stage the look pane shows (M6 T15a), and what it was last handed. Nothing plays on it.
struct LookState {
    stage: Stage,
    shot: LookShot,
    /// Whether it runs eye adaptation (M6 V4, the weather pane's preview): a change stands it again.
    adaptation: bool,
    /// The playable kind standing in it: the heroine, or the one wearing the ramp or material shown (M6 T15b).
    character: AssetId,
    look: Arc<TownLook>,
    hour: f32,
    /// The tier asked for and building off the frame, and since when.
    tier: Option<(TierId, Stopwatch)>,
    /// A tier whose renderer couldn't be built: not asked for again until another is.
    refused: Option<TierId>,
    /// What the look last handed it draws, building off the frame: no frame draws until it's in, so none builds it.
    warming: Option<WarmUpRequest>,
    /// The frame history's new start, building off the frame at the tier the stage has.
    /// The history's restart building, and the device's error count when it began.
    restart: Option<(TierBuild, u32)>,
    /// Something's changed since the history last started: once the view's held still for a settle, it starts
    /// again.
    changed: bool,
    /// What the last tier change took, for the bar.
    said: Option<String>,
    /// The effect it shows still in front of the character (M6 T14), and the budget it plays within: the tier's that
    /// draws.
    effect: Option<EffectAt>,
    budget: VfxBudget,
    /// Where eye adaptation's reading stands against the last change to what it reads (M6 V4).
    eye: EyeMark,
}

/// The last change to what the look-dev stage's eye adaptation reads (M6 V4).
#[derive(Debug, Default)]
struct EyeMark {
    /// The frames the renderer had prepared at it: only a reading of a frame after them is one of what the stage draws
    /// now.
    read_after: u64,
    /// Frames settled past [`SETTLING_FRAMES`] since, waiting on a reading.
    waited: u32,
}

impl EyeMark {
    /// What the stage draws has changed: a reading of a frame `renderer` prepared before says nothing of it, so only
    /// one after counts, and the pane has none till then.
    fn moved(&mut self, renderer: &Renderer, pane: &mut ViewportPane) {
        *self = Self { read_after: renderer.stats().adaptation.prepared, waited: 0 };
        pane.adaptation = None;
        if let Some(eye) = &mut pane.eye {
            eye.drew = None;
        }
    }
}

#[derive(Debug)]
pub struct ViewportTarget {
    pub texture: wgpu::Texture,
    /// What the engine renders to.
    pub render_view: wgpu::TextureView,
    /// What egui samples.
    pub sampled_view: wgpu::TextureView,
}

impl ViewportTarget {
    #[must_use]
    pub fn new(device: &wgpu::Device, (width, height): (u32, u32)) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("viewport"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: VIEWPORT_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[VIEWPORT_SAMPLED_FORMAT],
        });
        let render_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let sampled_view = texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(VIEWPORT_SAMPLED_FORMAT),
            ..wgpu::TextureViewDescriptor::default()
        });
        Self { texture, render_view, sampled_view }
    }

    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        (self.texture.width(), self.texture.height())
    }
}

/// Who the keys play.
const PLAYER: ActorId = ActorId::from_raw(1).expect("not zero");

/// The longest a frame's presentation moves by, as the game has it.
const MAX_PRESENTATION_DT: Duration = Duration::from_millis(100);

/// How the viewport's note starts when the look-dev stage refuses the effects pane's effect.
const CANT_PLAY: &str = "The look-dev stage can't play it: ";

/// How many frames a change draws, for temporal AA to settle on what it shows.
pub const SETTLING_FRAMES: u32 = 16;

/// What the fight in a viewport is: nobody's playing it.
#[must_use]
pub fn the_fight() -> CombatOption {
    CombatOption::Fight { script: None, party: false }
}

/// A run's controls, on the bindings `documents` name, or Sapphire's own, as the game takes them.
pub fn controls_of(documents: &FightDocuments) -> Result<CombatControls, String> {
    let controls = match &documents.bindings {
        Some(bindings) => InputMap::new(bindings.clone())
            .map_err(|error| error.to_string())
            .and_then(|map| CombatControls::new(map).map_err(|error| error.to_string())),
        None => CombatControls::with_default_bindings().map_err(|error| error.to_string()),
    };
    controls.map_err(|error| format!("the game's bindings: {error}"))
}

/// A camera from outside the game: looks at `focus` from `distance` away.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutsideView {
    pub focus: Vec3,
    /// Radians about up, with 0 looking down -Z, as [`sapphire_stage::orbit::OrbitCamera`] reckons it.
    pub yaw: f32,
    /// Radians above level.
    pub pitch: f32,
    pub distance: f32,
    pub fov_y: f32,
}

impl OutsideView {
    /// How far a view starts from what it's looking at, since a frame doesn't say.
    const DISTANCE: f32 = 5.0;
    const PITCH_LIMIT: f32 = 1.5;
    const RADIANS_PER_POINT: f32 = 0.005;
    const DOLLY_PER_POINT: f32 = 0.002;

    /// The view `camera` has.
    #[must_use]
    pub fn of(camera: &CameraData) -> Self {
        let forward = -camera.view.row(2).truncate();
        Self {
            focus: camera.position + forward * Self::DISTANCE,
            yaw: (-forward.x).atan2(-forward.z),
            pitch: (-forward.y).atan2(forward.x.hypot(forward.z)),
            distance: Self::DISTANCE,
            fov_y: 2.0 * (1.0 / camera.proj.y_axis.y).atan(),
        }
    }

    #[must_use]
    pub fn forward(&self) -> Vec3 {
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
        Vec3::new(-sin_yaw * cos_pitch, -sin_pitch, -cos_yaw * cos_pitch)
    }

    #[must_use]
    pub fn eye(&self) -> Vec3 {
        self.focus - self.forward() * self.distance
    }

    /// The view of a camera key (M6 T16b): from its eye, at its look-at, with its field of view. Its roll is the
    /// stage's to turn ([`ViewShow::roll_degrees`]).
    #[must_use]
    pub fn of_key(key: &CameraKey) -> Self {
        let (eye, look_at) = (Vec3::from(key.eye), Vec3::from(key.look_at));
        let forward = (look_at - eye).normalize_or(Vec3::NEG_Z);
        Self {
            focus: look_at,
            yaw: (-forward.x).atan2(-forward.z),
            pitch: (-forward.y).atan2(forward.x.hypot(forward.z)),
            distance: eye.distance(look_at),
            fov_y: key.fov_degrees.to_radians(),
        }
        .reaching(eye.distance(look_at))
    }

    /// What "Camera key from view" takes of this view (M6 T16b): its eye, look-at and field of view; or, while it's
    /// still the view piloting started at from `start` ([`Self::of_key`]), `start`'s own numbers, so a key from a view
    /// nobody moved writes the key back as it was, whatever its reach (which [`Self::of_key`] holds to a pilot's)
    /// and however an `f32` rounds the eye it gives back.
    #[must_use]
    pub fn key_view(&self, start: Option<&CameraKey>) -> View {
        match start {
            Some(key) if Self::of_key(key) == *self => {
                View { eye: key.eye, look_at: key.look_at, fov_degrees: key.fov_degrees }
            }
            _ => View {
                eye: self.eye().to_array(),
                look_at: self.focus.to_array(),
                fov_degrees: self.fov_y.to_degrees(),
            },
        }
    }

    /// The same eye and direction, looking at what's `distance` ahead (at least half a metre, as a scroll allows).
    #[must_use]
    pub fn reaching(self, distance: f32) -> Self {
        let distance = distance.clamp(0.5, 200.0);
        Self { focus: self.eye() + self.forward() * distance, distance, ..self }
    }

    /// Turns by a drag of `points`, and comes closer by a scroll of `dolly` points.
    pub fn moved(&mut self, points: Vec2, dolly: f32) {
        self.turned(points);
        self.distance = (self.distance * (-dolly * Self::DOLLY_PER_POINT).exp()).clamp(0.5, 200.0);
    }

    /// A view from above and aside of everything `zone` places, whole.
    #[must_use]
    pub fn of_zone(zone: &ZoneDocument) -> Self {
        let points = || zone.placements.iter().map(|placement| Vec3::from(placement.at));
        let count = zone.placements.len().max(1) as f32;
        let focus = points().fold(Vec3::ZERO, |sum, at| sum + at) / count;
        let reach = points().map(|at| at.distance(focus)).fold(0.0_f32, f32::max);
        Self { focus, yaw: 0.6, pitch: 0.5, distance: ((reach + 3.0) * 1.8).clamp(5.0, 200.0), fov_y: 0.8 }
    }

    /// A view from above and aside of a cell's plants, whole (M6 G2c): round their roots, or the cell's
    /// square at nought with none.
    #[must_use]
    pub fn of_cell(
        set: Option<&ArchivedScatterSet>,
        grass: &[Placed],
        cell: CellCoord,
        cell_size: f32,
    ) -> Self {
        let roots = set.into_iter().flat_map(|set| set.chunks.iter()).map(|chunk| {
            let min = chunk.roots_min.each_ref().map(|value| value.to_native());
            let max = chunk.roots_max.each_ref().map(|value| value.to_native());
            (Vec3::from(min), Vec3::from(max))
        });
        let square = (
            Vec3::new(cell.x as f32 * cell_size, 0.0, cell.z as f32 * cell_size),
            Vec3::new((cell.x + 1) as f32 * cell_size, 0.0, (cell.z + 1) as f32 * cell_size),
        );
        let clumps = grass.iter().map(|clump| [Vec3::from(clump.instance.position); 2]).map(|[a, b]| (a, b));
        let (min, max) = roots.chain(clumps).reduce(|(a, b), (c, d)| (a.min(c), b.max(d))).unwrap_or(square);
        let focus = (min + max) * 0.5;
        let reach = (max - min).length() * 0.5;
        Self { focus, yaw: 0.6, pitch: 0.5, distance: ((reach + 3.0) * 1.8).clamp(5.0, 200.0), fov_y: 0.8 }
    }

    fn turned(&mut self, points: Vec2) {
        self.yaw -= points.x * Self::RADIANS_PER_POINT;
        self.pitch =
            (self.pitch + points.y * Self::RADIANS_PER_POINT).clamp(-Self::PITCH_LIMIT, Self::PITCH_LIMIT);
    }
}

/// What plays in a viewport: a fight, as the game stands it, and the view from outside it if there is one.
#[derive(Default)]
pub struct ViewShow {
    pub fight: Fight,
    /// Takes over from the game's own camera.
    pub outside: Option<OutsideView>,
    /// The bindings, in a run.
    pub controls: Option<CombatControls>,
    /// Where the view looks across the ground, which the next tick's stick turns by.
    camera_yaw: f32,
    /// The gizmo, on a zone's placement.
    pub gizmo: Option<Gizmo>,
    /// The brush's disc on a zone's ground (M6 T13b).
    pub brush: Option<Disc>,
    /// A zone's objects' marks.
    pub marks: Option<ZoneMarks>,
    /// What's drawn over a zone beside its marks (M6 T11).
    pub overlay: ZoneOverlay,
    /// What the last frame drew of it.
    pub drawn: OverlayDrawn,
    /// What the frame's camera shows, as it presented it: a zone's marks and overlays are drawn only in it (M6 T12).
    pub view: Option<Frustum>,
    /// A screen over it all.
    pub screen: Option<ScreenStack>,
    /// A pilot keeps the timeline key's roll in degrees about its forward. Other views are upright.
    pub roll_degrees: f32,
    /// The camera key selected while piloting, drawn with its targets (M6 T16b).
    pub shot: Option<ShotMarks>,
}

/// A camera key as the pilot sees it (M6 T16b), drawn by the stage's debug draws as T9a's marks are: its eye, its
/// frustum out to where it looks (at the frame's aspect, turned by its roll), its look-at, and the handles of its
/// targets, or a focus on a role's head where that head is, which the role carries and no handle drags.
#[derive(Clone, Debug, PartialEq)]
pub struct ShotMarks {
    pub key: CameraKey,
    /// The frame's width over its height.
    pub aspect: f32,
    /// The arrows of its look-at and of its focus's point, as the pilot's camera sees them.
    pub arrows: Vec<Gizmo>,
    /// Its focus's distance, as a ball along its view, this large.
    pub distance: Option<(Vec3, f32)>,
    /// Where its focus on a role aims.
    pub role_head: Option<Vec3>,
}

impl ShotMarks {
    /// The marks of `key` as `camera` sees them, in a frame of `aspect`, its focus on a role aiming at `role_head`.
    #[must_use]
    pub fn of(key: CameraKey, camera: &ViewCamera, aspect: f32, role_head: Option<Vec3>) -> Self {
        Self::from_eye(key, camera.eye(), aspect, role_head)
    }

    fn from_eye(key: CameraKey, pilot: Vec3, aspect: f32, role_head: Option<Vec3>) -> Self {
        let (eye, look_at) = (Vec3::from(key.eye), Vec3::from(key.look_at));
        let forward = (look_at - eye).normalize_or(Vec3::NEG_Z);
        let mut arrows = vec![Gizmo::arrows_from(look_at, pilot)];
        let (mut distance, mut head) = (None, None);
        match key.focus.as_ref().map(|focus| &focus.on) {
            Some(FocusOn::Point(point)) => arrows.push(Gizmo::arrows_from(Vec3::from(*point), pilot)),
            Some(FocusOn::Distance(far)) => {
                let ball = eye + forward * *far;
                distance = Some((ball, Gizmo::length_from(ball, pilot) * 0.08));
            }
            Some(FocusOn::Role(_)) => head = role_head,
            None => {}
        }
        Self { key, aspect, arrows, distance, role_head: head }
    }

    /// Where its frustum meets the plane of its look-at, as the key's own camera frames it: bottom left, bottom right,
    /// top right, top left. The turn is the sequencer's [`sapphire_sequencer::looking`], which the camera the key
    /// cuts to is turned by, so a rolled key's corners are the ones its shot shows.
    #[must_use]
    pub fn corners(&self) -> [Vec3; 4] {
        let (eye, look_at) = (Vec3::from(self.key.eye), Vec3::from(self.key.look_at));
        let reach = eye.distance(look_at).max(0.1);
        let rotation = sapphire_sequencer::looking(eye, look_at, self.key.roll_degrees);
        let (right, up) = (rotation * Vec3::NEG_X, rotation * Vec3::Y);
        let high = reach * (self.key.fov_degrees.to_radians() * 0.5).tan();
        let wide = high * self.aspect;
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(x, y)| look_at + right * (x * wide) + up * (y * high))
    }

    /// Draws them, for the frame, over everything.
    pub fn draw(&self) {
        use sapphire_core::debug_draw::{self as dd, Color, Style};
        let style = Style::new(Color::WHITE).on_top();
        let (eye, look_at) = (Vec3::from(self.key.eye), Vec3::from(self.key.look_at));
        let reach = eye.distance(look_at).max(0.1);
        let corners = self.corners();
        for (at, corner) in corners.iter().enumerate() {
            dd::line(eye, *corner, style);
            dd::line(*corner, corners[(at + 1) % 4], style);
        }
        dd::line(eye, look_at, style);
        dd::sphere(eye, reach * 0.02, style);
        for arrows in &self.arrows {
            arrows.draw();
        }
        if let Some((ball, radius)) = self.distance {
            dd::sphere(ball, radius, Style::new(Color::CYAN).on_top());
        }
        if let Some(head) = self.role_head {
            dd::sphere(head, 0.12, Style::new(Color::YELLOW).on_top());
        }
    }
}

impl SceneShow for ViewShow {
    fn declare_pipelines(&self, inventory: &mut PipelineInventory) {
        self.fight.declare_pipelines(inventory);
        inventory.ui |= self.screen.is_some();
        inventory.insets |= self.screen.as_ref().is_some_and(ScreenStack::holds_insets);
    }

    fn step(&mut self, scene: &mut Scene, laps: &mut FrameLaps) {
        let Some(controls) = &mut self.controls else {
            self.fight.step(scene, laps);
            return;
        };
        if self.fight.starts_holding_input() {
            controls.let_go();
        }
        let mut stopwatch = Stopwatch::start();
        let mut bindings = controls.source(self.camera_yaw);
        read_bindings(self.fight.combat.as_mut(), &mut bindings, PLAYER);
        laps.simulation += stopwatch.lap();
        self.fight.follow_step(scene, laps);
    }

    fn end_steps(&mut self, scene: &mut Scene, dt: f32) {
        self.fight.end_steps(scene, dt);
    }

    fn tier_changed(
        &mut self,
        scene: &mut Scene,
        tier: TierId,
        streaming: sapphire_stage::scene::StreamSettings,
    ) {
        self.fight.tier_changed(scene, tier, streaming);
    }

    fn follow_content(&mut self, scene: &mut Scene, content: &mut Content, changes: ContentChanges) {
        self.fight.follow_content(scene, content, changes);
    }

    fn place_props(&mut self, alpha: f32, zone: Option<AssetId>, props: &mut Placing<'_>) -> bool {
        self.fight.place_props(alpha, zone, props)
    }

    fn list(&mut self, scene: &mut Scene, list: &mut List, content: &Content, alpha: f32) {
        self.fight.list(scene, list, content, alpha);
    }

    fn pose(&mut self, scene: &mut Scene, listed: &mut Posing, content: &Content, alpha: f32) {
        self.fight.pose(scene, listed, content, alpha);
    }

    fn posed(&mut self, scene: &mut Scene, frame: &Finished) {
        self.fight.posed(scene, frame);
    }

    fn present(&mut self, scene: &mut Scene, alpha: f32, aspect: Option<f32>) {
        self.fight.present(scene, alpha, aspect);
        if let Some(view) = &self.outside {
            let mut camera = scene.camera_mut();
            let eye = view.eye();
            camera.set_pose(eye, sapphire_sequencer::looking(eye, view.focus, self.roll_degrees), view.fov_y);
            camera.set_shake(Vec3::ZERO, Vec3::ZERO);
        }
        self.view = aspect
            .map(|aspect| Frustum::of(ViewCamera::of(&scene.camera().camera_data(aspect)).view_projection()));
    }

    fn write_effects(&mut self, frame: &mut VfxFrame, alpha: f32) {
        self.fight.write_effects(frame, alpha);
    }

    fn filter_effects(&mut self, frame: &mut VfxFrame) {
        self.fight.filter_effects(frame);
    }

    fn camera_motion(&self) -> f32 {
        self.fight.camera_motion()
    }

    fn begin_interface(&mut self, pages: UiPageState) {
        if let Some(screen) = &mut self.screen {
            screen.follow_pages(pages);
        }
    }

    fn draw_interface(&mut self, size: (u32, u32), list: &mut UiDrawList) {
        if let Some(screen) = &mut self.screen {
            screen.draw(size, list);
        }
    }

    fn inset_shots(&self, visit: &mut dyn FnMut(sapphire_stage::InsetShot<'_>)) {
        if let Some(screen) = &self.screen {
            screen.inset_shots(visit);
        }
    }

    fn draw_debug(&mut self, scene: &Scene) {
        self.drawn = draw_zone(
            self.marks.as_ref(),
            self.gizmo.as_ref(),
            self.brush.as_ref(),
            &self.overlay,
            self.view.as_ref(),
        );
        if let Some(shot) = &self.shot {
            shot.draw();
        }
        self.fight.draw_debug(scene);
    }
}

/// The gizmo, then the brush's disc (M6 T13b), then what the last cook refused, then a zone's marks, those
/// selected first (M6 T9a), then its colliders and its navmesh (M6 T11): in that order because debug draw keeps
/// [`THREAD_BUFFER`](sapphire_core::debug_draw::THREAD_BUFFER) calls a thread a frame and drops the rest, so a zone
/// with more marks than that loses the last of those not selected, never the gizmo or what it moves; and the
/// colliders and navmesh draw only in the room the rest leave, whole colliders and polygons, counting what didn't
/// fit. The thread's ring is empty when this starts: the stage's extract took the last frame's.
///
/// With a `view`, only the marks, colliders, polygons and refusals some of which it shows are drawn (M6 T12), and
/// [`OverlayDrawn::marks`] counts the marks it drew.
pub fn draw_zone(
    marks: Option<&ZoneMarks>,
    gizmo: Option<&Gizmo>,
    brush: Option<&Disc>,
    overlay: &ZoneOverlay,
    view: Option<&Frustum>,
) -> OverlayDrawn {
    let mut drawn = OverlayDrawn::default();
    if !sapphire_core::debug_draw::enabled() {
        return drawn;
    }
    let mut used = 0;
    if let Some(gizmo) = gizmo {
        gizmo.draw();
        used += gizmo.calls();
    }
    if let Some(brush) = brush {
        brush.draw();
        used += brush.calls();
    }
    used += overlay.draw_refusals(&mut drawn, view);
    if let Some(marks) = marks {
        drawn.marks = marks.objects.draw(&marks.selected, view);
        used += drawn.marks;
    }
    overlay.draw_rest(used, &mut drawn, view);
    drawn
}

/// A stage on `gpu` with `host`'s content, and the game's fight stood on it, with everything it can draw built and
/// its textures [whole](Stage::capture_textures).
pub fn stand(host: &Host, gpu: &Arc<GpuContext>) -> Result<Stage<ViewShow>, AppInitError> {
    // Read first, so a missing cook says how to make one here rather than in `Content::new`.
    let documents = FightDocuments::read(host.content())
        .map_err(|error| AppInitError::msg(format!("{error} (cook it with `cargo xtask content`)")))?;
    let moves = documents.live();
    stand_fight(host, gpu, &the_fight(), documents, moves).map(with_whole_textures)
}

/// `stage` with every texture brought whole before each frame draws, as a capture's are ([`Stage::capture_textures`],
/// M5 M4), rather than streaming in a level at a time as the game's do: a still view settles for
/// [`SETTLING_FRAMES`], and a level that came partway through, on a frame that depends on when the asset server's
/// reads finish, would leave temporal AA's history at a different point each time. A run streams them as the
/// game does.
fn with_whole_textures(mut stage: Stage<ViewShow>) -> Stage<ViewShow> {
    stage.capture_textures = CaptureTextures::Whole;
    stage
}

/// [`stand`] with `option`'s fight on `documents` and `moves`, as a run plays it: set up as the game's own is,
/// before its first tick, from a snapshot's moves over the game's documents rather than the build's.
pub fn stand_fight(
    host: &Host,
    gpu: &Arc<GpuContext>,
    option: &CombatOption,
    documents: FightDocuments,
    moves: LiveMoves,
) -> Result<Stage<ViewShow>, AppInitError> {
    let desc = fight_stage(StageDesc::new(host, gpu, VIEWPORT_FORMAT, as_a_capture()));
    let mut content = Content::new(host, desc.character, desc.sky)?;
    let mut show = ViewShow::default();
    show.fight.documents = documents;
    let combat = show.fight.prepare_stock_fight_on(option, moves, &mut content)?;
    let mut stage = Stage::new_with_content(Arc::clone(gpu), desc, content)?.with_show(show);
    let Stage { show, scene, content, renderer, gpu, quality, .. } = &mut stage;
    show.fight.stand_prepared(combat, scene, content, renderer, gpu, quality.active().id)?;
    scene.prewarm(&**show, renderer);
    prewarm_marks(renderer);
    Ok(stage)
}

/// A stage on `gpu` with `host`'s content and the fight of `scenario`, a scenario that stands in a zone, stood in
/// its zone as the game stands it (M6 T16b): [`Fight::stand_prepared`] on a run of the scenario from its start, so
/// [`game_combat::fight::FightShow::stand_in_zone`] stands the zone, its cells, its crowd and the fighters at its
/// spawners, and its timelines are held, all from the cook, with everything it can draw built and its textures
/// [whole](Stage::capture_textures). Nobody plays it: a cutscene holds it, as it holds the game's.
pub fn stand_zone_fight(
    host: &Host,
    gpu: &Arc<GpuContext>,
    scenario: &str,
) -> Result<Stage<ViewShow>, AppInitError> {
    let documents = FightDocuments::read(host.content())
        .map_err(|error| AppInitError::msg(format!("{error} (cook it with `cargo xtask content`)")))?;
    let option = CombatOption::Run {
        scenario: scenario.to_owned(),
        start: RunStart::default(),
        script: None,
        keep: None,
    };
    let desc = fight_stage(StageDesc::new(host, gpu, VIEWPORT_FORMAT, as_a_capture()));
    let mut content = Content::new(host, desc.character, desc.sky)?;
    let mut show = ViewShow::default();
    show.fight.documents = documents;
    let combat = show.fight.prepare_stock_combat(&option, &mut content)?;
    let mut stage = Stage::new_with_content(Arc::clone(gpu), desc, content)?.with_show(show);
    let Stage { show, scene, content, renderer, gpu, quality, .. } = &mut stage;
    show.fight.stand_prepared(combat, scene, content, renderer, gpu, quality.active().id)?;
    scene.prewarm(&**show, renderer);
    prewarm_marks(renderer);
    Ok(with_whole_textures(stage))
}

/// The debug lines a pilot's marks draw through ([`ShotMarks`], M6 T16b), built here rather than on the frame the
/// first one shows.
fn prewarm_marks(renderer: &mut Renderer) {
    renderer.prewarm(&PipelineInventory { debug_draw: true, ..PipelineInventory::default() });
}

/// A stage on `gpu` with `host`'s content and no fight, for a zone to be laid out on, with what the character draws
/// through built: [`Scene::lay_out_zone`] builds what the zone's pack does. Its textures are
/// [whole](Stage::capture_textures).
pub fn stand_zone_stage(host: &Host, gpu: &Arc<GpuContext>) -> Result<Stage<ViewShow>, AppInitError> {
    let desc = StageDesc::new(host, gpu, VIEWPORT_FORMAT, as_a_capture());
    let content = Content::new(host, desc.character, desc.sky)?;
    let mut stage = Stage::new_with_content(Arc::clone(gpu), desc, content)?.with_show(ViewShow::default());
    let Stage { show, scene, renderer, .. } = &mut stage;
    scene.prewarm(&**show, renderer);
    // The gizmo is debug lines, whose pass is built here rather than on the frame the first one shows.
    renderer.prewarm(&PipelineInventory { debug_draw: true, ..PipelineInventory::default() });
    sapphire_core::debug_draw::set_enabled(true);
    // A zone's grass (M6 W14c) is placed whole before the frame that shows it, whatever the jobs pool's timing, as a
    // capture's is.
    stage.content.set_grass_waits(true);
    Ok(with_whole_textures(stage))
}

/// The quality a pane's stage stands at: the device's tier with nothing turned down but eye adaptation (M6 V4) and
/// glare (M6 V15), which a capture keeps off, so a pane shows what a capture does. The weather pane's preview turns
/// adaptation on ([`crate::look::LookView::adaptation`]).
fn as_a_capture() -> QualitySettings {
    QualitySettings { adaptation: Switch::Off, glare: Switch::Off, ..QualitySettings::default() }
}

/// A stage on `gpu` with `host`'s content and no fight, for a screen to draw over, with the interface's pipeline
/// and an inset's resolve built: a screen stands on a flat color, so what's behind it shows only in an inset. It
/// draws as the game's screens' goldens capture them (`desktop-high`, 4× MSAA, no shadows, occlusion or fog, the
/// plain sky and post), so an inset's character is theirs too, with its textures [whole](Stage::capture_textures) as
/// theirs are.
pub fn stand_screen_stage(host: &Host, gpu: &Arc<GpuContext>) -> Result<Stage<ViewShow>, AppInitError> {
    let quality = QualitySettings {
        tier: Some(TierId::DesktopHigh),
        shadows: Switch::Off,
        ambient_occlusion: OcclusionSetting::Off,
        ..as_a_capture()
    };
    let mut desc = StageDesc::new(host, gpu, VIEWPORT_FORMAT, quality);
    let msaa = if desc.settings.msaa == Msaa::Off { Msaa::X4 } else { desc.settings.msaa };
    desc.settings =
        RenderSettings { msaa, temporal: false, post_variants: PostVariants::NONE, ..desc.settings };
    let content = Content::new(host, desc.character, desc.sky)?;
    let mut stage = Stage::new_with_content(Arc::clone(gpu), desc, content)?.with_show(ViewShow::default());
    let Stage { show, scene, renderer, .. } = &mut stage;
    scene.set_plain_sky(true);
    scene.set_fog(false);
    scene.set_plain_post(true);
    scene.prewarm(&**show, renderer);
    renderer.prewarm(&PipelineInventory { ui: true, insets: true, ..PipelineInventory::default() });
    Ok(with_whole_textures(stage))
}

/// The screens for `shown`, from the cook's screen of its ID, showing what its document reads now over the flat
/// color the game's screens' goldens stand behind them: as the sandbox shows the game's screens (`--ui-plain`), on a
/// clock standing well past anything a screen does as it opens.
pub fn screen_stack(stage: &mut Stage<ViewShow>, shown: &ScreenShown<'_>) -> Result<ScreenStack, String> {
    let Stage { content, renderer, gpu, .. } = stage;
    let assets = content
        .load_screens(&[shown.id], renderer, gpu)
        .map_err(|error| format!("{error}: a screen shows once it's cooked (`cargo xtask content`)"))?;
    let setup = StackSetup { locale: shown.language.to_owned(), pseudo: false, scale: 1.0 };
    let mut stack = ScreenStack::new(assets.tables, assets.fonts, Atlas::paint(), setup)?;
    let start = Timestamp::from_nanos(0);
    let cooked = assets.documents.first().ok_or("the cook has no such screen")?;
    stack.push(cooked, model_of(shown.values), start, Vec::new())?;
    stack.push_plain_under(start)?;
    stack.replace_document(shown.document, shown.model)?;
    stack.set_now(Timestamp::from_nanos(SCREEN_CLOCK_NANOS));
    Ok(stack)
}

/// Where a screen's clock stands: what the sandbox's does with no `--ui-time`.
const SCREEN_CLOCK_NANOS: u64 = 60_000_000_000;

/// What a viewport shows of a zone being edited.
#[derive(Clone)]
pub struct ZoneShown<'a> {
    /// The zone's ID, which names its shapes' meshes.
    pub id: AssetId,
    /// The zone source's file stem, which names its pack.
    pub stem: &'a str,
    /// As it last read.
    pub document: &'a ZoneDocument,
    /// Its document's revision while that's all of it (M6 T12): a revision laid out is laid out again only when a
    /// cook lands. `None` with a layer open, when it's laid out again whenever what it lays out isn't the same.
    pub revision: Option<u64>,
    pub gizmo: Option<Gizmo>,
    /// The brush's disc under the pointer, while the brush is up (M6 T13b).
    pub brush: Option<Disc>,
    /// Its objects' marks (M6 T9a).
    pub marks: Option<ZoneMarks>,
    /// What the zone pane's toggles have on over them (M6 T11).
    pub overlay: ZoneOverlay,
    /// Its terrain's tiles the editor holds open (M6 W14c), laid on the stage's terrain as they change, so a stroke
    /// shows as it goes, as a push shows on a game's.
    pub tiles: Vec<OpenTile<'a>>,
    /// Whether the brush's stroke is under way (M6 W14c): its tiles are laid as they change, and the zone is laid
    /// out again once it ends.
    pub stroking: bool,
}

/// A zone's objects as the viewport marks them, through the stage's debug draws (M6 T9a): made once a revision of
/// the document, so two are the same marks when they hold the same objects and the same are selected.
#[derive(Clone, Debug)]
pub struct ZoneMarks {
    pub objects: Arc<ZoneObjects>,
    /// Which are selected, by their places among `objects`, sorted.
    pub selected: Vec<usize>,
}

impl PartialEq for ZoneMarks {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.objects, &other.objects) && self.selected == other.selected
    }
}

impl ZoneShown<'_> {
    /// Each placement, as its shape's mesh at the rest of its transform.
    #[must_use]
    pub fn laid_out(&self) -> Vec<LaidOut> {
        let shape = |placement: &sapphire_zone::Placement| LaidOut {
            mesh: self.id.sub_asset(&placement.shape_name()),
            transform: placement.shape_transform(),
        };
        self.document.placements.iter().map(shape).collect()
    }
}

/// What a viewport plays of a timeline being edited.
#[derive(Clone)]
pub struct TimelineShown {
    /// Its document.
    pub id: AssetId,
    /// As its document last cooked.
    pub timeline: Arc<Timeline>,
    /// The playhead, in frames of [`crate::app::RATE`].
    pub frame: u32,
    /// The scenario whose fight it plays in, in that fight's zone (M6 T16b): the first of the build's scenarios that
    /// stand in a zone and list it, or the one picked of those. `None` plays it on the fight of the town's square.
    pub fight: Option<&'static str>,
    /// While piloting (M6 T16b), the camera key the pilot starts from and whose roll it keeps: the key on the
    /// playhead's frame, or the one the camera lane holds there ([`crate::sequence::pilot_start`]). `None` gives the
    /// view back to the timeline's camera.
    pub pilot: Option<CameraKey>,
    /// While piloting, the camera key selected, by its place: drawn with its targets.
    pub key: Option<(usize, CameraKey)>,
}

/// Plays `timeline` on `stage`'s fight from its start, as the game plays it: what a frame at a playhead plays on
/// from with [`play_frames`].
pub fn play_timeline(stage: &mut Stage<ViewShow>, timeline: Arc<Timeline>) {
    stage.show.outside = None;
    stage.show.roll_degrees = 0.0;
    stage.show.shot = None;
    stage.show.fight.show.play_timeline(timeline, Origin::default());
}

/// `frames` of [`crate::app::RATE`] of what `stage` plays, framed for a target of `size`, with nothing drawn: what
/// a game's frames do between two a capture keeps. Each is [`Stage::skip_frame`]'s, with the target's aspect.
pub fn play_frames(stage: &mut Stage<ViewShow>, frames: u32, size: (u32, u32)) {
    play_frames_to(stage, frames, None, size);
}

/// [`play_frames`], adjusting the last step when the pilot switches so the playhead lands on
/// `seconds` (M6 T16b). Repeated steps of 1/60 can round differently from a key's frame divided by 60.
pub fn play_frames_to(stage: &mut Stage<ViewShow>, frames: u32, seconds: Option<f32>, size: (u32, u32)) {
    let step = 1.0 / crate::app::RATE;
    let Stage { show, scene, content, renderer, gpu, .. } = stage;
    let show = &mut **show;
    for left in (0..frames).rev() {
        let playhead = show.fight.show.timeline_player().map(sapphire_sequencer::TimelinePlayer::playhead);
        let dt = match (seconds, playhead) {
            // The difference of two floats within a factor of two of each other is exact, so the sum lands on it.
            (Some(seconds), Some(playhead)) if left == 0 => (seconds - playhead).max(0.0),
            _ => step,
        };
        show.fight.show.drive_camera(dt, Vec2::ZERO, 0.0);
        content.update(renderer, gpu);
        scene.follow_content(content, show);
        scene.animate(content, 1.0, show);
        let packet = scene.frame_packet(1.0, Some(size), show);
        renderer.prepare(gpu, packet);
        scene.end_frame();
    }
}

/// The part of a viewport a pass of the interface sees, with no GPU behind it.
#[derive(Debug, Default)]
pub struct ViewportPane {
    /// The pixels the last pass that showed the pane asked for.
    wanted: Option<(u32, u32)>,
    /// Where that pass put them.
    rect: Option<egui::Rect>,
    /// The layer the pane drew on this pass, if any (M6 T10).
    drawn_this_pass: Option<egui::LayerId>,
    /// What egui knows the frame by, once there is one.
    texture: Option<egui::TextureId>,
    /// Why there's nothing to show, or what's wrong with what is.
    note: Option<String>,
    /// More frames are coming, so egui should run again.
    settling: bool,
    /// How far the view's been dragged and scrolled since the engine last asked, in points.
    dragged: egui::Vec2,
    scrolled: f32,
    /// A double click: back to the game's camera.
    back_to_game: bool,
    /// A person asked for another try at what failed.
    try_again: bool,
    /// The button's been pressed, and the editor hasn't taken its snapshot yet.
    asked_to_play: bool,
    /// A run for the engine half's next frame.
    play: Option<PlayRequest>,
    /// A run's going on.
    playing: bool,
    /// What the run is, for a person.
    status: Option<String>,
    /// The button's been pressed.
    stop: bool,
    /// The camera the last frame drew with.
    camera: Option<ViewCamera>,
    /// The frame's size, when it's a screen's rather than the pane's.
    fixed: Option<(u32, u32)>,
    /// What the look-dev stage is doing that a person waits on: a tier building, or what the last one cost.
    look_status: Option<String>,
    /// A tier the look-dev stage couldn't build, and the tier that draws on, for the picker to go back to.
    look_refused: Option<(TierId, TierId)>,
    /// What the graph-posed character's graph did as of the last pass drawn, for the graph pane (M6 T17b): taken
    /// from the stage each pass it draws, with nothing allocated, from the player [`GraphSource`] names.
    graph: sapphire_anim::GraphSnapshot,
    /// Where `graph` came from in the last pass, or why nothing is live.
    graph_source: GraphSource,
    /// What the renderer drew of the effect the look-dev stage shows, on its last frame drawn (M6 T14).
    effect_counts: Option<VfxRenderStats>,
    /// Eye adaptation's reading of the look-dev stage, read back from its last frames drawn (M6 V4): none on a tier
    /// without it.
    adaptation: Option<AdaptationStats>,
    /// How the look-dev stage stands for eye adaptation (M6 V4), while one does: what says whether a reading is still
    /// to come.
    eye: Option<EyeStood>,
    /// What the last frame of a zone drew of its overlay (M6 T11).
    overlay_drawn: Option<OverlayDrawn>,
    /// The pilot's view over a timeline, as the last frame drew it (M6 T16b).
    pilot: Option<OutsideView>,
}

/// What the look-dev stage last drew for eye adaptation's reading (M6 V4).
#[derive(Clone, Debug, Default)]
struct EyeStood {
    /// The view and look its last frame drew, at the tier that drew it, none since a change it has yet to draw.
    drew: Option<(LookView, Arc<TownLook>)>,
    /// Whether its tier runs the pass, as its last frame drawn said.
    runs: Option<bool>,
}

/// Where the viewport's live graph state came from in its last pass, or why there's none (M6 T17b).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GraphSource {
    /// The viewport drew no stage in the last pass: it's behind a tab, closed or standing one.
    #[default]
    NotDrawn,
    /// The viewport drew in the last pass but stood no fight: it shows the look-dev stage, has no cook, waits on
    /// one, or failed to stand.
    NoStage,
    /// Its stage has no character playing a graph.
    NoCharacter,
    /// The character's presentation player ([`Scene::graph_snapshot`](sapphire_stage::scene::Scene::graph_snapshot)).
    Presentation,
    /// The fixed step's history, for a fighter it poses, whose presentation player plays nothing (M6 A9):
    /// [`Fight::fixed_graph_snapshot`](game_combat::fight::Fight::fixed_graph_snapshot).
    FixedStep,
    /// A fighter the fixed step poses, before its first step.
    FixedNotStepped,
}

impl GraphSource {
    /// Whether the snapshot is live.
    #[must_use]
    pub const fn is_live(self) -> bool {
        matches!(self, Self::Presentation | Self::FixedStep)
    }
}

const RELOAD_FAILED: &str = "The preview kept the previous version of ";

/// Whether `at` is on `response`'s widget with no window, menu or popup over it there. egui's `contains_pointer` says so
/// a few points inside such a window's edge too, and of where the pointer is now rather than where it was pressed.
pub(crate) fn uncovered(response: &egui::Response, at: egui::Pos2) -> bool {
    response.interact_rect.contains(at)
        && response.ctx.layer_id_at(at).is_none_or(|layer| layer == response.layer_id)
}

impl ViewportPane {
    /// The pilot needs the frame's motion before sizing its key's marks.
    fn take_motion(&mut self) -> Option<(Vec2, f32)> {
        let dragged = std::mem::take(&mut self.dragged);
        let scrolled = std::mem::take(&mut self.scrolled);
        (dragged != egui::Vec2::ZERO || scrolled != 0.0)
            .then_some((Vec2::new(dragged.x, dragged.y), scrolled))
    }

    /// An accepted cook can fail later, when the server decodes or uploads
    /// a replacement. Keep one diagnostic and discard the completed batch.
    fn take_reloads(&mut self, changes: Vec<AssetChange>) {
        for change in changes {
            if let AssetChange::ReloadFailed { id, kind, error } = change {
                self.note = Some(format!("{RELOAD_FAILED}{kind} {id}. {error}"));
                break;
            }
        }
    }

    /// What the viewport's graph-posed character's graph did as of the last frame drawn, if one played a graph.
    #[must_use]
    pub fn graph_snapshot(&self) -> Option<&sapphire_anim::GraphSnapshot> {
        self.graph_source.is_live().then_some(&self.graph)
    }

    /// Where the snapshot came from in the last pass, or why there's none.
    #[must_use]
    pub const fn graph_source(&self) -> GraphSource {
        self.graph_source
    }

    /// The pane, with `pointer` taking the pointer first, given the camera the last frame drew with and where the
    /// frame shows. When it says it took it, the view doesn't turn.
    pub(crate) fn ui(
        &mut self,
        ui: &mut egui::Ui,
        pointer: impl FnOnce(&egui::Response, Option<&ViewCamera>, egui::Rect) -> bool,
    ) {
        ui.horizontal(|ui| {
            if self.playing {
                if ui.button("Stop playing").clicked() {
                    self.stop_playing();
                }
                // Anything with the keyboard would take the fight's keys.
                ui.ctx().memory_mut(egui::Memory::stop_text_input);
            } else {
                self.asked_to_play |=
                    ui.add_enabled(self.texture.is_some(), egui::Button::new("Play in viewport")).clicked();
            }
            if let Some(status) = &self.status {
                ui.label(status);
            }
            if let Some(status) = &self.look_status {
                ui.label(status);
            }
        });
        let (rect, size) = on_pixels(ui.available_rect_before_wrap(), ui.pixels_per_point());
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Viewport"));
        self.rect = Some(rect);
        self.drawn_this_pass = Some(response.layer_id);
        self.wanted = (size.0 > 0 && size.1 > 0).then_some(size);
        let taken = self.texture.is_some() && pointer(&response, self.camera.as_ref(), rect);
        if response.dragged() && !taken {
            self.dragged += response.drag_delta();
        }
        if response.hovered() {
            self.scrolled += ui.input(|input| input.smooth_scroll_delta.y);
        }
        self.back_to_game |= response.double_clicked() && !taken;
        if let Some(texture) = self.texture {
            let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            let shown = self.fixed.map_or(rect, |size| fit(rect, size));
            if shown != rect {
                ui.painter().rect_filled(rect, 0.0, egui::Color32::from_gray(24));
            }
            ui.painter().image(texture, shown, whole, egui::Color32::WHITE);
            if let Some(note) = &self.note {
                ui.painter().text(
                    rect.left_top() + egui::vec2(6.0, 6.0),
                    egui::Align2::LEFT_TOP,
                    note,
                    egui::FontId::proportional(12.0),
                    egui::Color32::YELLOW,
                );
            }
        } else {
            let why = self.note.as_deref().unwrap_or("The viewport draws when a window has a GPU");
            crate::preview::empty(ui.painter(), rect, why);
            self.try_again |= response.clicked();
        }
        if self.settling {
            ui.ctx().request_repaint();
        }
    }

    pub(crate) fn take_asked_to_play(&mut self) -> bool {
        std::mem::take(&mut self.asked_to_play)
    }

    pub(crate) fn ask(&mut self, request: PlayRequest) {
        self.play = Some(request);
        self.note = None;
    }

    pub(crate) fn refuse(&mut self, why: String) {
        self.note = Some(why);
    }

    /// The run asked for and not started yet.
    #[must_use]
    pub fn asked_for(&self) -> Option<&PlayRequest> {
        self.play.as_ref()
    }

    /// Whether a run's going on.
    #[must_use]
    pub const fn is_playing(&self) -> bool {
        self.playing
    }

    /// Cancels an unstarted run and ends any active one at the next frame.
    pub fn stop_playing(&mut self) {
        self.asked_to_play = false;
        self.play = None;
        self.stop = true;
    }

    /// Where the last pass put the frame, on whole pixels.
    #[must_use]
    pub fn rect(&self) -> Option<egui::Rect> {
        self.rect
    }

    /// Starts a pass: the pane hasn't drawn in it yet (M6 T10).
    pub fn begin_pass(&mut self) {
        self.drawn_this_pass = None;
    }

    /// Whether the pane drew in this pass, so its rect and camera are what's on the screen, rather than a pane
    /// behind a tab or closed (M6 T10).
    #[must_use]
    pub fn drawn_this_pass(&self) -> bool {
        self.drawn_this_pass.is_some()
    }

    /// A covered viewport cannot receive a prefab that was dropped on a floating window.
    pub(crate) fn drop_target(&self, ctx: &egui::Context, at: egui::Pos2) -> Option<egui::Rect> {
        let layer = self.drawn_this_pass?;
        self.rect.filter(|rect| rect.contains(at) && ctx.layer_id_at(at).is_none_or(|top| top == layer))
    }

    /// Why there's nothing to show, or what's wrong with what is.
    #[must_use]
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// What the last frame of a zone drew of what's on over it, and what didn't fit (M6 T11): none before a zone's
    /// frame. A look preview may leave this last zone reading in place. Closing the viewport or
    /// losing the device discards it.
    #[must_use]
    pub const fn overlay_drawn(&self) -> Option<OverlayDrawn> {
        self.overlay_drawn
    }

    /// Where the last frame's image shows in the pane, once the pane has been laid out: all of it, or a screen's
    /// fixed size centred and as large as fits.
    #[must_use]
    pub fn frame_rect(&self) -> Option<egui::Rect> {
        let rect = self.rect?;
        Some(self.fixed.map_or(rect, |size| fit(rect, size)))
    }

    /// The camera the last frame drew with, if there's been one.
    #[must_use]
    pub const fn camera(&self) -> Option<&ViewCamera> {
        self.camera.as_ref()
    }

    /// The pilot's view over the timeline, as the last frame drew it, while piloting (M6 T16b): what "Camera key
    /// from view" keys.
    #[must_use]
    pub const fn pilot(&self) -> Option<OutsideView> {
        self.pilot
    }

    /// Whether more frames are coming with nothing more changing.
    #[must_use]
    pub const fn is_settling(&self) -> bool {
        self.settling
    }

    /// What the look-dev stage is doing that a person waits on, or what the last tier change cost.
    #[must_use]
    pub fn look_status(&self) -> Option<&str> {
        self.look_status.as_deref()
    }

    /// A tier the look-dev stage couldn't build since this was last asked, and the tier that draws on instead.
    pub fn take_look_refused(&mut self) -> Option<(TierId, TierId)> {
        self.look_refused.take()
    }

    /// What the renderer drew of the effect the look-dev stage shows, on its last frame (M6 T14): the sprites,
    /// meshes and decals, the simulation's particles and drops, and the pixels the sprites and trails shade, as the
    /// bench counts them (M6 B5's [`VfxRenderStats::pixels`]). Zone frames may leave this last
    /// look preview reading in place. Closing the viewport or losing the device discards it.
    #[must_use]
    pub const fn effect_counts(&self) -> Option<VfxRenderStats> {
        self.effect_counts
    }

    /// Eye adaptation's reading of the look-dev stage (M6 V4), read back a few frames late: the scene's exposed
    /// log-mean, the offset the eye settles at and the offset its last frame drew. `None` on a tier without it
    /// (Mobile-Low) or before a frame is read back.
    #[must_use]
    pub const fn adaptation(&self) -> Option<AdaptationStats> {
        self.adaptation
    }

    /// Whether eye adaptation's reading of the look-dev stage (M6 V4) is still to come for `view` over `look`, with its
    /// preview on: no stage stands, its last frame didn't draw them, or it did and none of a frame since has been read
    /// back while its tier runs the pass or hasn't drawn to say. On a tier without it (Mobile-Low) none comes.
    #[must_use]
    pub fn adaptation_to_come(&self, view: &LookView, look: &Arc<TownLook>) -> bool {
        view.adaptation
            && self.eye.as_ref().is_none_or(|eye| {
                let drew = eye.drew.as_ref().is_some_and(|(drew, drawn)| {
                    drew == view && (Arc::ptr_eq(drawn, look) || **drawn == **look)
                });
                !drew || (self.adaptation.is_none() && eye.runs != Some(false))
            })
    }

    /// The GPU's gone, and egui's textures with it.
    pub fn forget_gpu(&mut self) {
        self.texture = None;
        self.settling = false;
        self.play = None;
        self.playing = false;
        self.stop = false;
        self.status = None;
        self.camera = None;
        self.pilot = None;
        self.overlay_drawn = None;
        self.effect_counts = None;
        self.adaptation = None;
        self.eye = None;
        self.look_status = None;
        self.graph_source = GraphSource::NoStage;
        self.note = Some("The GPU went away: the viewport comes back with the next one".to_owned());
    }
}

/// What a viewport's engine half takes from the editor, each frame: [`crate::Editor::viewport_frame`].
pub struct ViewportFrame<'a> {
    pub pane: &'a mut ViewportPane,
    /// Whether there's a pane at all, rather than one a tab away.
    pub open: bool,
    /// The cook's folder, if the editor's found one.
    pub content: Option<&'a Path>,
    /// The cook generation for previews. A change means the packs should be read again, even if
    /// another process published them.
    pub cooked: u64,
    /// The document of moves it has open, by file name, as it last compiled.
    pub moves: Option<(&'a str, &'a MoveSet)>,
    /// The zone being edited, if the current document is one: it's what shows, rather than the fight.
    pub zone: Option<ZoneShown<'a>>,
    /// The cell the foliage pane shows, if the current document is a foliage document the cook placed (M6
    /// G2c).
    pub foliage: Option<&'a FoliagePreview>,
    /// Why the current foliage document's cell isn't drawn, if it's one with no preview (no cook yet, a cell
    /// without a set): the pane says so over the fight it stands instead.
    pub foliage_why: Option<String>,
    /// What the viewport shows of the foliage pane's cell (M6 G2c): the renderer's preview of the field, for
    /// the cell's stage alone.
    pub field_view: FieldPreview,
    /// The timeline being edited, if the current document is one that cooks: the fight plays it.
    pub timeline: Option<TimelineShown>,
    /// The screen being edited, if the current document is one with a model that reads.
    pub screen: Option<ScreenShown<'a>>,
    /// The look-dev stage's view and look, if the current document is a day or a light rig library that reads.
    pub look: Option<LookShown>,
    /// The time of the pass, in seconds.
    pub now: f64,
}

/// A run going on, on the stage that's up.
struct Run {
    driver: FixedStepDriver,
    snapshot: Snapshot,
    /// When the last frame was, on the pass's clock.
    last: Option<f64>,
    /// How far this frame is between steps.
    alpha: f32,
}

/// A viewport's engine half: everything on the device, made when it's first shown and dropped with the device
/// or the pane. It takes the device each frame from what owns it, which draws egui on it too.
#[derive(Default)]
pub struct StageView {
    stage: Option<Stage<ViewShow>>,
    target: Option<ViewportTarget>,
    texture: Option<egui::TextureId>,
    /// The moves the fight stands on, as the document last compiled.
    moves: Option<(String, MoveSet)>,
    /// Frames left to draw of the last change.
    settling: u32,
    /// How many have been drawn.
    frames: u64,
    /// What it was stood from couldn't be, and no one's asked it to try again.
    failed: Option<Preview>,
    run: Option<Run>,
    /// The stage stood is a zone's, with no fight.
    zoned: bool,
    /// The zone laid out on it, as it was laid out.
    zone: Option<(AssetId, Option<u64>, Vec<LaidOut>)>,
    /// The revision of each of its terrain's open tiles laid on the stage's terrain since the zone was laid out, by
    /// cell (M6 W14c), and whether a stroke under way laid any.
    tiles_laid: BTreeMap<[i32; 2], u64>,
    stroked: bool,
    /// Its layout was taken down (a cook landing, a stroke's end): the next frame lays it out again, whatever it
    /// placed.
    taken_down: bool,
    /// Its last layout failed: no tile is laid until one is laid out, so the pane keeps saying why.
    layout_failed: bool,
    /// The stage stood is a foliage document's cell's (M6 G2c).
    fielded: bool,
    /// The foliage document, cell and cook it draws the plants of: no cook once the stage has taken another, for the
    /// cell to be laid out again.
    field: Option<(AssetId, CellCoord, Option<u64>)>,
    /// What it shows of the plants (M6 G2c): a new one stands the stage again.
    field_view: FieldPreview,
    /// The timeline the stage plays, and the frame it's played to.
    sequenced: Option<(Arc<Timeline>, u32)>,
    /// The stage stood is a screen's, with no fight.
    screened: bool,
    /// The screen drawn over it, as it was shown.
    screen: Option<ScreenState>,
    /// The stage's character stands in an inset, for a screen that has one.
    showcase: bool,
    /// The cook generation the stage has taken. It reads the packs again when this changes.
    cooked: u64,
    /// How many stages it has stood.
    stands: u64,
    /// How long each stand took, from its read of the cook to the stage stood (M6 T12).
    stand_times: crate::timing::Samples,
    /// The look-dev stage, when the look pane's is what shows.
    look: Option<LookState>,
    /// The zone's scenario whose fight the stage stands, for a timeline it lists (M6 T16b); `None` for the square's.
    fought: Option<&'static str>,
    /// The pilot's view over the timeline, and that timeline's document: kept over a fresh stage while piloting goes
    /// on over it, and started again from another's key when another's shown (M6 T16b).
    pilot: Option<(AssetId, OutsideView)>,
    /// The stage's frames since it last stood have had the pilot's view: when piloting stops, it stands again, so the
    /// frame the timeline's camera shows is a capture's.
    piloted: bool,
    /// The renderer's debug view its last frames drew (`r.debug_view`, M6 H7): a new one is a change to settle.
    debug_view: DebugView,
    /// How a run's stage brings its textures in from its first frame: streamed, as the game's, unless a test asked
    /// otherwise ([`Self::set_run_textures`]).
    run_textures: CaptureTextures,
}

/// What a screen on the stage shows.
#[derive(Debug, PartialEq)]
struct ScreenState {
    id: AssetId,
    language: String,
    /// The document it last took or refused, and the model file it read that against: `None` once a cook lands,
    /// which it's taken again over.
    taken: Option<(UiDocument, UiModel)>,
    values: Vec<(String, StandIn)>,
    /// A cook has landed since its strings and fonts were read, which nothing keeps loaded for a remount to swap.
    stale: bool,
}

impl StageView {
    /// The stage, if one's been stood.
    pub fn stage(&mut self) -> Option<&mut Stage<ViewShow>> {
        self.stage.as_mut()
    }

    /// The look-dev stage, if the look pane's is what shows.
    pub fn look_stage(&mut self) -> Option<&mut Stage> {
        self.look.as_mut().map(|look| &mut look.stage)
    }

    /// The texture its frames are in.
    #[must_use]
    pub fn frame(&self) -> Option<&wgpu::Texture> {
        self.target.as_ref().map(|target| &target.texture)
    }

    /// What the run going on started from.
    #[must_use]
    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.run.as_ref().map(|run| &run.snapshot)
    }

    /// How the stage of each run started from now on brings its textures in, from its first frame:
    /// [`CaptureTextures::Stream`] (the default), as the game's do, or [`CaptureTextures::Whole`] for a test that
    /// holds a run's frame to a capture's. A streamed first frame draws the levels whose reads and raises have
    /// finished by then, which the asset server's threads decide, and the frame's histories keep a trace of it for
    /// as long as a run goes on: on a run of 151 frames, a streamed first frame against a whole one left 4,879
    /// pixels up to 29 codes apart on the last (M6 line 51). Closing the pane sets it back to the default.
    pub fn set_run_textures(&mut self, textures: CaptureTextures) {
        self.run_textures = textures;
    }

    /// A platform event, which the bindings of a run take: only the keyboard's and a pad's, since a mouse over the
    /// editor is the editor's. A window that loses focus pauses it, as the game does.
    pub fn handle_event(&mut self, event: &Event) {
        let Some(controls) = self.controls() else { return };
        match event {
            Event::Key(_) | Event::Gamepad { .. } => controls.handle_event(event),
            Event::Window { event: WindowEvent::FocusLost, .. } => controls.set_paused(true),
            _ => {}
        }
    }

    /// Where the bindings stand at `now`, on the clock of events. Call it once a frame, before [`Self::draw`].
    pub fn read_input(&mut self, now: Timestamp) {
        if let Some(controls) = self.controls() {
            controls.update(now);
        }
    }

    fn controls(&mut self) -> Option<&mut CombatControls> {
        self.run.as_ref()?;
        self.stage.as_mut()?.show.controls.as_mut()
    }

    /// How many frames the stage has drawn.
    #[must_use]
    pub const fn frames(&self) -> u64 {
        self.frames
    }

    /// How many stages it has stood: a fight's stands again when a cook lands, and a zone's takes the cook.
    #[must_use]
    pub const fn stands(&self) -> u64 {
        self.stands
    }

    /// How long its stands took (M6 T12): [`crate::timing::STAND_MS`].
    #[must_use]
    pub const fn stand_times(&self) -> &crate::timing::Samples {
        &self.stand_times
    }

    /// The viewport's share of a frame, after egui's pass and before it paints. Takes what the pass asked for,
    /// and draws if anything's changed.
    pub fn draw(
        &mut self,
        gpu: &Arc<GpuContext>,
        painter: &mut egui_wgpu::Renderer,
        frame: ViewportFrame<'_>,
    ) {
        let ViewportFrame {
            pane,
            open,
            content,
            cooked,
            moves,
            zone,
            foliage,
            foliage_why,
            field_view,
            timeline,
            screen,
            look,
            now,
        } = frame;
        pane.pilot = None;
        // Live only from a pass that draws a stage with a graph character (M6 T17b): a pane behind a tab, closed
        // or standing has no live graph state, whatever it last read.
        pane.graph_source = GraphSource::NotDrawn;
        if !open {
            self.close(painter, pane);
            return;
        }
        let leaving = self.controls().is_some_and(|controls| controls.wants_to_leave());
        if std::mem::take(&mut pane.stop) || leaving {
            self.end_run(pane);
        }
        let refused = pane.play.take().and_then(|request| self.start_run(gpu, content, request, pane).err());
        let Some(wanted) = pane.wanted.take() else {
            // A run behind another tab holds the keys, with its Stop out of reach.
            self.end_run(pane);
            pane.settling = false;
            return;
        };
        pane.look_status = None;
        // The debug view is the process's cvar, set by a command, the cvar pane or the link: a stage reads it each
        // frame, so a new one is drawn as a change is.
        let debug_view = sapphire_render::debug_view::DEBUG_VIEW.get();
        if debug_view != self.debug_view {
            self.debug_view = debug_view;
            self.settling = SETTLING_FRAMES;
        }
        // Drawn: until a stage is drawn, the pane shows the look-dev stage, has no cook, waits on one or failed.
        pane.graph_source = GraphSource::NoStage;
        if let Some(look) = look.filter(|_| self.run.is_none()) {
            // The look-dev stage is the only one up while it shows.
            self.stage = None;
            self.sequenced = None;
            self.zone = None;
            self.screen = None;
            self.draw_look(gpu, painter, pane, (content, cooked), look, wanted);
            return;
        }
        self.look = None;
        // A run has the pane's size; a screen, its aspect's.
        let screen = screen.filter(|_| self.run.is_none());
        let size = screen.map_or(wanted, |screen| screen.aspect.size());
        pane.fixed = screen.map(|screen| screen.aspect.size());
        let fight = timeline.as_ref().and_then(|timeline| timeline.fight);
        let stood = if screen.is_some() {
            Stood::Screen
        } else if zone.is_some() {
            Stood::Zone
        } else if foliage.is_some() {
            Stood::Field
        } else {
            fight.map_or(Stood::Fight, Stood::ZoneFight)
        };
        let changed = self.zoned != (stood == Stood::Zone)
            || self.fielded != (stood == Stood::Field)
            || self.screened != (stood == Stood::Screen)
            || self.sequenced.is_some() != timeline.is_some()
            || self.fought != fight
            // Another view of a foliage cell's plants stands it again, so it settles from nothing as a
            // capture does.
            || (stood == Stood::Field && self.field_view != field_view);
        self.field_view = field_view;
        if self.run.is_none() && self.stage.is_some() && changed {
            self.stage = None;
            self.sequenced = None;
        }
        // A run plays what it started on: its stage goes with it, and the next stands on the new cook.
        let mut taken = Ok(true);
        if self.run.is_none() && self.cooked != cooked {
            if self.stage.is_none() {
                // A stand that failed may have failed on what this cook made again: it tries again unasked.
                self.failed = None;
            } else if matches!(stood, Stood::Fight | Stood::ZoneFight(_)) {
                // A fight's simulation holds the old cook's bodies, which a remount would put new meshes under:
                // it stands again on the new cook, whose manifest `Content::new` reads.
                self.stage = None;
                self.sequenced = None;
            } else {
                taken = self.take_cook(content, pane);
            }
            // A cook that can't be read yet stays pending: until it's taken, edits show on the one the stage has.
            if taken == Ok(true) {
                self.cooked = cooked;
            }
        }
        if self.stage.is_none() {
            if !self.stood(gpu, content, stood, pane) {
                return;
            }
            self.cooked = cooked;
        }
        if self.run.is_none() {
            match (screen, zone, foliage, timeline) {
                (Some(screen), ..) => self.follow_screen(&screen, pane),
                (None, Some(zone), ..) => {
                    let (tiles, stroking) = (zone.tiles.clone(), zone.stroking);
                    self.lay_out_after_stroke(zone.id, &tiles, stroking);
                    self.follow_zone(zone, pane);
                    self.follow_tiles(&tiles, stroking, pane);
                }
                (None, None, Some(foliage), _) => self.follow_field(foliage, field_view, pane),
                (None, None, None, Some(timeline)) => {
                    self.follow_timeline(gpu, content, timeline, size, pane);
                }
                (None, None, None, None) => self.follow(moves, pane),
            }
            if let Some(why) = foliage_why.filter(|_| foliage.is_none()) {
                pane.note = Some(format!("The foliage pane's cell isn't drawn: {why}"));
            }
        }
        // The stage that stood in the run's place, and what it shows, cleared the note of their own.
        if let Some(why) = refused {
            pane.note = Some(why);
        }
        self.look(pane, size);
        self.advance_run(now);
        self.draw_at(gpu, painter, pane, size);
        match taken {
            Ok(true) => {}
            Ok(false) => pane.settling = true,
            // Tried again on the next UI pass, without spinning on a persistent filesystem error.
            Err(why) => pane.note = Some(why),
        }
        pane.overlay_drawn =
            (stood == Stood::Zone).then(|| self.stage.as_ref().map(|stage| stage.show.drawn)).flatten();
    }

    /// Stands a stage of its own for `request`, with what was up gone first: nothing of it goes on into the run.
    /// What keeps it from starting is noted on the pane, and returned to say again over the stage that stands next.
    fn start_run(
        &mut self,
        gpu: &Arc<GpuContext>,
        content: Option<&Path>,
        request: PlayRequest,
        pane: &mut ViewportPane,
    ) -> Result<(), String> {
        self.end_run(pane);
        self.stage = None;
        self.moves = None;
        self.zone = None;
        self.zoned = false;
        self.field = None;
        self.fielded = false;
        self.screened = false;
        self.screen = None;
        self.sequenced = None;
        self.fought = None;
        let Some(content) = content else {
            let why = "No cook to play: `cargo xtask content` makes one".to_owned();
            pane.note = Some(why.clone());
            return Err(why);
        };
        let PlayRequest { snapshot, script } = request;
        let option = CombatOption::Fight { script, party: false };
        let host = Host::with_content_at(content);
        let documents = snapshot.fight().clone();
        let started = controls_of(&documents).and_then(|controls| {
            let mut stage = stand_fight(&host, gpu, &option, documents, snapshot.moves().clone())
                .map_err(|error| error.to_string())?;
            stage.show.controls = Some(controls);
            Ok(stage)
        });
        match started {
            Ok(mut stage) => {
                stage.capture_textures = self.run_textures;
                self.stage = Some(stage);
                pane.note = None;
                pane.playing = true;
                pane.status = Some(if snapshot.not_played().is_empty() {
                    "Playing the documents as they were at Play. Edits wait for the next.".to_owned()
                } else {
                    format!(
                        "Playing, without edits to {}: only moves reach a run.",
                        snapshot.not_played().join(", ")
                    )
                });
                let driver = FixedStepDriver::new(FixedStepConfig::default());
                self.run = Some(Run { driver, snapshot, last: None, alpha: 1.0 });
                Ok(())
            }
            Err(why) => {
                let why = format!("Can't play: {why}");
                pane.note = Some(why.clone());
                Err(why)
            }
        }
    }

    /// Ends a run, if there's one, and the stage it had: the next frame stands the viewport again.
    fn end_run(&mut self, pane: &mut ViewportPane) {
        pane.playing = false;
        pane.status = None;
        if self.run.take().is_none() {
            return;
        }
        if let Some(mut stage) = self.stage.take()
            && let Err(error) = stage.show.fight.finish()
        {
            tracing::warn!(%error, "the run didn't end well");
        }
    }

    /// A frame of a run, as the game's: the bindings' steps, then the view's share on the real clock.
    fn advance_run(&mut self, now: f64) {
        let (Some(run), Some(stage)) = (&mut self.run, &mut self.stage) else { return };
        let since = now - run.last.replace(now).unwrap_or(now);
        let frame_time = Duration::from_secs_f64(since.max(0.0));
        let show = &mut stage.show;
        show.camera_yaw = show.fight.show.camera_heading(&stage.scene);
        let Some(controls) = &show.controls else { return };
        let steps = controls.advance(&mut run.driver, frame_time);
        for _ in 0..steps.count {
            stage.fixed_step();
        }
        let show = &mut stage.show;
        let Some(controls) = &show.controls else { return };
        let dt = frame_time.min(MAX_PRESENTATION_DT).as_secs_f32();
        let view_dt = if controls.is_paused() { 0.0 } else { dt };
        let (look, zoom) = (controls.look(), controls.camera_zoom());
        show.fight.show.drive_camera(view_dt, look, zoom);
        show.fight.show.end_cue_frame(&mut stage.scene, dt, view_dt, steps.alpha, &mut ());
        run.alpha = steps.alpha;
    }

    /// Keep a failed request quiet until Retry, a different preview, or a new cook. Hide the old
    /// frame while standing so a failure shows the clickable Retry prompt, not stale content.
    fn should_stand(&self, request: &Preview, pane: &mut ViewportPane) -> bool {
        pane.texture = None;
        pane.camera = None;
        pane.settling = false;
        std::mem::take(&mut pane.try_again) || self.failed.as_ref() != Some(request)
    }

    /// Makes the stage, a zone's if `zoned`, if that's not failed since a person last asked. Says whether there is
    /// one.
    fn stood(
        &mut self,
        gpu: &Arc<GpuContext>,
        content: Option<&Path>,
        what: Stood,
        pane: &mut ViewportPane,
    ) -> bool {
        let request = Preview::Stage(what);
        if !self.should_stand(&request, pane) {
            return false;
        }
        let Some(content) = content else {
            pane.note = Some("No cook to draw: `cargo xtask content` makes one".to_owned());
            return false;
        };
        let watch = Stopwatch::start();
        let host = Host::with_content_at(content);
        let stood = match what {
            Stood::Fight => stand(&host, gpu),
            Stood::ZoneFight(scenario) => stand_zone_fight(&host, gpu, scenario),
            Stood::Zone | Stood::Field => stand_zone_stage(&host, gpu),
            Stood::Screen => stand_screen_stage(&host, gpu),
        };
        match stood {
            Ok(stage) => {
                self.stage = Some(stage);
                self.stands += 1;
                self.stand_times.take(&watch);
                let ms = self.stand_times.last().map_or(0, |micros| micros / 1000);
                tracing::info!(editor.stand_ms = ms, "the viewport stood its stage");
                self.moves = None;
                self.zone = None;
                self.sequenced = None;
                self.screen = None;
                self.zoned = what == Stood::Zone;
                self.field = None;
                self.fielded = what == Stood::Field;
                self.screened = what == Stood::Screen;
                self.fought = match what {
                    Stood::ZoneFight(scenario) => Some(scenario),
                    _ => None,
                };
                self.piloted = false;
                self.showcase = false;
                self.failed = None;
                self.settling = SETTLING_FRAMES;
                pane.note = None;
                true
            }
            Err(error) => {
                tracing::warn!(%error, "the viewport has no stage");
                pane.note = Some(format!("{error}. Click to try again"));
                self.failed = Some(request);
                false
            }
        }
    }

    /// Takes a cook the editor ran into the stage, a zone's or a screen's (a fight's stands again): the new manifest
    /// and every mounted pack it names, read again under the cook's lock, shared as `cargo xtask content` reads a
    /// cook, so a cook that has started packing since isn't read half new. An unchanged pack's header says so and
    /// costs nothing more. New versions come in behind the handles the stage holds, as hot reload's do, and a zone's
    /// laid out again, so a placement whose shape the cook has just made draws. Says whether it looked: not while
    /// another cook holds the folder, and why if the lock can't be opened.
    fn take_cook(&mut self, content: Option<&Path>, pane: &mut ViewportPane) -> Result<bool, String> {
        let (Some(stage), Some(content)) = (&mut self.stage, content) else { return Ok(true) };
        let lock = match read_lock(content) {
            Ok(Some(lock)) => lock,
            Ok(None) => return Ok(false),
            Err(error) => return Err(format!("Cannot lock the new cook: {error}")),
        };
        if pane.note.as_deref().is_some_and(|note| note.starts_with("Cannot lock the new cook:")) {
            pane.note = None;
        }
        let release = std::fs::read(content.join(manifest::FILE_NAME))
            .map_err(|error| error.to_string())
            .and_then(|bytes| Manifest::read(&bytes).map_err(|error| error.to_string()));
        let release = match release {
            Ok(release) => release,
            Err(error) => {
                pane.note = Some(format!("The new cook's {} can't be read: {error}", manifest::FILE_NAME));
                return Ok(true);
            }
        };
        if pane.note.as_deref().is_some_and(|note| note.starts_with(RELOAD_FAILED)) {
            pane.note = None;
        }
        let taken = stage.content.take_cook(&release);
        drop(lock);
        for (pack, report) in &taken.remounted {
            tracing::debug!(pack, ?report, "the viewport took a cook");
        }
        // What didn't take stays said: the zone isn't laid out again over it.
        if let Some((pack, error)) = taken.refused.first() {
            let refused = format!("{pack} didn't take the new cook: {error}");
            tracing::warn!(%refused, "the viewport kept the cook it had");
            pane.note = Some(refused);
            self.settling = SETTLING_FRAMES;
            return Ok(true);
        }
        if let Some((_, revision, laid)) = &mut self.zone {
            stage.scene.close_layout();
            *revision = None;
            laid.clear();
            self.taken_down = true;
            // Laid out again, the zone's terrain is the new cook's: every open tile is laid on it again.
            self.tiles_laid.clear();
            self.stroked = false;
        }
        // A cell followed while the cook waited was laid out from the old one.
        if let Some((.., landed)) = &mut self.field {
            *landed = None;
        }
        if let Some(screen) = &mut self.screen {
            (screen.taken, screen.stale) = (None, true);
        }
        self.settling = SETTLING_FRAMES;
        Ok(true)
    }

    /// Starts the fight over on the document's moves, when they've changed.
    fn follow(&mut self, moves: Option<(&str, &MoveSet)>, pane: &mut ViewportPane) {
        let same = match (&self.moves, moves) {
            (None, None) => true,
            (Some((name, kept)), Some((open, set))) => name == open && kept == set,
            _ => false,
        };
        if same {
            return;
        }
        let Some(stage) = &mut self.stage else { return };
        let mut live = stage.show.fight.documents.live();
        if let Some((name, set)) = moves {
            live.remember(name, set.clone());
        }
        let Stage { show, scene, content, .. } = stage;
        let started = show.fight.start_on(&the_fight(), live, scene, content);
        pane.note = started.err();
        self.moves = moves.map(|(name, set)| (name.to_owned(), set.clone()));
        self.settling = SETTLING_FRAMES;
    }

    /// Lays the zone out again where it's changed, and puts the gizmo where it's asked for. A drag is one
    /// placement's new transform: one instance moved, with nothing loaded or built.
    fn follow_zone(&mut self, zone: ZoneShown<'_>, pane: &mut ViewportPane) {
        let Some(stage) = &mut self.stage else { return };
        if stage.show.gizmo != zone.gizmo {
            stage.show.gizmo = zone.gizmo.clone();
            self.settling = SETTLING_FRAMES;
        }
        if stage.show.brush != zone.brush {
            stage.show.brush = zone.brush.clone();
            self.settling = SETTLING_FRAMES;
        }
        if stage.show.marks != zone.marks {
            stage.show.marks = zone.marks.clone();
            self.settling = SETTLING_FRAMES;
        }
        if stage.show.overlay != zone.overlay {
            stage.show.overlay = zone.overlay.clone();
            self.settling = SETTLING_FRAMES;
        }
        let first = self.zone.as_ref().is_none_or(|(id, _, _)| *id != zone.id);
        if first {
            self.tiles_laid.clear();
            self.stroked = false;
        }
        // The revision laid out lays out the same, so a frame at rest lays out nothing (M6 T12).
        if !first
            && self
                .zone
                .as_ref()
                .is_some_and(|(_, revision, _)| zone.revision.is_some() && *revision == zone.revision)
        {
            return;
        }
        let laid = zone.laid_out();
        if !first
            && !self.taken_down
            && let Some((_, revision, _)) = self.zone.as_mut().filter(|(_, _, was)| *was == laid)
        {
            *revision = zone.revision;
            return;
        }
        let pack = sapphire_zone::pack_name(zone.stem);
        let Stage { scene, content, renderer, gpu, show, .. } = stage;
        let layout = scene.lay_out_whole_zone(content, &pack, &laid, renderer, gpu);
        self.layout_failed = layout.is_err();
        if self.layout_failed {
            // A failed mount preserves the previous layout for a retry. It belongs in this
            // pane only if we're still editing the same zone.
            if first && self.zone.is_some() {
                scene.close_whole_layout(content);
            }
            self.tiles_laid.clear();
            self.stroked = false;
        }
        match layout {
            Ok(layout) if layout.missing.is_empty() => pane.note = None,
            Ok(layout) if zone.document.has_split() => {
                pane.note = Some(format!(
                    "{} placements aren't drawn: a zone with a split placement has no shapes",
                    layout.missing.len()
                ));
            }
            Ok(layout) => {
                pane.note = Some(format!(
                    "{} placements aren't drawn: `cargo xtask content --cook editor` cooks their shapes",
                    layout.missing.len()
                ));
            }
            Err(error) => pane.note = Some(format!("The zone can't be laid out: {error}")),
        }
        if first {
            show.outside = Some(OutsideView::of_zone(zone.document));
        }
        self.zone = Some((zone.id, zone.revision, laid));
        self.taken_down = false;
        self.settling = SETTLING_FRAMES;
    }

    /// Takes the zone `zone`'s layout down for [`Self::follow_zone`] to lay out again from nothing, as a cook landing
    /// does, once its open tiles have changed with no stroke under way (a stroke's end, an undo, a script's stroke
    /// between two frames) on a layout they were laid on, or a stroke that laid them has ended (M6 W14c). Then
    /// [`Self::follow_tiles`] lays every open tile on the cook's terrain again before a frame draws, and the frames
    /// the pane settles on are a capture's of the zone's cook once the tiles are saved and cooked: a stroke's pushes
    /// keep the plants of the grass they place again a frame, as a game's do, which a layout from nothing never
    /// draws.
    fn lay_out_after_stroke(&mut self, zone: AssetId, tiles: &[OpenTile<'_>], stroking: bool) {
        let Some(stage) = &mut self.stage else { return };
        let Some((id, revision, laid)) = &mut self.zone else { return };
        // A failed layout has no tiles to tear down. Leave its revision in place until follow_zone
        // sees a new layout or the stage reloads its cook.
        if *id != zone || stroking || self.layout_failed {
            return;
        }
        // Each frame lays what's changed, so a tile changed now was laid on this layout, or opened since; a tile laid
        // and no longer open (its document closed, its edits discarded) leaves the cook's to draw.
        let changed = tiles.iter().any(|tile| self.tiles_laid.get(&tile.cell) != Some(&tile.revision))
            || self.tiles_laid.keys().any(|cell| tiles.iter().all(|tile| tile.cell != *cell));
        if !(self.stroked || changed) {
            return;
        }
        stage.scene.close_layout();
        *revision = None;
        laid.clear();
        self.taken_down = true;
        self.tiles_laid.clear();
        self.stroked = false;
    }

    /// Lays the zone's open terrain tiles on the stage's terrain where they've changed since it was given them (M6
    /// W14c, [`Content::lay_layout_terrain`]): a stroke's tiles reach the pane a frame at a time, as a push reaches a
    /// game's, its grass placed again on them. A refusal is said in the pane, and laid again only once the tiles
    /// change.
    fn follow_tiles(&mut self, tiles: &[OpenTile<'_>], stroking: bool, pane: &mut ViewportPane) {
        let Some(stage) = &mut self.stage else { return };
        if self.layout_failed {
            return;
        }
        let changed: Vec<([i32; 2], &[u8])> = (tiles.iter())
            .filter(|tile| self.tiles_laid.get(&tile.cell) != Some(&tile.revision))
            .map(|tile| (tile.cell, tile.bytes))
            .collect();
        if changed.is_empty() {
            return;
        }
        self.tiles_laid.extend(tiles.iter().map(|tile| (tile.cell, tile.revision)));
        self.stroked |= stroking;
        let Stage { content, renderer, .. } = stage;
        if let Err(error) = content.lay_layout_terrain(&changed, renderer) {
            pane.note = Some(format!("The zone's terrain as edited isn't drawn: {error}"));
        }
        self.settling = SETTLING_FRAMES;
    }

    /// Draws the foliage pane's cell (M6 G2c): the zone's own meshes there laid out, and the cook's set of it
    /// in the foliage field, each again only when the document, the cell or the cook moves. The view starts
    /// over the cell's plants when the document or the cell is another; a new cook of the same keeps it.
    fn follow_field(&mut self, preview: &FoliagePreview, view: FieldPreview, pane: &mut ViewportPane) {
        let Some(stage) = &mut self.stage else { return };
        // What the pane shows of the plants, set every pass: a stage of its own, so nothing else sees it.
        stage.renderer.set_field_preview(Some(view));
        let key = (preview.foliage, preview.cell, Some(preview.landed));
        if self.field == Some(key) {
            return;
        }
        let moved =
            self.field.is_none_or(|(foliage, cell, _)| foliage != preview.foliage || cell != preview.cell);
        let Stage { scene, content, renderer, gpu, show, .. } = stage;
        let set = ScatterSet::read(&preview.set).map_err(|error| error.to_string());
        let drawn = scene
            .lay_out_zone(content, &preview.pack, &preview.laid, renderer, gpu)
            .map_err(|error| error.to_string())
            .and_then(|layout| {
                let coord = [preview.cell.x, preview.cell.z];
                content
                    .preview_zone_field(preview.foliage, &[(coord, set?, &preview.grass)], renderer, gpu)
                    .map_err(|error| error.to_string())?;
                Ok(layout)
            });
        pane.note = match drawn {
            Ok(layout) if layout.missing.is_empty() => preview.bare.clone(),
            Ok(layout) => Some(format!("{} of the cell's meshes aren't in the cook", layout.missing.len())),
            Err(error) => Some(format!("The cell's plants can't be drawn: {error}")),
        };
        if moved {
            let read = ScatterSet::read(&preview.set).ok();
            show.outside = Some(OutsideView::of_cell(read, &preview.grass, preview.cell, preview.cell_size));
        }
        self.field = Some(key);
        self.settling = SETTLING_FRAMES;
    }

    /// Plays the timeline to the playhead: on from where it was, or from its start on a fresh stage when the
    /// playhead's gone back, the timeline's another, as an edit makes it, or piloting has started or stopped. Played
    /// again as piloting starts or stops, its last frame lands on the playhead's exact time, so the shot the stage
    /// shows is the key the camera lane holds there, even at a cut key's own frame. While piloting, the view is the
    /// pilot's from there on, starting from the key [`TimelineShown::pilot`] names, and again from another
    /// timeline's when another's shown.
    fn follow_timeline(
        &mut self,
        gpu: &Arc<GpuContext>,
        content: Option<&Path>,
        shown: TimelineShown,
        size: (u32, u32),
        pane: &mut ViewportPane,
    ) {
        let TimelineShown { id, timeline, frame, fight, pilot, key } = shown;
        let turned = pilot.is_some() != self.piloted;
        let on = self.sequenced.as_ref().is_some_and(|(was, at)| Arc::ptr_eq(was, &timeline) && *at <= frame)
            && !turned;
        if !on {
            if self.sequenced.is_some() || self.piloted {
                self.stage = None;
                if !self.stood(gpu, content, fight.map_or(Stood::Fight, Stood::ZoneFight), pane) {
                    return;
                }
            }
            let Some(stage) = &mut self.stage else { return };
            play_timeline(stage, Arc::clone(&timeline));
            self.sequenced = Some((timeline, 0));
            self.settling = SETTLING_FRAMES;
        }
        let (Some(stage), Some((_, at))) = (&mut self.stage, &mut self.sequenced) else { return };
        if *at < frame {
            let exact = turned.then(|| crate::sequence::seconds_of(frame));
            play_frames_to(stage, frame - *at, exact, size);
            *at = frame;
            self.settling = SETTLING_FRAMES;
        }
        let Some(held) = pilot else {
            self.pilot = None;
            return;
        };
        let aspect = size.0 as f32 / size.1 as f32;
        // From the key the pilot starts at, this timeline's: its eye, its look-at and its field of view.
        let mut view = match self.pilot {
            Some((piloted, view)) if piloted == id => view,
            _ => OutsideView::of_key(&held),
        };
        if let Some((drag, scroll)) = pane.take_motion() {
            view.moved(drag, scroll);
        }
        self.pilot = Some((id, view));
        let roll = held.roll_degrees;
        let show = &mut stage.show;
        let marks = key.map(|(_, key)| {
            let role = key.focus.as_ref().and_then(|focus| match &focus.on {
                FocusOn::Role(role) => show.fight.show.role_head(role),
                _ => None,
            });
            ShotMarks::from_eye(key, view.eye(), aspect, role)
        });
        if marks.is_some() {
            sapphire_core::debug_draw::set_enabled(true);
        }
        if show.outside != Some(view) || show.roll_degrees != roll || show.shot != marks {
            (show.outside, show.roll_degrees, show.shot) = (Some(view), roll, marks);
            self.settling = SETTLING_FRAMES;
        }
        self.piloted = true;
    }

    /// Shows `shown` over the stage: loaded from the cook when it's a new screen or language or a cook has landed, and
    /// as its document and values read now when they've changed. What doesn't show says why, and what showed stays.
    fn follow_screen(&mut self, shown: &ScreenShown<'_>, pane: &mut ViewportPane) {
        let Some(stage) = &mut self.stage else { return };
        let new =
            self.screen.as_ref().is_none_or(|state| state.id != shown.id || state.language != shown.language);
        if new {
            match screen_stack(stage, shown) {
                Ok(stack) => stage.show.screen = Some(stack),
                Err(why) => {
                    pane.note = Some(why);
                    stage.show.screen = None;
                    self.screen = None;
                    return;
                }
            }
            pane.note = None;
            self.screen = Some(ScreenState {
                id: shown.id,
                language: shown.language.to_owned(),
                taken: Some((shown.document.clone(), shown.model.clone())),
                values: shown.values.to_vec(),
                stale: false,
            });
            self.settling = SETTLING_FRAMES;
            self.stand_showcase();
            return;
        }
        let Some(state) = &mut self.screen else { return };
        // A path the model file didn't have may be there now, with the document as it was.
        let same =
            |(document, model): &(UiDocument, UiModel)| document == shown.document && model == shown.model;
        if !state.taken.as_ref().is_some_and(same) {
            let fresh = state.stale.then(|| screen_stack(stage, shown)).transpose();
            pane.note = match fresh {
                Ok(Some(stack)) => {
                    stage.show.screen = Some(stack);
                    state.stale = false;
                    None
                }
                // Over the strings it has, which are a cook behind if the new one's can't be read.
                kept => {
                    let stack = stage.show.screen.as_mut();
                    let refused =
                        stack.and_then(|stack| stack.replace_document(shown.document, shown.model).err());
                    kept.err().or(refused)
                }
            };
            state.taken = Some((shown.document.clone(), shown.model.clone()));
            self.settling = SETTLING_FRAMES;
        }
        let Some(stack) = &mut stage.show.screen else { return };
        if state.values != shown.values {
            stack.set_model(model_of(shown.values));
            state.values = shown.values.to_vec();
            self.settling = SETTLING_FRAMES;
        }
        self.stand_showcase();
    }

    /// Stands the character for the screen's insets, once a stage: a screen opened with one, or edited to have one.
    fn stand_showcase(&mut self) {
        let Some(stage) = &mut self.stage else { return };
        if !self.showcase && stage.show.screen.as_ref().is_some_and(ScreenStack::holds_insets) {
            let character = stage.scene.character();
            stage.scene.spawn_showcase(character, 0);
            self.showcase = true;
        }
    }

    /// Takes what a person did to the view.
    fn look(&mut self, pane: &mut ViewportPane, (width, height): (u32, u32)) {
        let Some(stage) = &mut self.stage else { return };
        let motion = pane.take_motion();
        let back = std::mem::take(&mut pane.back_to_game);
        // A timeline's pilot already consumed its motion before sizing the shot marks.
        if self.sequenced.is_some() || self.screened {
            return;
        }
        if back && !self.zoned {
            stage.show.outside = None;
            self.settling = SETTLING_FRAMES;
        }
        let Some((dragged, scrolled)) = motion else { return };
        let aspect = width as f32 / height as f32;
        let outside = match stage.show.outside {
            Some(view) => view,
            None => OutsideView::of(&stage.scene.camera().camera_data(aspect)),
        };
        let outside = stage.show.outside.insert(outside);
        outside.moved(dragged, scrolled);
        self.settling = SETTLING_FRAMES;
    }

    fn draw_at(
        &mut self,
        gpu: &Arc<GpuContext>,
        painter: &mut egui_wgpu::Renderer,
        pane: &mut ViewportPane,
        size: (u32, u32),
    ) {
        let Some(stage) = &mut self.stage else { return };
        if size_target(&mut self.target, &mut self.texture, gpu, painter, size) {
            self.settling = SETTLING_FRAMES;
        }
        let playing = self.run.as_ref().map(|run| run.alpha);
        if (self.settling > 0 || playing.is_some())
            && let Some(target) = &self.target
        {
            self.settling = self.settling.saturating_sub(1);
            self.frames += 1;
            // With no run playing the stage steps no tick, so its clock stands through a drag, a settle or the
            // timeline's scrub: a still preview, whose lens flares (M6 V10b) settle at once on what each frame draws
            // rather than holding the first frame's visibility. Eye adaptation is off in this pane.
            if playing.is_none() {
                stage.renderer.settle_eye();
            }
            let drawn = stage.render(&target.render_view, playing.unwrap_or(1.0), |_, _| {});
            pane.take_reloads(stage.content.take_changes());
            if let Err(error) = drawn {
                pane.note = Some(error.to_string());
                self.settling = 0;
            } else if playing.is_none() && self.settling == 0 && stage.content.stats().reloading > 0 {
                // A replacement may still be in flight when the still
                // preview would otherwise stop updating its content.
                self.settling = 1;
            }
            stage.scene.end_frame();
            let aspect = size.0 as f32 / size.1 as f32;
            pane.camera = Some(ViewCamera::of(&stage.scene.camera().camera_data(aspect)));
        }
        pane.pilot = self.pilot.filter(|_| self.sequenced.is_some()).map(|(_, view)| view);
        // A fighter the fixed step poses has a presentation player that plays nothing (M6 A9): its state is the
        // fixed history's.
        let fight = &stage.show.fight;
        pane.graph_source = match stage.scene.graph_character() {
            None => GraphSource::NoCharacter,
            Some(character) if fight.show.posed_by_fixed_step(character) => {
                if fight.fixed_graph_snapshot(character, &mut pane.graph) {
                    GraphSource::FixedStep
                } else {
                    GraphSource::FixedNotStepped
                }
            }
            Some(_) if stage.scene.graph_snapshot(&mut pane.graph) => GraphSource::Presentation,
            Some(_) => GraphSource::NoCharacter,
        };
        // A pass that laid out no image has this from the next, which `settling` asks for.
        pane.texture = self.texture;
        pane.settling = self.settling > 0 || playing.is_some();
    }

    /// The look-dev stage's share of a frame (M6 T15a): stood at the shot, handed the look and the hour, at the tier
    /// asked for once it's built, and drawn while it settles.
    fn draw_look(
        &mut self,
        gpu: &Arc<GpuContext>,
        painter: &mut egui_wgpu::Renderer,
        pane: &mut ViewportPane,
        (content, cooked): (Option<&Path>, u64),
        shown: LookShown,
        size: (u32, u32),
    ) {
        pane.fixed = None;
        pane.camera = None;
        // The view is the shot's: nothing turns it.
        (pane.dragged, pane.scrolled, pane.back_to_game) = (egui::Vec2::ZERO, 0.0, false);
        let LookShown { view, look, note, effect, character } = shown;
        // A cook landed under the town, or another shot or character: it stands again.
        let moved = |state: &LookState| {
            state.shot != view.shot || state.character != character || state.adaptation != view.adaptation
        };
        if self.cooked != cooked || self.look.as_ref().is_some_and(moved) {
            self.look = None;
            self.failed = None;
            self.cooked = cooked;
        }
        let stood = self.look.is_none();
        if stood {
            // A reading of the stage this one stands for says nothing of it, nor of none, if it fails.
            pane.adaptation = None;
            pane.eye = None;
            if !self.stand_look(gpu, content, (&view, character), &look, effect.clone(), pane) {
                return;
            }
            pane.eye = Some(EyeStood::default());
        }
        let Some(state) = &mut self.look else { return };
        let new_look = !Arc::ptr_eq(&state.look, &look) && state.look != look;
        if new_look || state.hour.to_bits() != view.hour.to_bits() {
            let shown = lookdev::show(&mut state.stage.scene, TownLook::clone(&look), view.hour);
            pane.note = shown.err().map(|why| format!("The look-dev town can't take it: {why}"));
            // What the new look draws that the old didn't (a day gone wet) builds off the frame before one draws.
            let declared = state.stage.scene.declared_pipelines(&*state.stage.show);
            state.warming = Some(state.stage.renderer.warm(&declared));
            state.hour = view.hour;
            state.changed = true;
            self.settling = SETTLING_FRAMES;
            state.eye.moved(&state.stage.renderer, pane);
        }
        state.look = look;
        let stage = &mut state.stage;
        if let Some(request) = state.warming {
            stage.renderer.take_in_warm_up();
            if !stage.renderer.owns_warm_up(request) {
                // Asked of a renderer a tier change has replaced since: ask the one it has.
                state.warming = Some(stage.renderer.warm(&stage.scene.declared_pipelines(&*stage.show)));
            } else if stage.renderer.is_warm(request) {
                state.warming = None;
            }
        }
        let active = stage.quality.active().id;
        if view.tier == active {
            // Picked back before the build landed: it goes, and quality stays with the tier that draws.
            if state.tier.take().is_some() {
                let settings = stage.quality.settings();
                stage.quality.set_settings(QualitySettings { tier: Some(active), ..settings });
                stage.prepare_tier_change();
            }
            state.refused = None;
        } else if state.refused != Some(view.tier)
            && state.tier.as_ref().is_none_or(|(asked, _)| *asked != view.tier)
        {
            let settings = stage.quality.settings();
            stage.quality.set_settings(QualitySettings { tier: Some(view.tier), ..settings });
            state.tier = Some((view.tier, Stopwatch::start()));
            state.refused = None;
            // A restart building at the old tier gives way to the new tier's renderer, which is one too.
            state.restart = None;
        }
        let mut landed = false;
        if let Some((asked, since)) = &state.tier {
            let asked = *asked;
            stage.prepare_tier_change();
            if stage.take_tier_change() == Some(asked) {
                landed = true;
                stage.scene.set_world_tier(asked);
                state.said = Some(format!(
                    "{} built off the frame in {:.1} s and shows from its first frame",
                    asked.name(),
                    since.elapsed().as_secs_f32()
                ));
                state.tier = None;
                state.changed = false;
                self.settling = SETTLING_FRAMES;
                state.eye.moved(&stage.renderer, pane);
            } else if !stage.tier_change_coming() {
                // Its renderer can't be built: quality stays with the tier that draws, and the picker goes back.
                let settings = stage.quality.settings();
                stage.quality.set_settings(QualitySettings { tier: Some(active), ..settings });
                state.tier = None;
                state.refused = Some(asked);
                state.said =
                    Some(format!("{} can't be built here: {} draws on", asked.name(), active.name()));
                pane.look_refused = Some((asked, active));
                // Wanting none, the stage forgets the failure: a person picking it again asks for it again.
                stage.prepare_tier_change();
            } else {
                pane.look_status = Some(format!(
                    "Building {} off the frame ({:.1} s): {} draws until it's in",
                    asked.name(),
                    since.elapsed().as_secs_f32(),
                    active.name()
                ));
            }
        }
        // Another effect, time or place, or the budget of the tier that draws from this frame on, a tier taken just
        // now included: the stage shows it, and what it draws that the last didn't builds off the frame before one
        // draws it. A tier taken this frame starts its history with it, so that's no change of its own.
        let budget = sapphire_stage::vfx::budget(stage.quality.active().id);
        if state.effect != effect || state.budget != budget {
            let before = stage.scene.declared_pipelines(&*stage.show);
            match stage.scene.preview_effect(
                effect.clone(),
                stage.quality.active().id,
                &mut stage.content,
                &mut stage.renderer,
                &stage.gpu,
            ) {
                Err(why) => pane.note = Some(format!("{CANT_PLAY}{why}")),
                // One it plays clears what the last refused said, and leaves a note of the town's.
                Ok(()) if pane.note.as_deref().is_some_and(|note| note.starts_with(CANT_PLAY)) => {
                    pane.note = None
                }
                Ok(()) => {}
            }
            let declared = stage.scene.declared_pipelines(&*stage.show);
            if declared != before {
                state.warming = Some(stage.renderer.warm(&declared));
            }
            state.budget = budget;
            state.changed |= !landed;
            self.settling = SETTLING_FRAMES;
            state.eye.moved(&stage.renderer, pane);
        }
        // Kept even when it's equal, so the next frame's compare is the pointer's: a library read again at a new
        // revision with the same value is the same effect, compared field by field once.
        state.effect = effect;
        // Held still for a settle since a change, with all it draws built: the frame history starts again, as a
        // capture's does.
        if state.changed && state.tier.is_none() && state.warming.is_none() && self.settling == 0 {
            let ready = state.restart.as_mut().map(|(build, _)| build.is_ready());
            match ready {
                None => match stage.renderer.build_tier(&stage.gpu, *stage.renderer.settings()) {
                    Ok(build) => state.restart = Some((build, stage.gpu.errors())),
                    Err(error) => {
                        tracing::warn!(%error, "the look-dev stage's history can't start again: it stands again");
                        self.look = None;
                        pane.settling = true;
                        return;
                    }
                },
                // A warm-up under way would refuse it, and taking it gives it up: it waits.
                Some(true) if !stage.renderer.is_warming() => {
                    let (build, errors_at_build) = state.restart.take().expect("building");
                    // What it built may be what the device refused, as a tier change's (`Stage::take_tier_change`):
                    // the live renderer stays, and the bar says so.
                    let errors = stage.gpu.errors().saturating_sub(errors_at_build);
                    let taken = if errors > 0 {
                        Err(format!("the device reported {errors} errors as it built"))
                    } else {
                        match stage.renderer.take_tier(build, stage.content.zone_probe_grid()) {
                            Ok(()) => Ok(true),
                            // Built before pipelines the stage has built since: it builds again.
                            Err(TierRefused::Stale | TierRefused::Warming | TierRefused::NotReady) => {
                                Ok(false)
                            }
                            Err(TierRefused::Failed(error)) => Err(error.to_string()),
                            Err(refused @ TierRefused::Terrain(_)) => Err(refused.to_string()),
                        }
                    };
                    match taken {
                        Ok(true) => {
                            state.changed = false;
                            self.settling = SETTLING_FRAMES;
                            state.eye.moved(&stage.renderer, pane);
                        }
                        Ok(false) => {}
                        Err(why) => {
                            tracing::warn!(%why, "the look-dev stage's history can't start again");
                            state.said = Some(format!(
                                "The view's history can't start again here ({why}): it rests on the frames it has"
                            ));
                            state.changed = false;
                            // A frame more, so eye adaptation's reading of the frames it rests on lands (M6 V4).
                            self.settling = self.settling.max(1);
                        }
                    }
                }
                Some(_) => {}
            }
        }
        let sized = self.target.is_some();
        if size_target(&mut self.target, &mut self.texture, gpu, painter, size) {
            self.settling = SETTLING_FRAMES;
            // A new size is a change: its frames rest on a capture's at that size once its history starts again.
            if let Some(state) = &mut self.look
                && sized
                && !stood
            {
                state.changed = true;
                state.eye.moved(&state.stage.renderer, pane);
            }
        }
        let Some(state) = &mut self.look else { return };
        if self.settling > 0
            && state.warming.is_none()
            && let Some(target) = &self.target
        {
            self.settling -= 1;
            self.frames += 1;
            // A still preview's clock never moves, so the eye (M6 V4) and the lens flares' eased visibility (M6 V10b)
            // would never step: they settle at once, each frame, at what the frame wants. The flares draw on every
            // tier, with eye adaptation's preview or without.
            state.stage.renderer.settle_eye();
            let drawn = state.stage.render(&target.render_view, 1.0, |_, _| {});
            if let Err(error) = &drawn {
                pane.note = Some(error.to_string());
                self.settling = 0;
            }
            state.stage.scene.end_frame();
            pane.effect_counts = state.effect.is_some().then(|| state.stage.renderer.stats().vfx);
            let stats = state.stage.renderer.stats();
            let (runs, reading) = (stats.post.adaptation, stats.adaptation);
            // A renderer counting afresh (a tier taken, the history started again) prepared each of its frames since.
            if reading.prepared < state.eye.read_after {
                state.eye.read_after = 0;
            }
            // Until the history starts again after a change, the frame blends the frames before it: temporal AA's
            // resolve, which the eye reads on the desktop tiers, isn't yet what a capture starting there draws.
            let read = runs && !state.changed && reading.frame > state.eye.read_after;
            pane.adaptation = read.then_some(reading);
            if let Some(eye) = &mut pane.eye {
                // The tier that drew, which isn't the view's while the one it asks for builds.
                let tier = state.stage.quality.active().id;
                eye.drew = Some((LookView { tier, ..view }, Arc::clone(&state.look)));
                eye.runs = Some(runs);
            }
            // The reading lands a few frames late, more on a slow device: the stage settles on for it, a while. A
            // change still to start the history again settles once more when it does.
            if drawn.is_ok()
                && self.settling == 0
                && runs
                && !read
                && !state.changed
                && state.eye.waited < SETTLING_FRAMES
            {
                state.eye.waited += 1;
                self.settling = 1;
            }
        }
        if state.tier.is_none() {
            pane.look_status = note.or_else(|| state.said.clone());
        }
        pane.texture = self.texture;
        pane.settling = self.settling > 0 || state.changed || state.tier.is_some() || state.warming.is_some();
    }

    /// Stands the look-dev stage at `view`'s shot, tier and hour, running on `look`, if that's not failed since a
    /// person last asked. Says whether there is one.
    fn stand_look(
        &mut self,
        gpu: &Arc<GpuContext>,
        content: Option<&Path>,
        (view, character): (&LookView, AssetId),
        look: &Arc<TownLook>,
        effect: Option<EffectAt>,
        pane: &mut ViewportPane,
    ) -> bool {
        let request = Preview::look(*view, character, look, effect.clone());
        if !self.should_stand(&request, pane) {
            return false;
        }
        let Some(content) = content else {
            pane.note = Some("No cook to draw: `cargo xtask content` makes one".to_owned());
            return false;
        };
        let host = Host::with_content_at(content);
        let mut desc = view.desc(&host, gpu, TownLook::clone(look), character);
        desc.effect = effect.clone();
        let budget = sapphire_stage::vfx::budget(view.tier);
        match lookdev::stand(&host, Arc::clone(gpu), desc) {
            Ok(stage) => {
                self.look = Some(LookState {
                    stage,
                    shot: view.shot,
                    adaptation: view.adaptation,
                    character,
                    look: Arc::clone(look),
                    hour: view.hour,
                    tier: None,
                    refused: None,
                    warming: None,
                    restart: None,
                    changed: false,
                    said: None,
                    effect,
                    budget,
                    eye: EyeMark::default(),
                });
                self.stands += 1;
                self.failed = None;
                self.settling = SETTLING_FRAMES;
                pane.note = None;
                true
            }
            Err(error) => {
                tracing::warn!(%error, "the viewport has no look-dev stage");
                pane.note = Some(format!("{error}. Click to try again"));
                self.failed = Some(request);
                false
            }
        }
    }

    fn close(&mut self, painter: &mut egui_wgpu::Renderer, pane: &mut ViewportPane) {
        if let Some(id) = self.texture.take() {
            painter.free_texture(&id);
        }
        *self = Self::default();
        pane.texture = None;
        pane.wanted = None;
        pane.settling = false;
        pane.play = None;
        pane.playing = false;
        pane.status = None;
        pane.camera = None;
        pane.fixed = None;
        pane.look_status = None;
        pane.overlay_drawn = None;
        pane.effect_counts = None;
        pane.adaptation = None;
        pane.eye = None;
    }
}

/// Only a held shared lock permits reading the manifest and its packs as one cook.
fn read_lock(content: &Path) -> std::io::Result<Option<std::fs::File>> {
    let lock = std::fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(content.with_added_extension("lock"))?;
    match lock.try_lock_shared() {
        Ok(()) => Ok(Some(lock)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(error)) => Err(error),
    }
}

/// Makes `target` `size`, if it isn't, keeping egui's name for it, `texture`, so what the pass laid out shows the new
/// texture. Says whether it made one.
fn size_target(
    target: &mut Option<ViewportTarget>,
    texture: &mut Option<egui::TextureId>,
    gpu: &GpuContext,
    painter: &mut egui_wgpu::Renderer,
    size: (u32, u32),
) -> bool {
    if target.as_ref().is_some_and(|target| target.size() == size) {
        return false;
    }
    let target = target.insert(ViewportTarget::new(gpu.device(), size));
    match texture {
        Some(id) => painter.update_egui_texture_from_wgpu_texture(
            gpu.device(),
            &target.sampled_view,
            wgpu::FilterMode::Nearest,
            *id,
        ),
        None => {
            *texture = Some(painter.register_native_texture(
                gpu.device(),
                &target.sampled_view,
                wgpu::FilterMode::Nearest,
            ));
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use sapphire_core::debug_draw::{self as dd, Collector, Color, DebugDrawList, Depth, Shape};
    use sapphire_stage::orbit::OrbitCamera;

    use super::*;

    #[test]
    fn losing_the_gpu_discards_preview_readings() {
        let mut pane = ViewportPane {
            overlay_drawn: Some(OverlayDrawn { marks: 4, ..OverlayDrawn::default() }),
            effect_counts: Some(VfxRenderStats::default()),
            ..ViewportPane::default()
        };
        pane.forget_gpu();
        assert!(pane.overlay_drawn().is_none() && pane.effect_counts().is_none());
    }

    #[test]
    fn a_remount_requires_a_read_lock_even_when_the_lock_file_is_unavailable() {
        let root = std::env::temp_dir().join(format!("viewport_cook_lock_{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let content = root.join("preview.v2");
        let path = content.with_added_extension("lock");
        std::fs::create_dir(&path).unwrap();
        assert!(read_lock(&content).is_err());
        std::fs::remove_dir(&path).unwrap();
        let writer = std::fs::File::create(&path).unwrap();
        writer.lock().unwrap();
        assert!(read_lock(&content).unwrap().is_none());
        drop(writer);
        assert!(read_lock(&content).unwrap().is_some());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_failed_look_suppresses_only_its_own_preview_until_retry() {
        let look = Arc::new(TownLook::default());
        let character = AssetId::from_bytes([4; 16]);
        let request = |hour| {
            Preview::Look(LookView { hour, ..LookView::default() }, character, Arc::clone(&look), None)
        };
        let mut pane = ViewportPane { texture: Some(egui::TextureId::User(1)), ..ViewportPane::default() };
        let mut stage = StageView { failed: Some(request(13.0)), ..StageView::default() };
        assert!(!stage.should_stand(&request(13.0), &mut pane));
        assert!(pane.texture.is_none());
        assert!(stage.should_stand(&request(18.0), &mut pane));
        assert!(stage.should_stand(&Preview::Stage(Stood::Zone), &mut pane));
        pane.try_again = true;
        assert!(stage.should_stand(&request(13.0), &mut pane));
        assert!(!stage.should_stand(&request(13.0), &mut pane));
        stage.failed = Some(Preview::Stage(Stood::Zone));
        assert!(!stage.should_stand(&Preview::Stage(Stood::Zone), &mut pane));
        assert!(stage.should_stand(&request(13.0), &mut pane));
    }

    #[test]
    fn a_failed_look_stays_quiet_while_its_effect_plays() {
        let look = Arc::new(TownLook::default());
        let character = AssetId::from_bytes([4; 16]);
        let library = Arc::new(sapphire_vfx::EffectLibrary::default_effects());
        let request = |place, ticks| {
            let view = crate::effects::EffectsView { place, ticks, ..Default::default() };
            Preview::look(LookView::default(), character, &look, Some(view.effect_at(Arc::clone(&library))))
        };
        let mut pane = ViewportPane::default();
        let failed = Some(request(crate::effects::Place::Ground, 0));
        let stage = StageView { failed, ..StageView::default() };
        assert!(!stage.should_stand(&request(crate::effects::Place::Ground, 1), &mut pane), "the next tick");
        assert!(stage.should_stand(&request(crate::effects::Place::Hit, 1), &mut pane), "another place");
    }

    #[test]
    fn only_an_uncovered_viewport_receives_a_drop() {
        for covered in [false, true] {
            let mut pane = ViewportPane::default();
            let ctx = egui::Context::default();
            let at = egui::pos2(300.0, 250.0);
            for frame in 0..3 {
                let input = crate::capture::raw_input(600, 500, f64::from(frame));
                let mut output = ctx.run_ui(input, |ui| {
                    pane.begin_pass();
                    pane.ui(ui, |_, _, _| false);
                    if covered {
                        egui::Window::new("Floating")
                            .fixed_pos(egui::pos2(200.0, 150.0))
                            .show(ui.ctx(), |ui| ui.set_min_size(egui::vec2(200.0, 200.0)));
                    }
                });
                output.textures_delta.clear();
            }
            assert!(pane.rect().expect("shown").contains(at));
            assert_eq!(pane.drop_target(&ctx, at).is_none(), covered);
            pane.begin_pass();
            assert!(pane.drop_target(&ctx, at).is_none());
        }
    }

    #[test]
    fn a_late_reload_failure_reaches_the_pane_once() {
        use sapphire_assets::material::{Material, TerrainMaterial};
        use sapphire_assets::pack::{Codec, PackAsset, write_pack};
        use sapphire_assets::{AssetBudgets, AssetKind, AssetServer, MemoryPackSource};

        let id = AssetId::from_bytes([1; 16]);
        let pack = |wrap| {
            let doc = TerrainMaterial { wrap, ..TerrainMaterial::default() };
            let bytes = Material::from_document(&doc, &[]).unwrap().to_cooked().unwrap();
            let asset = PackAsset::encode(id, AssetKind::Material, Codec::Lz4, &bytes, vec![], 3).unwrap();
            write_pack(vec![asset]).unwrap()
        };
        let source = Arc::new(MemoryPackSource::new());
        source.insert("shared", pack(0.1));
        let mut server = AssetServer::new(source.clone(), AssetBudgets::UNLIMITED);
        server.mount_now("shared").unwrap();
        let material = server.load::<Material>(id).unwrap();
        server.finish(&material, |_| Ok(())).unwrap();
        let mut pane = ViewportPane::default();
        for (wrap, refuse) in [(0.2, false), (0.3, false), (0.4, true)] {
            source.insert("shared", pack(wrap));
            assert_eq!(server.remount("shared").unwrap().reloading, 1);
            pane.take_reloads(server.take_changes());
            assert!(pane.note().is_none());
            assert!(server.wait(Duration::from_secs(3)));
            server.upload(|_| if refuse { Err("refused upload".into()) } else { Ok(()) });
            pane.take_reloads(server.take_changes());
            assert_eq!(pane.note().is_some_and(|note| note.contains("refused upload")), refuse);
            assert!(server.take_changes().is_empty());
        }
    }

    /// Eye adaptation's reading is still to come (M6 V4) while no stage stands, its last frame didn't draw the view and
    /// look asked for, or it did and none since is read back on a tier that runs the pass or before a frame has said
    /// whether it does; on a tier without it, none comes. With the preview off, none is asked for.
    #[test]
    fn a_reading_is_to_come_until_one_lands() {
        let view = LookView { adaptation: true, ..LookView::default() };
        let look = Arc::new(TownLook::default());
        let mut pane = ViewportPane::default();
        assert!(!pane.adaptation_to_come(&LookView { adaptation: false, ..view }, &look), "not asked for");
        assert!(pane.adaptation_to_come(&view, &look), "no stage");
        pane.eye = Some(EyeStood::default());
        assert!(pane.adaptation_to_come(&view, &look), "stood, nothing drawn");
        let drew =
            |view: LookView, runs| Some(EyeStood { drew: Some((view, Arc::clone(&look))), runs: Some(runs) });
        pane.eye = drew(LookView { adaptation: false, ..view }, false);
        assert!(pane.adaptation_to_come(&view, &look), "drawn without the preview");
        pane.eye = drew(LookView { hour: 23.5, ..view }, true);
        pane.adaptation = Some(AdaptationStats { frame: 3, ..AdaptationStats::default() });
        assert!(pane.adaptation_to_come(&view, &look), "a reading of another hour");
        pane.eye = drew(view, true);
        let other = Arc::new(TownLook { over: Some(look.day.clone()), ..TownLook::default() });
        assert!(pane.adaptation_to_come(&view, &other), "a reading of another look");
        assert!(!pane.adaptation_to_come(&view, &look), "read back");
        assert!(!pane.adaptation_to_come(&view, &Arc::new(TownLook::default())), "an equal look");
        pane.adaptation = None;
        assert!(pane.adaptation_to_come(&view, &look), "drawn, nothing read back since");
        pane.eye = drew(view, false);
        assert!(!pane.adaptation_to_come(&view, &look), "a tier without it (Mobile-Low)");
    }
    use crate::gizmo::{Axis, Spot};
    use crate::handles::Handle;
    use crate::markers::{ObjectKind, SELECTED, ZoneObject, keyed};

    /// A rolled camera key's frustum (M6 T16b) is drawn where the camera the key cuts to frames: each corner the
    /// marks draw lands on that corner of the camera's own frame.
    #[test]
    fn a_rolled_keys_frustum_is_drawn_at_its_cameras_corners() {
        let (eye, look_at) = (Vec3::new(1.0, 1.6, -3.0), Vec3::new(0.5, 1.2, 2.0));
        let aspect = 1.6;
        for roll in [-90.0, -4.0, -3.0, 0.0, 6.0, 90.0] {
            let key = CameraKey {
                at: 0.0,
                eye: eye.to_array(),
                look_at: look_at.to_array(),
                roll_degrees: roll,
                fov_degrees: 35.0,
                ease: sapphire_timeline::Ease::Cut,
                focus: None,
            };
            let marks = ShotMarks { key, aspect, arrows: Vec::new(), distance: None, role_head: None };
            let mut camera = OrbitCamera::shot(Vec3::ZERO, 0.0, 0.0, 5.0, 0.8);
            camera.set_pose(eye, sapphire_sequencer::looking(eye, look_at, roll), 35.0_f32.to_radians());
            let data = camera.camera_data(aspect);
            let expected =
                [Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(1.0, 1.0), Vec2::new(-1.0, 1.0)];
            for (corner, expected) in marks.corners().into_iter().zip(expected) {
                let clip = data.proj * data.view * corner.extend(1.0);
                let ndc = clip.truncate().truncate() / clip.w;
                assert!(ndc.distance(expected) < 3e-3, "roll {roll}: {corner} is at {ndc}, not {expected}");
            }
        }
    }

    #[test]
    fn a_dolly_sizes_the_marks_from_the_pilots_new_eye() {
        let key = CameraKey {
            at: 0.0,
            eye: [0.0, 0.0, 10.0],
            look_at: [0.0; 3],
            roll_degrees: 0.0,
            fov_degrees: 35.0,
            ease: sapphire_timeline::Ease::Cut,
            focus: None,
        };
        let mut pane = ViewportPane { scrolled: 350.0, ..ViewportPane::default() };
        let mut view = OutsideView::of_key(&key);
        let before = ShotMarks::from_eye(key.clone(), view.eye(), 1.6, None);
        let (drag, scroll) = pane.take_motion().expect("dolly");
        view.moved(drag, scroll);
        let after = ShotMarks::from_eye(key.clone(), view.eye(), 1.6, None);
        assert!(pane.take_motion().is_none(), "movement taken once");
        let camera = OrbitCamera::shot(view.focus, view.yaw, view.pitch, view.distance, view.fov_y);
        let next = ShotMarks::of(key, &ViewCamera::of(&camera.camera_data(1.6)), 1.6, None);
        assert!(after.arrows[0].length < before.arrows[0].length * 0.51);
        assert_eq!(after, next);
    }

    /// A key from a pilot's view nobody moved (M6 T16b) is the key it started from, to the bit, for a vista's look-at
    /// past the pilot's reach and one nearer than its least; a moved view gives its own numbers.
    #[test]
    fn a_key_from_an_unmoved_pilots_view_is_its_start_key() {
        for look_at in [[40.0, 3.0, -900.0], [0.1, 1.5, 0.2], [2.0, 1.4, -3.0]] {
            let key = CameraKey {
                at: 2.48,
                eye: [0.3, 1.6, 0.1],
                look_at,
                roll_degrees: 4.0,
                fov_degrees: 38.0,
                ease: sapphire_timeline::Ease::Linear,
                focus: None,
            };
            let mut view = OutsideView::of_key(&key);
            let kept = view.key_view(Some(&key));
            assert_eq!((kept.eye, kept.look_at), (key.eye, key.look_at), "{look_at:?}");
            assert_eq!(kept.fov_degrees.to_bits(), key.fov_degrees.to_bits());
            view.moved(Vec2::new(3.0, 0.0), 0.0);
            let moved = view.key_view(Some(&key));
            assert_eq!(moved.look_at, view.focus.to_array());
            assert!(Vec3::from(moved.eye).distance(view.eye()) < 1e-6);
            // A turn orbits the focus: the eye is what moves.
            assert!(Vec3::from(moved.eye).distance(Vec3::from(key.eye)) > 1e-3, "{:?}", moved.eye);
        }
    }

    /// Safe frames (M6 T16b) keep the camera's vertical field of view: in a 1.6:1 pane each is the pane's full
    /// height, centred, as wide as its aspect makes it. The 4:3 frame is narrower and shows what that screen crops;
    /// 16:9's and 19.5:9's are wider than the pane and say so, to be drawn clipped at its sides.
    #[test]
    fn safe_frames_are_the_panes_height_and_say_when_they_reach_past_it() {
        let pane = egui::Rect::from_min_size(egui::pos2(40.0, 20.0), egui::vec2(800.0, 500.0));
        let frames: Vec<(egui::Rect, bool)> =
            SAFE_FRAMES.iter().map(|(_, aspect, _)| safe_frame(pane, *aspect)).collect();
        for ((frame, _), (name, aspect, _)) in frames.iter().zip(SAFE_FRAMES) {
            assert_eq!(frame.height(), pane.height(), "{name}");
            assert!((frame.width() - pane.height() * aspect).abs() < 1e-3, "{name}: {frame:?}");
            assert!(frame.center().distance(pane.center()) < 1e-3, "{name}: {frame:?}");
        }
        let past: Vec<bool> = frames.iter().map(|(_, past)| *past).collect();
        assert_eq!(past, [true, true, false], "16:9, 19.5:9 and 4:3");
        assert!(frames[2].0.left() > pane.left() && frames[2].0.right() < pane.right());
        let (square, past) = safe_frame(pane, 1.6);
        assert!(!past && (square.width() - pane.width()).abs() < 1e-3, "the pane's own aspect is the pane");
    }

    /// A zone with more marks than debug draw keeps a thread a frame still draws the gizmo, and what's selected,
    /// whole: they go first, and what's dropped is the last of the rest.
    #[test]
    fn a_zone_past_debug_draws_limit_still_draws_the_gizmo() {
        let objects: Vec<ZoneObject> = (0..dd::THREAD_BUFFER + 1000)
            .map(|index| {
                let at = Vec3::new(index as f32, 0.0, 0.0);
                let key = format!("instance-{index}");
                ZoneObject {
                    kind: ObjectKind::Instance,
                    path: keyed(ObjectKind::Instance, &key),
                    key,
                    index,
                    handles: vec![at],
                    shapes: vec![Shape::Aabb { min: at, max: at + Vec3::ONE }],
                }
            })
            .collect();
        let last = objects.len() - 1;
        let marks = ZoneMarks { objects: Arc::new(ZoneObjects::new(objects, 32.0)), selected: vec![last] };
        let handles =
            Axis::ALL.into_iter().map(|axis| (Handle::Move(axis), Spot::Arrow(axis.direction()))).collect();
        let gizmo = Gizmo { origin: Vec3::ZERO, length: 1.0, hot: None, handles };
        let _turn = crate::overlay::debug_draw_turn();
        dd::set_enabled(true);
        let (mut collector, mut list) = (Collector::new(), DebugDrawList::default());
        collector.collect(0.0, &mut list);
        draw_zone(Some(&marks), Some(&gizmo), None, &ZoneOverlay::default(), None);
        collector.collect(0.0, &mut list);
        assert!(list.stats.dropped >= 1000, "past the limit: {:?}", list.stats);
        let on_top = |color: Color| {
            list.lines.iter().filter(|line| line.depth == Depth::OnTop && line.color == color).count()
        };
        assert_eq!(on_top(SELECTED), 12, "the selected box, whole");
        for color in [Color::RED, Color::GREEN, Color::BLUE] {
            assert_eq!(on_top(color), 5, "each of the gizmo's arrows, whole");
        }
    }

    /// A camera's view and the view made from it are the same view, so taking over moves nothing.
    #[test]
    fn taking_a_view_over_leaves_it_where_it_was() {
        let mut camera = OrbitCamera::shot(Vec3::new(1.0, 1.5, -2.0), 0.7, 0.2, 6.0, 0.8);
        let before = camera.camera_data(1.5);
        let view = OutsideView::of(&before);
        camera.set_view(view.eye(), view.forward(), view.fov_y);
        let after = camera.camera_data(1.5);
        assert!(before.position.distance(after.position) < 1e-4);
        assert!(before.view.abs_diff_eq(after.view, 1e-3), "{:?} against {:?}", before.view, after.view);
        assert!(before.proj.abs_diff_eq(after.proj, 1e-3), "{:?} against {:?}", before.proj, after.proj);
    }

    /// A drag turns it about what it looks at, and a scroll brings it closer, within limits.
    #[test]
    fn a_drag_turns_about_the_focus() {
        let mut view = OutsideView { focus: Vec3::ZERO, yaw: 0.0, pitch: 0.0, distance: 4.0, fov_y: 0.8 };
        view.moved(Vec2::new(100.0, 0.0), 0.0);
        assert!((view.eye().length() - 4.0).abs() < 1e-5);
        assert!(view.eye().z.abs() < 4.0);
        view.moved(Vec2::new(0.0, 1e6), 0.0);
        assert!(view.pitch <= OutsideView::PITCH_LIMIT);
        view.moved(Vec2::ZERO, 1e6);
        assert!(view.distance >= 0.5);
    }
}
