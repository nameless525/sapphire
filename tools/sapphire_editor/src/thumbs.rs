//! The browser's thumbnails (M6 T10): a row's picture, drawn from what [`crate::browse::Thumbnailing`] says it's
//! drawn from, on the device the viewport uses.
//!
//! There are two halves, as the viewport has. [`Thumbnails`] is the editor's, with no GPU: what each asset's
//! thumbnail is (waiting, shown, none or failed, and why, which the row's hover says), which rows ask for as they
//! show, and a mesh's PNG read back as an egui image once it's been drawn. [`ThumbnailView`] is the window's, on
//! its device: each frame the viewport is idle (nothing settling, no gesture, nothing carried) it draws at most
//! [`PER_FRAME`] of those waiting, one while the pointer, a button or a scroll moves, and takes or starts the
//! making of its stage (below). Any other frame only polls the stage's warm-ups.
//!
//! - **A texture** is its index's tail level, its blocks uploaded as the renderer would upload them (a texture of
//!   the cooked format, one level), and drawn by egui as a texture of the device's. A device that can't sample
//!   the format ([`sapphire_render::texture::check_format`]) has none, and says why.
//! - **A mesh** (a prefab's or a mesh's own) is drawn by a stage of its own at [`SIZE`] a side, written to its PNG
//!   ([`crate::browse::Subject::Mesh`]) and read back from there, so it's drawn once for what it draws from. The
//!   stage is the zone stage's, with temporal AA off (a thumbnail is one frame) and 4x MSAA. **It's made off the
//!   frame:** when the first mesh waits on an idle frame, a worker of the warm-up pool loads its content (the
//!   character and the sky), mounts every pack a thumbnail can draw from, makes its renderer (which leaves the base
//!   pipelines that take a load's constants to that warm-up, M6 Z1c) and starts a warm-up of every mesh key of those
//!   packs ([`Renderer::warm`]). The frame holds what was made until that warm-up is in, taking it in on one idle
//!   frame, and hands it to [`Stage::new_with_renderer`] on the next, which uploads the character and the sky's
//!   material on that frame, and warms what the scene declares the same way. Never before the warm-up is in: the
//!   first upload would build those pipelines on the frame, and the warm-up again. Only an idle frame takes it in,
//!   stands it or starts a make; any
//!   other only polls, and no mesh is drawn on it until every warm-up is done. A make let go (the pane closed, a
//!   cook, a lost device) stops at its next step (after the load, a pack's mount or the renderer, never starting
//!   its warm-up); the step under way runs on, so a cook landing mid-make can briefly overlap a new make with the
//!   old one's step. A thumbnail then lays out its one mesh
//!   ([`Scene::lay_out_zone`](sapphire_stage::scene::Scene::lay_out_zone)), whose pack's prewarm finds everything
//!   built, and draws it. The mesh stands at [`STANDS_AT`], a kilometre off the stage's character at the origin,
//!   framed whole from above and aside. A stand that fails fails every mesh waiting, once a cook.
//! - **The stage stays** while rows keep asking, and goes [`QUIET`] after nothing has waited, when the browser's pane
//!   closes, with a new cook or with a lost device: a cook stands it again rather than re-laying its packs, since its
//!   renderer's packs are the old cook's. While it stands it holds a second renderer, with its own copy of what it
//!   draws through, the character and sky, and the meshes of the last pack it laid out.
//!
//! A drawn mesh's PNG is read back the next time its row asks; nothing looks on disk for a waiting one each frame.
//!
//! Each is a step that holds the frame for its own length: a texture's upload, or a mesh's frame and its readback,
//! which waits for that frame on the GPU (one frame of 128 by 128 pixels), and its PNG's write. [`ThumbnailCounts`]
//! says how many are shown, waiting, none and failed, on the top bar, and how many the stage has drawn in all.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use sapphire_assets::AssetId;
use sapphire_assets::mesh::Mesh;
use sapphire_assets::texture::TextureFormat;
use sapphire_document::DocumentSet;
use sapphire_math::{Mat4, Vec3};
use sapphire_platform::Host;
use sapphire_render::quality::{QualitySettings, Switch};
use sapphire_render::{Msaa, RenderSettings, Renderer, WarmUpRequest};
use sapphire_rhi::{GpuContext, wgpu};
use sapphire_stage::scene::LaidOut;
use sapphire_stage::{CaptureTextures, Content, Readback, Stage, StageDesc};
use sapphire_time::Stopwatch;

use crate::browse::{Missing, Subject, Thumbnailing};
use crate::capture::Capture;
use crate::viewport::{OutsideView, VIEWPORT_FORMAT, ViewShow};

/// A thumbnail's side, in pixels.
pub const SIZE: u32 = 128;

/// How many thumbnails a frame draws at most, and only a frame the viewport is idle.
pub const PER_FRAME: usize = 2;

/// Keep recent rows, enough for several screens at the smallest row height. A full cache
/// of uncompressed 128px RGBA thumbnails takes 16 MiB of pixel storage.
const RESIDENT: usize = 256;

/// How long the stage stays with nothing waiting before it's let go of: long enough that a browser scrolled in
/// steps, with pauses, keeps it.
pub const QUIET: std::time::Duration = std::time::Duration::from_secs(30);

/// How long [`stand_thumbnail_stage`] waits for the stage's warm-up.
const WARM_WAIT: std::time::Duration = std::time::Duration::from_secs(600);

/// How long a thumbnail waits for its mesh's bytes on the CPU, for its bounds.
const READ_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Where a mesh stands to be drawn: far from the stage's character, at the origin, and behind the camera.
pub const STANDS_AT: Vec3 = Vec3::new(0.0, 0.0, -1000.0);

/// What a thumbnail is now.
#[derive(Clone, Debug)]
pub enum State {
    /// Drawn from this, once a frame has room.
    Waiting(Subject),
    /// Shown by egui.
    Shown(Shown),
    /// None for its kind (a sound, a skinned mesh), and why: nothing's wrong.
    None(String),
    /// Drawn to its PNG, which its row reads back the next time it asks.
    Drawn(PathBuf),
    /// Never drawn, though it should have been, and why.
    Failed(String),
}

/// A thumbnail egui has.
#[derive(Clone)]
pub enum Shown {
    /// A texture of the window's device, which [`ThumbnailView`] holds.
    Native(NativeTexture),
    /// A PNG read back.
    Image(egui::TextureHandle),
}

/// A tail level copied into a whole-block allocation. Only its logical texels belong in the row.
#[derive(Clone, Copy, Debug)]
pub struct NativeTexture {
    pub id: egui::TextureId,
    pub logical: (u32, u32),
    pub uv: egui::Rect,
}

impl std::fmt::Debug for Shown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Native(texture) => f.debug_tuple("Native").field(texture).finish(),
            Self::Image(handle) => f.debug_tuple("Image").field(&handle.id()).finish(),
        }
    }
}

impl Shown {
    pub(crate) fn paint(&self, painter: &egui::Painter, rect: egui::Rect) {
        let (rect, uv) = match self {
            Self::Native(texture) => (crate::viewport::fit(rect, texture.logical), texture.uv),
            Self::Image(_) => (rect, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0))),
        };
        painter.image(self.id(), rect, uv, egui::Color32::WHITE);
    }

    #[must_use]
    pub fn id(&self) -> egui::TextureId {
        match self {
            Self::Native(texture) => texture.id,
            Self::Image(handle) => handle.id(),
        }
    }
}

/// How the thumbnails stand (R9): the top bar's counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThumbnailCounts {
    pub shown: u32,
    pub waiting: u32,
    /// Rows of a kind that has no thumbnail: not a failure.
    pub none: u32,
    pub failed: u32,
    /// Meshes the stage has drawn since the editor started: a thumbnail read back from its PNG isn't one.
    pub drawn: u32,
}

/// The editor's half (see the [module docs](self)).
#[derive(Debug, Default)]
pub struct Thumbnails {
    /// The cook's folder and its landed cooks' count it was made for, and what it said.
    source: Option<(Option<PathBuf>, u64, Result<Thumbnailing, String>)>,
    index_stamp: Option<(u64, Option<std::time::SystemTime>)>,
    /// Made anew each time [`Self::source`] is: what the window's half lets go of its textures and its stage by.
    generation: u64,
    states: BTreeMap<AssetId, State>,
    recent: VecDeque<AssetId>,
    pending: BTreeSet<AssetId>,
    evicted: BTreeSet<egui::TextureId>,
    drawn: u32,
}

fn index_stamp(packs: Option<&Path>) -> Option<(u64, Option<std::time::SystemTime>)> {
    let loose = crate::browse::CookIndex::loose_of(packs?)?;
    let file = loose.join(crate::browse::INDEX_FILE).metadata().ok()?;
    Some((file.len(), file.modified().ok()))
}

impl Thumbnails {
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// The index may have been published separately, including after a failed read.
    pub(crate) fn index_changed(&self) -> bool {
        self.source.as_ref().is_some_and(|(packs, _, _)| index_stamp(packs.as_deref()) != self.index_stamp)
    }

    /// Follows the cook in `packs` with `cooked` of the editor's own landed in it: a new one starts every thumbnail
    /// over, since a cooked mesh's hash names its PNG, and the index its texture's level.
    pub fn follow(&mut self, packs: Option<&Path>, cooked: u64, documents: &DocumentSet) {
        let same =
            self.source.as_ref().is_some_and(|(was, count, _)| was.as_deref() == packs && *count == cooked);
        if same {
            return;
        }
        self.refresh(packs, cooked, documents);
    }

    /// Recheck the published index on an explicit query, including after an earlier failed read.
    /// An external publisher needn't move the pack stamp or the editor's own cook count.
    pub(crate) fn refresh(&mut self, packs: Option<&Path>, cooked: u64, documents: &DocumentSet) {
        self.index_stamp = index_stamp(packs);
        let made =
            packs.map_or_else(|| Err("no cook".to_owned()), |packs| Thumbnailing::of(packs, documents));
        if self
            .source
            .as_ref()
            .is_some_and(|(was, count, old)| was.as_deref() == packs && *count == cooked && *old == made)
        {
            return;
        }
        self.source = Some((packs.map(Path::to_owned), cooked, made));
        self.forget_gpu();
    }

    /// A fresh set of packs invalidates both the lookup table and images drawn from it.
    pub(crate) fn forget_cook(&mut self) {
        self.source = None;
        self.forget_gpu();
    }

    /// Starts every thumbnail over: the device went, and the textures on it.
    pub fn forget_gpu(&mut self) {
        self.generation += 1;
        self.states.clear();
        self.recent.clear();
        self.pending.clear();
        self.evicted.clear();
    }

    fn touch(&mut self, id: AssetId) {
        if let Some(at) = self.recent.iter().position(|seen| *seen == id) {
            self.recent.remove(at);
        } else if self.recent.len() == RESIDENT
            && let Some(old) = self.recent.pop_front()
        {
            self.pending.remove(&old);
            if let Some(State::Shown(Shown::Native(texture))) = self.states.remove(&old) {
                self.evicted.insert(texture.id);
            }
        }
        self.recent.push_back(id);
    }

    /// What the thumbnails are drawn from, if the cook said.
    #[must_use]
    pub fn thumbnailing(&self) -> Option<&Thumbnailing> {
        self.source.as_ref()?.2.as_ref().ok()
    }

    /// The cook's index, if there is one.
    #[must_use]
    pub fn index(&self) -> Option<&crate::browse::CookIndex> {
        self.thumbnailing().map(Thumbnailing::index)
    }

    /// Why there are no thumbnails, if there aren't.
    #[must_use]
    pub fn why_none(&self) -> Option<&str> {
        self.source.as_ref()?.2.as_ref().err().map(String::as_str)
    }

    /// `id`'s thumbnail, asked for by a row that shows: looked up once, waiting until it's drawn, then read back
    /// if it was drawn to a PNG. `None` while there's none to show.
    pub fn of(&mut self, id: AssetId, ctx: &egui::Context) -> Option<egui::TextureId> {
        self.shown(id, ctx).map(Shown::id)
    }

    pub(crate) fn shown(&mut self, id: AssetId, ctx: &egui::Context) -> Option<&Shown> {
        self.touch(id);
        let thumbnailing = self.source.as_ref()?.2.as_ref().ok()?;
        let state = self.states.entry(id).or_insert_with(|| match thumbnailing.subject(id) {
            // Drawn before, for the same key: read back rather than drawn again.
            Ok(Subject::Mesh { png, .. }) if png.is_file() => State::Drawn(png),
            Ok(subject) => {
                self.pending.insert(id);
                State::Waiting(subject)
            }
            Err(Missing::None(why)) => State::None(why),
            Err(Missing::Failed(why)) => State::Failed(why),
        });
        if let State::Drawn(png) = state {
            *state = match read_png(png) {
                Ok(image) => State::Shown(Shown::Image(ctx.load_texture(
                    format!("thumbnail {id}"),
                    image,
                    egui::TextureOptions::LINEAR,
                ))),
                Err(why) => State::Failed(why),
            };
        }
        match state {
            State::Shown(shown) => Some(shown),
            _ => None,
        }
    }

    /// Why `id`'s row shows no thumbnail, for its hover: its state's reason, or why the browser has none at all.
    /// `None` once it's shown.
    #[must_use]
    pub fn why(&self, id: AssetId) -> Option<String> {
        match self.states.get(&id) {
            Some(State::Shown(_) | State::Drawn(_)) => None,
            Some(State::Waiting(_)) => Some("Waiting to be drawn, while the viewport is still".to_owned()),
            Some(State::None(why)) => Some(format!("No thumbnail: {why}")),
            Some(State::Failed(why)) => Some(format!("No thumbnail, though there should be: {why}")),
            None => self.why_none().map(|why| format!("No thumbnails: {why}")),
        }
    }

    /// `id`'s thumbnail's state, if a row has asked for it.
    #[must_use]
    pub fn state(&self, id: AssetId) -> Option<&State> {
        self.states.get(&id)
    }

    #[must_use]
    pub fn counts(&self) -> ThumbnailCounts {
        let mut counts = ThumbnailCounts { drawn: self.drawn, ..ThumbnailCounts::default() };
        for state in self.states.values() {
            match state {
                State::Waiting(_) => counts.waiting += 1,
                // Drawn, and read back the next time its row shows.
                State::Shown(_) | State::Drawn(_) => counts.shown += 1,
                State::None(_) => counts.none += 1,
                State::Failed(_) => counts.failed += 1,
            }
        }
        counts
    }
}

/// A PNG's pixels, for egui.
fn read_png(path: &Path) -> Result<egui::ColorImage, String> {
    let file = std::fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().map_err(|error| format!("{}: {error}", path.display()))?;
    let mut pixels = vec![0; reader.output_buffer_size().ok_or("a PNG too large")?];
    let info = reader.next_frame(&mut pixels).map_err(|error| format!("{}: {error}", path.display()))?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return Err(format!("{}: not 8-bit RGBA", path.display()));
    }
    let size = [info.width as usize, info.height as usize];
    Ok(egui::ColorImage::from_rgba_unmultiplied(size, &pixels[..info.buffer_size()]))
}

/// What the window's half takes from the editor each frame: [`crate::Editor::thumbnail_frame`].
pub struct ThumbnailFrame<'a> {
    pub thumbnails: &'a mut Thumbnails,
    /// The cook's folder.
    pub content: Option<&'a Path>,
    /// Nothing in the viewport is settling and nothing's being dragged: a thumbnail's frame can't hold up one
    /// that shows a change.
    pub idle: bool,
    /// How many it may draw: [`PER_FRAME`], or one while input moves.
    pub per_frame: usize,
    /// The browser's pane is open: closed, the stage goes.
    pub open: bool,
}

/// The window's half (see the [module docs](self)): what's on the device.
#[derive(Default)]
pub struct ThumbnailView {
    /// Stood when the first mesh waits, on every pack a thumbnail can draw from.
    stage: Option<Stage<ViewShow>>,
    /// The stage's content and renderer, being made on the warm-up pool, or made and held until its packs' warm-up
    /// is in.
    making: Option<Making>,
    /// What the stage's renderer is building off the frame: no mesh is drawn until it's empty.
    warming: Vec<WarmUpRequest>,
    /// Why the stage couldn't stand, for this cook: every mesh waiting fails with it.
    stand_failed: Option<String>,
    /// Since when nothing has waited, while the stage stands.
    quiet: Option<Stopwatch>,
    /// The textures egui draws a texture's thumbnail from, which this holds.
    textures: Vec<(egui::TextureId, wgpu::Texture)>,
    // An evicted texture can still be referenced by primitives prepared for this frame.
    release_next_frame: BTreeSet<egui::TextureId>,
    generation: u64,
}

impl ThumbnailView {
    /// The stage meshes are drawn on, once one's been drawn.
    pub fn stage(&mut self) -> Option<&mut Stage<ViewShow>> {
        self.stage.as_mut()
    }

    /// Whether the stage stands and is warm: a mesh can be drawn on it.
    #[must_use]
    pub fn is_warm(&self) -> bool {
        self.stage.is_some() && self.warming.is_empty()
    }

    /// Whether the stage's content and renderer are being made on the warm-up pool, or made and waiting for its
    /// packs' warm-up.
    #[must_use]
    pub fn is_making(&self) -> bool {
        self.making.is_some()
    }

    /// Whether what the warm-up pool made is held, its packs' warm-up running or taken in, the stage not yet stood.
    #[must_use]
    pub fn is_holding(&self) -> bool {
        self.making.as_ref().is_some_and(|making| making.arrived.is_some())
    }

    /// Draws at most the frame's number of the thumbnails waiting, if the frame's idle: textures at once, meshes
    /// once the stage is warm, and takes a made stage or starts a make. Otherwise it only polls the stage's warm-ups.
    pub fn draw(
        &mut self,
        gpu: &Arc<GpuContext>,
        painter: &mut egui_wgpu::Renderer,
        frame: ThumbnailFrame<'_>,
    ) {
        let ThumbnailFrame { thumbnails, content, idle, per_frame, open } = frame;
        if thumbnails.generation != self.generation {
            self.forget(painter);
            self.generation = thumbnails.generation;
        }
        if !self.release_next_frame.is_empty() {
            self.textures.retain(|(id, _)| {
                if self.release_next_frame.contains(id) {
                    painter.free_texture(id);
                    false
                } else {
                    true
                }
            });
        }
        self.release_next_frame = std::mem::take(&mut thumbnails.evicted);
        if !open {
            self.let_the_stage_go();
            return;
        }
        // What waits, looked at once: a drawn mesh is `Drawn`, so nothing here looks on disk.
        let waiting: Vec<(AssetId, Subject)> = thumbnails
            .pending
            .iter()
            .filter_map(|id| match thumbnails.states.get(id)? {
                State::Waiting(subject) => Some((*id, subject.clone())),
                _ => None,
            })
            .collect();
        if waiting.is_empty() {
            let quiet = self.quiet.get_or_insert_with(Stopwatch::start);
            if quiet.elapsed() >= QUIET {
                self.let_the_stage_go();
            }
            return;
        }
        self.quiet = None;
        let meshes_wait = waiting.iter().any(|(_, subject)| matches!(subject, Subject::Mesh { .. }));
        // Only an idle frame takes a made stage (which uploads the character and the sky's material) or starts a
        // make, the take first, so a make is never taken on the frame that starts it.
        if idle {
            self.take_made(gpu, content);
        }
        if meshes_wait && self.stage.is_none() && self.making.is_none() && self.stand_failed.is_none() && idle
        {
            let packs = thumbnails.thumbnailing().map(Thumbnailing::packs).unwrap_or_default();
            match content {
                Some(content) => self.making = Some(make_off_the_frame(content, gpu, packs)),
                None => self.stand_failed = Some("no cook to draw from".to_owned()),
            }
        }
        if let Some(why) = &self.stand_failed {
            for (id, subject) in &waiting {
                if matches!(subject, Subject::Mesh { .. }) {
                    thumbnails.states.insert(*id, State::Failed(why.clone()));
                    thumbnails.pending.remove(id);
                }
            }
        }
        if let Some(stage) = &mut self.stage {
            stage.renderer.take_in_warm_up();
            let renderer = &stage.renderer;
            self.warming.retain(|request| renderer.owns_warm_up(*request) && !renderer.is_warm(*request));
        }
        if !idle {
            return;
        }
        let warm = self.is_warm();
        let drawing: Vec<(AssetId, Subject)> = (waiting.into_iter())
            .filter(|(_, subject)| warm || matches!(subject, Subject::Texture { .. }))
            .take(per_frame)
            .collect();
        for (id, subject) in drawing {
            let state = match subject {
                Subject::Texture { .. } => match self.upload(gpu, painter, &subject) {
                    Ok(shown) => State::Shown(shown),
                    Err(why) => State::Failed(why),
                },
                Subject::Mesh { ref pack, mesh, ref png } => match self.draw_mesh(pack, mesh, png) {
                    Ok(()) => {
                        thumbnails.drawn += 1;
                        State::Drawn(png.clone())
                    }
                    Err(why) => State::Failed(why),
                },
            };
            thumbnails.pending.remove(&id);
            thumbnails.states.insert(id, state);
        }
    }

    /// The stage, once the warm-up pool has made its content and renderer and the packs' warm-up is in: that warm-up
    /// taken in on one idle frame, and the stage put together on the next, which uploads the character and the sky's
    /// material, and what its scene declares warmed off the frame. Each idle frame takes one step.
    fn take_made(&mut self, gpu: &Arc<GpuContext>, content: Option<&Path>) {
        let Some(making) = &mut self.making else { return };
        if making.arrived.is_none() {
            match making.made.try_recv() {
                Ok(Ok(made)) => making.arrived = Some(made),
                Ok(Err(why)) => return self.failed_to_stand(&why),
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => return self.failed_to_stand("making it panicked"),
            }
        }
        let Some((_, renderer, packs)) = &mut making.arrived else { return };
        if !making.warm {
            renderer.take_in_warm_up();
            making.warm = renderer.is_warm(*packs);
            return;
        }
        let made = making.arrived.take().expect("arrived, above");
        self.making = None;
        let Some(content) = content else { return self.failed_to_stand("no cook to draw from") };
        match finish_thumbnail_stage(&Host::with_content_at(content), gpu, made) {
            Ok((stage, warming)) => {
                self.stage = Some(stage);
                self.warming.extend(warming);
            }
            Err(why) => self.failed_to_stand(&why),
        }
    }

    /// The stage won't stand, for `why`: every mesh waiting fails with it, until the next cook.
    fn failed_to_stand(&mut self, why: &str) {
        self.making = None;
        self.stand_failed = Some(format!("the thumbnails' stage didn't stand: {why}"));
    }

    /// Lets go of the stage and anything being made for it: the pane closed, or nothing's waited for [`QUIET`].
    fn let_the_stage_go(&mut self) {
        self.stage = None;
        self.making = None;
        self.warming.clear();
    }

    /// Lets go of everything on the device: a new cook, or a lost device.
    pub fn forget(&mut self, painter: &mut egui_wgpu::Renderer) {
        self.release_next_frame.clear();
        for (id, _) in self.textures.drain(..) {
            painter.free_texture(&id);
        }
        self.stage = None;
        self.making = None;
        self.warming.clear();
        self.stand_failed = None;
        self.quiet = None;
    }

    /// A texture's thumbnail: its level's blocks in a texture of its own, for egui.
    fn upload(
        &mut self,
        gpu: &GpuContext,
        painter: &mut egui_wgpu::Renderer,
        subject: &Subject,
    ) -> Result<Shown, String> {
        let Subject::Texture { file, vk_format, width, height, offset, bytes } = subject else {
            return Err("not a texture".to_owned());
        };
        let cooked = TextureFormat::from_vk_format(*vk_format)
            .ok_or_else(|| format!("a cooked format of no kind the editor knows ({vk_format})"))?;
        sapphire_render::texture::check_format(gpu, cooked).map_err(|error| error.to_string())?;
        let format = sapphire_render::texture::wgpu_format(cooked);
        let Upload { size, rows, row_bytes, level_bytes, uv } =
            upload_layout(format, *width, *height, *bytes)?;
        let mut level = vec![0; level_bytes as usize];
        std::fs::File::open(file).and_then(|mut input| read_level(&mut input, *offset, &mut level)).map_err(
            |error| {
                if error.kind() == std::io::ErrorKind::UnexpectedEof {
                    format!("{} is shorter than the index says", file.display())
                } else {
                    format!("{}: {error}", file.display())
                }
            },
        )?;
        let texture = gpu.device().create_texture(&wgpu::TextureDescriptor {
            label: gpu.label("browser thumbnail"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        gpu.queue().write_texture(
            texture.as_image_copy(),
            &level,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row_bytes),
                rows_per_image: Some(rows),
            },
            size,
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let id = painter.register_native_texture(gpu.device(), &view, wgpu::FilterMode::Linear);
        self.textures.push((id, texture));
        Ok(Shown::Native(NativeTexture { id, logical: (*width, *height), uv }))
    }

    /// Draws the mesh `mesh` of pack `pack` on the warm stage and writes it to `png`.
    fn draw_mesh(&mut self, pack: &str, mesh: AssetId, png: &Path) -> Result<(), String> {
        let stage = self.stage.as_mut().ok_or("no stage to draw on")?;
        let capture = draw_thumbnail(stage, pack, mesh)?;
        if let Some(folder) = png.parent() {
            std::fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
        }
        capture.write_png(png).map_err(|error| format!("{}: {error}", png.display()))
    }
}

struct Upload {
    size: wgpu::Extent3d,
    rows: u32,
    row_bytes: u32,
    level_bytes: u32,
    uv: egui::Rect,
}

/// A lower mip can end mid-block. As a standalone texture its base level needs the entire block.
fn upload_layout(format: wgpu::TextureFormat, width: u32, height: u32, bytes: u64) -> Result<Upload, String> {
    let tail = sapphire_assets::texture::TAIL_SIZE;
    if !(1..=tail).contains(&width) || !(1..=tail).contains(&height) {
        return Err(format!("a level of {width} by {height}, where a tail's is 1 to {tail} a side"));
    }
    let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 }.physical_size(format);
    let (block_width, block_height) = format.block_dimensions();
    let block_bytes = format.block_copy_size(None).ok_or("a format of no block size")?;
    let rows = size.height / block_height;
    let row_bytes = (size.width / block_width).checked_mul(block_bytes).ok_or("a level too wide")?;
    let level_bytes = rows.checked_mul(row_bytes).ok_or("a level too large")?;
    if u64::from(level_bytes) != bytes {
        return Err(format!("the index's {bytes} bytes aren't a level of {width} by {height}"));
    }
    let end = egui::pos2(width as f32 / size.width as f32, height as f32 / size.height as f32);
    Ok(Upload { size, rows, row_bytes, level_bytes, uv: egui::Rect::from_min_max(egui::Pos2::ZERO, end) })
}

/// What the warm-up pool makes of the thumbnails' stage: its content, with the packs mounted, its renderer, and
/// the warm-up of the packs' mesh keys it started.
type Made = Result<(Box<Content>, Box<Renderer>, WarmUpRequest), String>;

/// A make on the warm-up pool, while the frame waits for it, then what it made, held while the packs' warm-up it
/// started runs. Let go (the pane closed, a cook landed, a lost device), it tells the worker, which stops at its next
/// step: after the load, a pack's mount or the renderer, never starting the warm-up. A step under way runs to its
/// end. Once what was made has arrived, letting it go drops the renderer, which cancels its warm-up and waits on
/// this thread for the step under way.
struct Making {
    made: mpsc::Receiver<Made>,
    /// What was made, held until the packs' warm-up it started is in.
    arrived: Option<(Box<Content>, Box<Renderer>, WarmUpRequest)>,
    /// Whether that warm-up is in, taken in on an idle frame: the next stands the stage.
    warm: bool,
    abandoned: Arc<AtomicBool>,
}

impl Drop for Making {
    fn drop(&mut self) {
        self.abandoned.store(true, Ordering::Relaxed);
    }
}

/// The stage's description: the zone stage's, temporal AA off and 4x MSAA, and no eye adaptation (M6 V4), whose
/// history a still thumbnail has none of, nor glare (M6 V15), as a capture draws none.
fn thumbnail_desc(host: &Host, gpu: &GpuContext) -> StageDesc {
    let quality =
        QualitySettings { adaptation: Switch::Off, glare: Switch::Off, ..QualitySettings::default() };
    let mut desc = StageDesc::new(host, gpu, VIEWPORT_FORMAT, quality);
    desc.settings = RenderSettings { msaa: Msaa::X4, temporal: false, ..desc.settings };
    desc
}

/// Makes the stage's content and renderer for the cook in `content` on a worker of the warm-up pool, with each of
/// `packs` mounted and a warm-up of their mesh keys started: what [`ThumbnailView::draw`] polls for.
fn make_off_the_frame(content: &Path, gpu: &Arc<GpuContext>, packs: Vec<String>) -> Making {
    let (sender, made) = mpsc::channel();
    let abandoned = Arc::new(AtomicBool::new(false));
    let (content, gpu, stop) = (content.to_owned(), Arc::clone(gpu), Arc::clone(&abandoned));
    sapphire_jobs::spawn_warm_up(move || {
        let host = Host::with_content_at(&content);
        let desc = thumbnail_desc(&host, &gpu);
        let go_on = || if stop.load(Ordering::Relaxed) { Err("let go".to_owned()) } else { Ok(()) };
        let make = || -> Made {
            let mut content =
                Content::new(&host, desc.character, desc.sky).map_err(|error| error.to_string())?;
            for pack in &packs {
                go_on()?;
                content.mount_pack(pack).map_err(|error| error.to_string())?;
            }
            go_on()?;
            let mut renderer =
                Box::new(Renderer::new(&gpu, desc.format, desc.settings).map_err(|error| error.to_string())?);
            go_on()?;
            let warming = renderer.warm(&content.pipeline_inventory());
            Ok((Box::new(content), renderer, warming))
        };
        hand_over(&sender, make());
    });
    Making { made, arrived: None, warm: false, abandoned }
}

/// Sends `made` to who asked for it. Where they've let go since, it's dropped on a thread of its own, not on this one of
/// the warm-up pool: a renderer waits as it's dropped for the warm-up it started, which a pool of one thread runs next.
fn hand_over<T: Send + 'static>(to: &mpsc::Sender<T>, made: T) {
    let Err(mpsc::SendError(unsent)) = to.send(made) else { return };
    let dropping = std::thread::Builder::new().name("thumbs let go".to_owned()).spawn(move || drop(unsent));
    if let Err(error) = dropping {
        tracing::warn!(%error, "couldn't start a thread to let go of the thumbnails' stage");
    }
}

/// The stage from what the warm-up pool made ([`Stage::new_with_renderer`]), and the warm-ups it waits on: the
/// packs' mesh keys, and what its scene declares.
fn finish_thumbnail_stage(
    host: &Host,
    gpu: &Arc<GpuContext>,
    (content, renderer, packs_warming): (Box<Content>, Box<Renderer>, WarmUpRequest),
) -> Result<(Stage<ViewShow>, Vec<WarmUpRequest>), String> {
    let desc = thumbnail_desc(host, gpu);
    let mut stage = Stage::new_with_renderer(Arc::clone(gpu), desc, content, renderer)
        .map_err(|error| error.to_string())?
        .with_show(ViewShow::default());
    stage.capture_textures = CaptureTextures::Whole;
    let Stage { show, scene, renderer, .. } = &mut stage;
    let declared = renderer.warm(&scene.declared_pipelines(&**show));
    Ok((stage, vec![packs_warming, declared]))
}

/// The thumbnails' stage on the cook in `content`, made as [`ThumbnailView::draw`] makes it, on the warm-up pool,
/// waited on until it's made and warm: for a test, or a tool with no frame to keep.
pub fn stand_thumbnail_stage(
    content: &Path,
    gpu: &Arc<GpuContext>,
    packs: &[String],
) -> Result<Stage<ViewShow>, String> {
    let making = make_off_the_frame(content, gpu, packs.to_vec());
    let (content_made, mut renderer, packs_warming) = (making.made)
        .recv_timeout(WARM_WAIT)
        .map_err(|error| format!("the stage wasn't made: {error}"))??;
    // The packs' warm-up in before the stage's first upload, as a frame takes it.
    let waited = Stopwatch::start();
    wait_warm(&mut renderer, &[packs_warming], &waited)?;
    let made = (content_made, renderer, packs_warming);
    let (mut stage, warming) = finish_thumbnail_stage(&Host::with_content_at(content), gpu, made)?;
    wait_warm(&mut stage.renderer, &warming, &waited)?;
    Ok(stage)
}

/// Takes in `renderer`'s warm-ups until every one of `requests` is warm, for at most [`WARM_WAIT`] since `waited`
/// started.
fn wait_warm(renderer: &mut Renderer, requests: &[WarmUpRequest], waited: &Stopwatch) -> Result<(), String> {
    while !requests.iter().all(|request| renderer.is_warm(*request)) {
        if waited.elapsed() > WARM_WAIT {
            return Err(format!("the stage wasn't warm after {WARM_WAIT:?}"));
        }
        renderer.take_in_warm_up();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    Ok(())
}

/// The mesh `mesh` of pack `pack`, alone at [`STANDS_AT`], drawn whole from above and aside at [`SIZE`] a side.
pub fn draw_thumbnail(stage: &mut Stage<ViewShow>, pack: &str, mesh: AssetId) -> Result<Capture, String> {
    let Stage { scene, content, renderer, gpu, show, .. } = stage;
    // Its pack mounted with nothing laid out, then its bytes held on the CPU before the renderer takes them,
    // which lets go of them once it has: its bounds frame it.
    scene.lay_out_zone(content, pack, &[], renderer, gpu).map_err(|error| error.to_string())?;
    let started = Stopwatch::start();
    let remaining = || READ_WAIT.saturating_sub(started.elapsed());
    let cooked = content.preload_cpu::<Mesh>(mesh, &remaining).map_err(|error| format!("{mesh}: {error}"))?;
    let bounds = cooked.view().streams.bounds.to_native();
    let laid = [LaidOut { mesh, transform: Mat4::from_translation(STANDS_AT) }];
    let layout =
        scene.lay_out_zone(content, pack, &laid, renderer, gpu).map_err(|error| error.to_string())?;
    drop(cooked);
    if !layout.missing.is_empty() {
        return Err(format!("{pack} has no mesh {mesh}"));
    }
    let (min, max) = (Vec3::from(bounds.min), Vec3::from(bounds.max));
    let radius = ((max - min).length() * 0.5).max(0.05);
    let fov_y: f32 = 0.6;
    show.outside = Some(OutsideView {
        focus: STANDS_AT + (min + max) * 0.5,
        yaw: 0.6,
        pitch: 0.45,
        distance: radius / (fov_y * 0.5).sin() * 1.05,
        fov_y,
    });
    let target = stage.target(SIZE, SIZE, wgpu::TextureUsages::COPY_SRC);
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let readback = Readback::new(&stage.gpu, SIZE, SIZE);
    stage
        .render(&view, 1.0, |graph, target| readback.record(graph, target))
        .map_err(|error| error.to_string())?;
    stage.check_gpu().map_err(|error| error.to_string())?;
    let pixels = readback.read(&stage.gpu)?;
    Ok(Capture { width: SIZE, height: SIZE, pixels })
}

/// The index identifies one already size-checked level, possibly far into a large texture tail.
fn read_level(
    input: &mut (impl std::io::Read + std::io::Seek),
    offset: u64,
    level: &mut [u8],
) -> std::io::Result<()> {
    input.seek(std::io::SeekFrom::Start(offset))?;
    input.read_exact(level)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressed_tail_levels_upload_whole_blocks_and_show_only_logical_texels() {
        let format = wgpu::TextureFormat::Bc7RgbaUnormSrgb;
        for (width, height, columns, rows) in
            [(125, 75, 32_u32, 19_u32), (128, 1, 32, 1), (128, 64, 32, 16), (128, 16, 32, 4)]
        {
            let bytes = u64::from(columns * rows * 16);
            let layout = upload_layout(format, width, height, bytes).expect("a valid mip");
            assert_eq!((layout.size.width, layout.size.height), (columns * 4, rows * 4));
            assert_eq!((layout.row_bytes, layout.rows), (columns * 16, rows));
            assert_eq!(layout.uv.max.x * layout.size.width as f32, width as f32);
            assert_eq!(layout.uv.max.y * layout.size.height as f32, height as f32);
            assert!(upload_layout(format, width, height, bytes - 1).is_err());
        }
    }

    #[test]
    #[ignore = "needs a GPU with BC7 support"]
    fn compressed_thumbnail_upload_registers_the_padded_level() {
        let gpu = sapphire_stage::headless_gpu().expect("GPU");
        let mut painter = egui_wgpu::Renderer::new(
            gpu.device(),
            wgpu::TextureFormat::Rgba8Unorm,
            egui_wgpu::RendererOptions::PREDICTABLE,
        );
        let mut view = ThumbnailView::default();
        let file = std::env::temp_dir().join(format!("sapphire_bc7_thumbnail_{}", std::process::id()));
        let vk_format = TextureFormat::Bc7RgbaUnormSrgb.vk_format();
        for (width, height, bytes) in [(125, 75, 32 * 19 * 16), (128, 1, 32 * 16)] {
            std::fs::write(&file, vec![0; bytes]).expect("compressed blocks");
            let subject = Subject::Texture {
                file: file.clone(),
                vk_format,
                width,
                height,
                offset: 0,
                bytes: bytes as u64,
            };
            let shown = view.upload(&gpu, &mut painter, &subject).expect("registered");
            assert!(matches!(shown, Shown::Native(texture) if texture.logical == (width, height)));
        }
        gpu.queue().submit([]);
        gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("uploaded");
        sapphire_stage::gpu_failure(&gpu).expect("valid uploads");
        view.forget(&mut painter);
        std::fs::remove_file(file).expect("cleanup");
    }

    #[test]
    fn the_recent_row_budget_drops_older_textures_and_pending_work() {
        let mut thumbnails = Thumbnails::default();
        let id = |n: usize| AssetId::from_text(&format!("11111111-1111-4111-8111-{n:012x}"));
        for i in 0..RESIDENT {
            thumbnails.touch(id(i));
            thumbnails.states.insert(
                id(i),
                State::Shown(Shown::Native(NativeTexture {
                    id: egui::TextureId::User(i as u64),
                    logical: (1, 1),
                    uv: egui::Rect::ZERO,
                })),
            );
        }
        thumbnails.touch(id(0));
        thumbnails.touch(id(RESIDENT));
        assert!(thumbnails.state(id(0)).is_some());
        assert!(thumbnails.state(id(1)).is_none());
        assert!(thumbnails.evicted.contains(&egui::TextureId::User(1)));
        thumbnails.states.insert(
            id(2),
            State::Waiting(Subject::Mesh {
                pack: "mesh".to_owned(),
                mesh: id(2),
                png: PathBuf::from("2.png"),
            }),
        );
        thumbnails.pending.insert(id(2));
        thumbnails.touch(id(1));
        assert!(thumbnails.pending.is_empty());
        assert!(thumbnails.state(id(2)).is_none());
        assert_eq!(thumbnails.recent.len(), RESIDENT);
        thumbnails.forget_gpu();
        assert!(thumbnails.recent.is_empty());
        assert!(thumbnails.evicted.is_empty());
    }

    /// What waits, as it's dropped, for something the thread it's handed over on does next: a renderer's warm-up, on
    /// a pool of one thread.
    struct WaitsAsItDrops {
        next: mpsc::Receiver<()>,
        came: mpsc::Sender<bool>,
    }

    impl Drop for WaitsAsItDrops {
        fn drop(&mut self) {
            let came = self.next.recv_timeout(std::time::Duration::from_secs(5)).is_ok();
            let _ = self.came.send(came);
        }
    }

    #[test]
    fn what_no_one_takes_is_not_dropped_on_the_thread_that_made_it() {
        let (sender, let_go) = mpsc::channel();
        drop(let_go);
        let (go_on, next) = mpsc::channel();
        let (came, dropped) = mpsc::channel();
        hand_over(&sender, WaitsAsItDrops { next, came });
        let _ = go_on.send(());
        assert_eq!(dropped.recv(), Ok(true), "the drop held up the thread it waits for");
    }

    /// A make let go as its worker hands it over drops a renderer whose warm-up is queued behind that worker, on a
    /// pool of one thread when this test runs alone.
    #[test]
    #[ignore = "needs a GPU and a cook"]
    fn a_make_let_go_as_it_is_handed_over_leaves_the_warm_up_pool_running() {
        let one = sapphire_jobs::JobConfig { warm_up_threads: Some(1), ..Default::default() };
        let config = sapphire_jobs::init(one).config();
        assert_eq!(config, one, "run it alone: another test has started the pools");
        let gpu = Arc::new(sapphire_stage::headless_gpu().expect("a GPU"));
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("the workspace");
        let make =
            || make_off_the_frame(&root.join("target/content/editor"), &gpu, vec!["shared".to_owned()]);
        let made = make().made.recv_timeout(WARM_WAIT).expect("an answer");
        drop(made.expect("made, with its warm-up started"));
        let mut making = make();
        // Let go without the worker told, as when that comes after the last time it looks.
        making.made = mpsc::channel().1;
        // The worker's own hold on the device, and its renderer's, go with them.
        let waited = Stopwatch::start();
        while Arc::strong_count(&gpu) > 1 {
            assert!(
                waited.elapsed().as_secs() < 60,
                "the worker still waits for the warm-up queued behind it"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    #[test]
    fn a_thumbnail_reads_one_indexed_level_and_requires_it_whole() {
        let mut input = std::io::Cursor::new([0, 1, 2, 3, 4, 5, 6, 7]);
        let mut level = [0; 3];
        read_level(&mut input, 2, &mut level).expect("a level");
        assert_eq!(level, [2, 3, 4]);
        assert_eq!(input.position(), 5);
        assert_eq!(
            read_level(&mut input, 6, &mut level).expect_err("truncated").kind(),
            std::io::ErrorKind::UnexpectedEof
        );
    }
}
