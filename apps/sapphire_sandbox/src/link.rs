//! Live link in `dev` builds (M1 A9, `sapphire_livelink`): the desktop pushes packs, documents,
//! shader sources and cvars to the running app, on any platform, and each frame, before loading
//! runs, what came is applied through the paths hot reload takes (`reload.rs`):
//!
//! - a pushed pack is served in place of the app's own and remounted ([`Content::apply_pack`]):
//!   the assets whose bytes changed reload behind their handles, and the push is answered once
//!   their new versions are uploaded, with each one's generation;
//! - a document goes to the owner of the type its envelope names ([`Document`]): the day's
//!   timeline (from the day's own file only, so pushing the default day can't replace the
//!   look-dev stage's), the character light rig presets, the screen effect presets or a running
//!   fight's moves, camera and graph (M2 T2, `tuning.rs`);
//! - shader sources replace those files in the newest sources the renderer was asked for, and
//!   build off the frame thread; the push is answered once the new pipelines are swapped in, the
//!   frame after the first one drawn with them, so the tool's time to the reply is the time until
//!   the edit shows (`shader_edits.rs`);
//! - a cvar is set through the overlay's registry, as the console does;
//! - a graph's trace is what the first character playing it is doing, and its overrides pin a parameter on
//!   each one playing it, presentation only (M6 A9, `tuning.rs`'s `graph_trace` and `override_graph`);
//! - a capture is answered with the next frame the app draws ([`FrameCapture`]): the windowed
//!   app draws that frame into a texture it reads back instead of its surface, and the offscreen
//!   `--offscreen` mode into one beside its own target. The PNG is compressed on a thread of its
//!   own. A minimized window has no frame to capture, so the capture is refused
//!   ([`CaptureRequest::start`]).
//!
//! Whatever is refused (a document that doesn't parse, shaders that don't compile, a pack the
//! asset server won't mount) keeps what it had; the tool hears why, and the overlay's stats panel
//! lists it.
//!
//! On by default in `dev` builds that a person drives (the window, `--offscreen`), listening on the loopback
//! interface (127.0.0.1:7811), which the desktop, the iOS Simulator and USB forwards reach; `--live-link` listens
//! elsewhere, dials a tool (`connect=<addr>`, behind `adb reverse`) or turns it off. A capture, a bench or a contact
//! sheet listens only where `--live-link` says (M6 line 51): one listening there took whatever any tool on the
//! machine pushed, an editor's test or another checkout's run, into what a golden draws or a bench times.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sapphire_assets::AssetChange;
use sapphire_core::cvar::CvarRegistry;
use sapphire_debug::LiveLinkStatus;
use sapphire_livelink::protocol::{
    AudioReport, Capture, DeviceStatus, MAX_CAPTURE, MoveAttempt, PushedPackStatus, ReplyBody, SourceFile,
    TerrainApplied, TerrainEdit,
};
use sapphire_livelink::{
    LinkMode, LiveLink, LivePacks, Push, ReloadTracker, Responder, capture_refusal, list_cvars, set_cvar,
};
use sapphire_platform::{App as _, DeviceClass, Os, SystemInfo};
use sapphire_render::graph::{FrameGraph, TextureId};
use sapphire_render::{Renderer, ShaderFile};
use sapphire_rhi::{GpuContext, wgpu};
use sapphire_time::Stopwatch;

use crate::LOG_TARGET;
use crate::app::SandboxApp;
use crate::capture::{compress, readback_fits};
use crate::options::{LiveLinkChoice, LiveLinkOption};
use crate::shader_edits::{Origin, ShaderEdits};
use game_combat::combat::Combat;
use game_combat::fight::Fight;
use game_combat::tuning::{
    Document, DocumentFrame, DocumentHost, LiveTuning, Reloaded, attempts, error_chain, graph_trace,
    override_graph,
};
use sapphire_stage::Readback;
use sapphire_stage::audio::live::LiveAudio;
use sapphire_stage::content::Content;
use sapphire_stage::scene::Scene;

/// How many refusals the overlay lists.
const SHOWN_ERRORS: usize = 4;
/// The most pushes applied in one frame; the rest wait for the next, so a tool sending many can't
/// hold a frame.
const PUSHES_PER_FRAME: usize = 4;
/// The most captures waiting for a frame; they share it. More are refused, so a tool asking
/// while nothing draws (the app in the background) can't grow the list.
const WAITING_CAPTURES: usize = 8;

/// The most audio reports waiting for the frame's audio (M6 U12b), as [`WAITING_CAPTURES`] for captures.
const WAITING_AUDIO: usize = 8;

/// Why a capture, a bench or a contact sheet has no link when `--live-link` doesn't ask for one (M6 line 51), in its
/// log and on the overlay.
const UNASKED: &str = "a capture, a bench or a contact sheet listens only where --live-link says";

/// Live link's state in the app.
pub(crate) struct Link {
    link: Option<LiveLink>,
    /// Where it listens or dials, or why it is off.
    state: String,
    tracker: ReloadTracker,
    /// The app, its platform and its cook, for the status.
    app: String,
    platform: String,
    cook: &'static str,
    /// The last refusals, newest last.
    errors: Vec<String>,
    /// Captures waiting for the next frame drawn.
    captures: Vec<Responder>,
    /// Audio reports waiting for the frame's audio update (M6 U12b): [`Self::serve_audio`] answers them.
    audio_asks: Vec<Responder>,
    /// A disk or pushed pack landed since the last [`Self::serve_audio`], which adds again what it changed in the mixer.
    audio_pack_landed: bool,
    /// Terrain pushes taken (M6 W14b), with the tiles they gave the renderer and the colliders they swapped.
    terrain: TerrainApplied,
    terrain_pushes: u32,
    /// The colliders the arena's own world swapped, for pushes and for held tiles, the times a fight or an arena
    /// took the stage's held tiles, and the grass chunks pushes placed again: the fight's and the stage's counts,
    /// read each frame (M6 W14d).
    terrain_arena: u32,
    terrain_held: u32,
    terrain_grass: u32,
    /// Holds the readback/encoder slot through reply enqueueing. Pending replies and socket writes
    /// retain separate live-link request permits.
    encoding: Arc<AtomicBool>,
}

/// What applying pushes reads and changes, once a frame.
pub(crate) struct LinkFrame<'a> {
    pub content: &'a mut Content,
    pub renderer: &'a mut Renderer,
    pub gpu: &'a GpuContext,
    pub scene: &'a mut Scene,
    pub fight: &'a mut Fight,
    pub tuning: &'a mut LiveTuning,
    pub host: &'a mut dyn DocumentHost,
    pub cvars: &'a CvarRegistry,
    pub shaders: &'a mut ShaderEdits,
    /// Frames since the app started, and the last one's length.
    pub frame: u64,
    pub frame_time: Duration,
}

impl Link {
    /// Starts taking connections as `choice` says (`Options::live_link_choice`: `--live-link`'s word, or the
    /// loopback interface's default port in a run a person drives, or none in a capture, a bench or a contact
    /// sheet), serving pushed packs through `packs`, and writes where it listens to `address` once it does
    /// (`--live-link-address`). If it can't listen, it says why and stays off: the app runs on. `Err` only when it
    /// was asked for its address and can't listen or say where: whoever asked is waiting for it, and sees an app
    /// that didn't start, with its log, rather than waiting on.
    pub fn start(
        choice: LiveLinkChoice,
        address: Option<&Path>,
        packs: Arc<LivePacks>,
        info: &SystemInfo,
    ) -> Result<Self, String> {
        let metadata = SandboxApp::METADATA;
        let platform = match info.os {
            Os::Windows => "Windows",
            Os::MacOs => "macOS",
            Os::Linux => "Linux",
            Os::Ios if info.is_emulator => "iOS (Simulator)",
            Os::Ios => "iOS",
            Os::Android if info.is_emulator => "Android (emulator)",
            Os::Android => "Android",
        };
        let mut link = Self {
            link: None,
            state: String::new(),
            tracker: ReloadTracker::default(),
            app: format!("{} {}", metadata.name, metadata.version),
            platform: platform.to_owned(),
            // The pipeline's cooks: desktop for desktops, mobile for phones and tablets.
            cook: match info.device_class {
                DeviceClass::Desktop => "desktop",
                DeviceClass::Mobile => "mobile",
            },
            errors: Vec::new(),
            captures: Vec::new(),
            audio_asks: Vec::new(),
            audio_pack_landed: false,
            terrain: TerrainApplied::default(),
            terrain_pushes: 0,
            terrain_arena: 0,
            terrain_held: 0,
            terrain_grass: 0,
            encoding: Arc::default(),
        };
        let mode = match choice {
            LiveLinkChoice::Given(LiveLinkOption::Off) => {
                link.state = "off (--live-link off)".to_owned();
                return Ok(link);
            }
            LiveLinkChoice::Unasked => {
                link.state = format!("off ({UNASKED})");
                tracing::info!(target: LOG_TARGET, "live link off: {UNASKED}");
                return Ok(link);
            }
            LiveLinkChoice::Given(LiveLinkOption::Listen(address)) => LinkMode::Listen(address),
            LiveLinkChoice::Given(LiveLinkOption::Connect(address)) => LinkMode::Connect(address),
            LiveLinkChoice::Loopback => LinkMode::LOOPBACK,
        };
        match LiveLink::start(mode, packs) {
            Ok(started) => {
                link.state = match mode {
                    LinkMode::Listen(_) => format!("listening on {}", started.address()),
                    LinkMode::Connect(address) => format!("dialing {address}"),
                };
                if let Some(file) = address {
                    write_address(file, started.address())?;
                }
                link.link = Some(started);
            }
            Err(error) if address.is_some() => {
                return Err(format!("live link can't listen ({mode:?}): {error}"));
            }
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, ?mode, %error, "live link off");
                link.state = format!("off: {error}");
            }
        }
        Ok(link)
    }

    /// Applies what was pushed since the last frame, and answers pushed packs whose reloads
    /// landed; `changes` are the asset server's since the last frame. Allocates nothing while
    /// nothing came.
    pub fn update(&mut self, changes: &[AssetChange], frame: LinkFrame<'_>) {
        self.tracker.record(changes);
        let stats = frame.fight.live_terrain_stats();
        (self.terrain_arena, self.terrain_held) = (stats.arena_colliders, stats.held_taken);
        self.terrain_grass = frame.content.grass_placed_again();
        let Some(link) = &self.link else { return };
        let LinkFrame {
            content,
            renderer,
            gpu,
            scene,
            fight,
            tuning,
            host,
            cvars,
            shaders: edits,
            frame,
            frame_time,
        } = frame;
        for push in std::iter::from_fn(|| link.poll()).take(PUSHES_PER_FRAME) {
            profiling::scope!("live link");
            match push {
                Push::Status { reply } => {
                    let counters = link.counters();
                    reply.reply(ReplyBody::Status(DeviceStatus {
                        app: self.app.clone(),
                        platform: self.platform.clone(),
                        cook: self.cook.to_owned(),
                        frame,
                        frame_time_us: u32::try_from(frame_time.as_micros()).unwrap_or(u32::MAX),
                        assets: content.stats().into(),
                        generations: self.tracker.generations().to_vec(),
                        applied: counters.applied,
                        refused: counters.refused,
                        received: counters.received,
                        pushed_packs: content
                            .live_packs()
                            .pushed()
                            .into_iter()
                            .map(|(name, len)| PushedPackStatus { name, len })
                            .collect(),
                        documents: tuning.documents_for(fight.combat.as_ref(), content.stock_inputs_locked()),
                        stock_inputs_locked: content.stock_inputs_locked(),
                        shader_files: ShaderFile::ALL
                            .into_iter()
                            .map(|file| file.file_name().to_owned())
                            .collect(),
                        attempts: fight_attempts(fight.combat.as_ref(), scene),
                    }));
                }
                Push::Cvar { name, value, reply } => match set_cvar(cvars, &name, &value) {
                    ReplyBody::Error(error) => {
                        refuse(&mut self.errors, reply, format!("cvar {name}: {error}"))
                    }
                    set => {
                        tracing::info!(target: LOG_TARGET, ?set, "live link set a cvar");
                        reply.reply(set);
                    }
                },
                Push::Cvars { reply } => reply.reply(list_cvars(cvars)),
                Push::Document { origin, type_name, text, reply } => {
                    let Some(document) = Document::of_type(&type_name) else {
                        let error = format!("{origin}: the app has no document of type `{type_name}`");
                        refuse(&mut self.errors, reply, error);
                        continue;
                    };
                    let frame = DocumentFrame {
                        content: &mut *content,
                        renderer: &mut *renderer,
                        gpu,
                        scene: &mut *scene,
                        fight: &mut *fight,
                        tuning: &mut *tuning,
                        host: &mut *host,
                    };
                    match document.apply(&origin, &text, frame) {
                        Ok(replaced) => {
                            tracing::info!(target: LOG_TARGET, origin, "live link replaced the {replaced}");
                            reply.reply(ReplyBody::DocumentApplied { owner: replaced });
                        }
                        Err(error) => refuse(&mut self.errors, reply, format!("{origin}: {error}")),
                    }
                }
                Push::Script { origin, source, reply } => {
                    match tuning.script(&origin, &source, fight.combat.as_mut()) {
                        Ok(reloaded) => {
                            let changed = reloaded == Reloaded::Replaced;
                            tracing::info!(target: LOG_TARGET, origin, changed, "live link pushed a script");
                            reply.reply(ReplyBody::ScriptApplied { changed });
                        }
                        Err(error) => refuse(&mut self.errors, reply, format!("{origin}: {error}")),
                    }
                }
                Push::Shaders { files, reply } => {
                    if let Err(error) = shaders(&files, renderer, edits, reply) {
                        self.errors.push(error);
                    }
                }
                Push::Pack { pack, reply } => {
                    let (name, received) = (pack.name().to_owned(), pack.received());
                    let stopwatch = Stopwatch::start();
                    match content.apply_pack(pack) {
                        Ok(outcome) => {
                            tracing::info!(
                                target: LOG_TARGET,
                                pack = name,
                                received,
                                mounted = outcome.mounted,
                                changed = outcome.changed,
                                removed = outcome.removed,
                                reloading = outcome.reloading,
                                elapsed = ?stopwatch.elapsed(),
                                "live link pushed a pack"
                            );
                            self.tracker.track(reply, outcome);
                            self.audio_pack_landed = true;
                        }
                        Err(error) => {
                            let message = format!("pack {name:?}: {}", error_chain(&error));
                            tracing::warn!(target: LOG_TARGET, error = message, "live link refused a push");
                            self.errors.push(message.clone());
                            reply.refuse_pack(error, message);
                        }
                    }
                }
                Push::GraphTrace { graph, reply } => {
                    match graph_trace(&graph, &fight.show, scene, content.character_kind()) {
                        Ok(trace) => reply.reply(ReplyBody::GraphTrace(trace)),
                        Err(error) => refuse(&mut self.errors, reply, format!("{graph}: {error}")),
                    }
                }
                Push::GraphOverride { graph, set, reply } => {
                    let set = set.as_ref().map(|(parameter, value)| (parameter.as_str(), *value));
                    match override_graph(&graph, set, &fight.show, scene, content.character_kind()) {
                        Ok(characters) => {
                            tracing::info!(target: LOG_TARGET, graph, ?set, characters, "live link overrode a graph");
                            reply.reply(ReplyBody::GraphOverridden { characters });
                        }
                        Err(error) => refuse(&mut self.errors, reply, format!("{graph}: {error}")),
                    }
                }
                Push::Capture { reply } if self.captures.len() < WAITING_CAPTURES => {
                    self.captures.push(reply)
                }
                Push::Capture { reply } => {
                    reply.refuse(format!("{WAITING_CAPTURES} captures wait for a frame already"))
                }
                Push::Terrain { edit, reply } => match terrain(&edit, content, renderer, fight, scene) {
                    Ok((applied, arena)) => {
                        self.terrain_pushes += 1;
                        self.terrain.tiles += applied.tiles;
                        self.terrain.colliders += applied.colliders;
                        tracing::info!(
                            target: LOG_TARGET,
                            zone = %edit.zone,
                            tiles = applied.tiles,
                            colliders = applied.colliders,
                            arena,
                            pushes = self.terrain_pushes,
                            "live link took a terrain edit"
                        );
                        reply.reply(ReplyBody::TerrainApplied(applied));
                    }
                    Err(error) => refuse(&mut self.errors, reply, format!("terrain: {error}")),
                },
                Push::Audio { reply } if self.audio_asks.len() < WAITING_AUDIO => self.audio_asks.push(reply),
                Push::Audio { reply } => {
                    reply.refuse(format!("{WAITING_AUDIO} audio reports wait for a frame already"))
                }
            }
        }
        if self.tracker.waiting() {
            self.tracker.settle(&content.stats());
        }
        let excess = self.errors.len().saturating_sub(SHOWN_ERRORS);
        self.errors.drain(..excess);
    }

    /// A successful disk remount uses the same once-per-frame comparison as a pack push.
    pub fn disk_pack_changed(&mut self) {
        self.audio_pack_landed = true;
    }

    /// The frame's audio, after its update (M6 U12b): adds again what a pack landed since the last call
    /// changed in the mixer, notes the cooked hashes of what the mixer holds that it hasn't yet (what the next pack is
    /// compared with), and answers the audio reports asked for. An app with no audio answers each with an empty
    /// report. Nothing allocates but a report.
    pub fn serve_audio(
        &mut self,
        audio: Option<&mut dyn LiveAudio>,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) {
        let landed = std::mem::take(&mut self.audio_pack_landed);
        let Some(audio) = audio else {
            for reply in self.audio_asks.drain(..) {
                reply.reply(ReplyBody::Audio(AudioReport::default()));
            }
            return;
        };
        if landed {
            match audio.reload_changed(content, renderer, gpu) {
                Ok(reloaded) if !reloaded.is_empty() => {
                    tracing::info!(target: LOG_TARGET, ?reloaded, "a pack changed the mixer's audio");
                }
                Ok(_) => {}
                Err(error) => self.errors.push(format!("a pack's audio: {error}")),
            }
        } else {
            audio.note_new(content);
        }
        if !self.audio_asks.is_empty() {
            let report = audio.report();
            for reply in self.audio_asks.drain(..) {
                reply.reply(ReplyBody::Audio(report.clone()));
            }
        }
    }

    /// Takes in the errors of shader pushes that failed to build, which their replies refused.
    pub fn shaders_refused(&mut self, errors: &mut Vec<String>) {
        self.errors.append(errors);
        let excess = self.errors.len().saturating_sub(SHOWN_ERRORS);
        self.errors.drain(..excess);
    }

    /// The captures waiting for a frame, if any. Allocates nothing while none wait.
    pub fn take_capture(&mut self) -> Option<CaptureRequest> {
        if self.captures.is_empty() {
            return None;
        }
        let replies = std::mem::take(&mut self.captures);
        let Some(permit) = CapturePermit::acquire(self.encoding.clone()) else {
            for reply in replies {
                reply.refuse("a capture is still being encoded".to_owned());
            }
            return None;
        };
        Some(CaptureRequest { replies, permit })
    }

    /// What the overlay shows.
    pub fn status(&self) -> LiveLinkStatus<'_> {
        let counters = self.link.as_ref().map(LiveLink::counters).unwrap_or_default();
        LiveLinkStatus {
            state: &self.state,
            connections: counters.connections,
            applied: counters.applied,
            refused: counters.refused,
            received: counters.received,
            terrain_pushes: self.terrain_pushes,
            terrain_tiles: self.terrain.tiles,
            terrain_colliders: self.terrain.colliders,
            terrain_arena_colliders: self.terrain_arena,
            terrain_held_taken: self.terrain_held,
            terrain_grass_chunks: self.terrain_grass,
            errors: &self.errors,
        }
    }
}

/// A frame of a brush's strokes, pushed (M6 W14b): the zone on stage's tiles as the renderer draws them, each
/// written alone from the next frame on, then the fight's collision world, between steps, so the next step meets
/// the new ground, and the arena's own, which feet, the camera, footsteps and falls read (M6 W14d): returns what it
/// answers, and the colliders the arena's world swapped (the fight counts them too). A replay refuses before
/// anything changes: it plays what it recorded. A recording ends its file at the edit. The zone's grass places
/// again where the push changed it, and footsteps' layers and a zone walk's prints read it (M6 W14c); navigation
/// keeps the cook's ground.
fn terrain(
    edit: &TerrainEdit,
    content: &mut Content,
    renderer: &mut Renderer,
    fight: &mut Fight,
    scene: &mut Scene,
) -> Result<(TerrainApplied, u32), String> {
    if fight.combat.as_ref().is_some_and(Combat::is_replay) {
        return Err("a replay plays what it recorded: it takes no live edits".to_owned());
    }
    let cells = content.edit_terrain(edit, renderer)?;
    // The arena gives its copy of the layers back first, so the scene lays the push in place rather than copying them.
    // A stage holding no layers hands the arena back its own.
    let held = fight.show.arena_mut().and_then(|arena| arena.take_ground_layers(None));
    let layers = scene.follow_terrain_push(content).or(held);
    if let Some(arena) = fight.show.arena_mut() {
        let _ = arena.take_ground_layers(layers);
    }
    let (colliders, arena) = fight.edit_terrain(scene, &cells)?;
    Ok((TerrainApplied { tiles: cells.len() as u32, colliders }, arena))
}

/// What the fight's fighters are playing, for the status.
fn fight_attempts(combat: Option<&Combat>, scene: &Scene) -> Vec<MoveAttempt> {
    let combat = combat.into_iter().flat_map(|combat| attempts(combat.simulation(), combat.cast()));
    let show = scene.graph_show().into_iter().flat_map(|show| attempts(show.simulation(), show.cast()));
    combat.chain(show).collect()
}

/// Asks `renderer` to build its programs with pushed `files` in place of theirs, all or none, on
/// top of the newest sources asked for; `edits` answers once they are swapped in, or with why
/// they weren't. Returns the refusal of a file the renderer doesn't have, answered at once.
fn shaders(
    files: &[SourceFile],
    renderer: &mut Renderer,
    edits: &mut ShaderEdits,
    reply: Responder,
) -> Result<(), String> {
    let mut sources = edits.base(renderer);
    for file in files {
        let Some(shader) = ShaderFile::from_file_name(&file.name) else {
            let error = format!("the renderer has no shader file {:?}", file.name);
            reply.refuse(error.clone());
            return Err(error);
        };
        sources.set(shader, file.text.clone());
    }
    let files = files.iter().map(|file| file.name.as_str()).collect::<Vec<_>>().join(", ");
    edits.request(renderer, sources, Origin::LiveLink { files, reply });
    Ok(())
}

/// What to say of pack `name`, rewritten on disk, when `packs` serves a push of it in place of the
/// file (review DV-11), or nothing when it serves the file.
pub(crate) fn cook_not_in_use(packs: &LivePacks, name: &str) -> Option<String> {
    packs.pushed().iter().any(|(pushed, _)| pushed == name).then(|| {
        format!(
            "pack {name:?}: its file changed, but that version isn't in use: live link's push is \
             served until another push or a restart"
        )
    })
}

/// Refuses a push with `error`, which the overlay lists.
fn refuse(errors: &mut Vec<String>, reply: Responder, error: String) {
    tracing::warn!(target: LOG_TARGET, error, "live link refused a push");
    errors.push(error.clone());
    reply.refuse(error);
}

/// Captures live link asked for, which the next frame drawn answers ([`FrameCapture`]).
pub(crate) struct CaptureRequest {
    replies: Vec<Responder>,
    permit: CapturePermit,
}

/// A single frame's capacity, released on every completion or cancellation path.
struct CapturePermit(Arc<AtomicBool>);

impl CapturePermit {
    fn acquire(active: Arc<AtomicBool>) -> Option<Self> {
        active.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).ok()?;
        Some(Self(active))
    }
}

impl Drop for CapturePermit {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl CaptureRequest {
    pub fn refuse(self, error: String) {
        for reply in self.replies {
            reply.refuse(error.clone());
        }
    }

    /// Starts drawing the captures into a `size` frame in `format`. A frame with no pixels (a
    /// minimized window's) has nothing to capture, and one past the device's largest buffer can't
    /// be read back: they are all refused, and there is `None`.
    pub fn start(
        self,
        gpu: &GpuContext,
        size: (u32, u32),
        format: wgpu::TextureFormat,
    ) -> Option<FrameCapture> {
        let limits = gpu.device().limits();
        let refusal = capture_refusal(size)
            .or_else(|| {
                (size.0 > limits.max_texture_dimension_2d || size.1 > limits.max_texture_dimension_2d)
                    .then(|| "the capture is larger than the device's texture limit".to_owned())
            })
            .or_else(|| {
                (!matches!(
                    format,
                    wgpu::TextureFormat::Rgba8Unorm
                        | wgpu::TextureFormat::Rgba8UnormSrgb
                        | wgpu::TextureFormat::Bgra8Unorm
                        | wgpu::TextureFormat::Bgra8UnormSrgb
                ))
                .then(|| "the capture needs an 8-bit RGBA or BGRA target".to_owned())
            })
            .or_else(|| readback_fits(size.0, size.1, limits.max_buffer_size).err());
        let Some(error) = refusal else {
            return Some(FrameCapture::new(gpu, size, format, self));
        };
        tracing::warn!(target: LOG_TARGET, error, "live link refused a capture");
        self.refuse(error);
        None
    }
}

/// A frame drawn for [`CaptureRequest`]s: into a texture of its own, the size and format of
/// the frame the app would otherwise draw, which is read back once the frame has run.
pub(crate) struct FrameCapture {
    request: CaptureRequest,
    view: wgpu::TextureView,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    readback: Readback,
}

impl FrameCapture {
    /// A `size` frame, with no side of 0, in `format`, an 8-bit RGBA or BGRA format as surfaces
    /// and offscreen targets are.
    fn new(gpu: &GpuContext, size: (u32, u32), format: wgpu::TextureFormat, request: CaptureRequest) -> Self {
        let (width, height) = size;
        let texture = gpu.device().create_texture(&wgpu::TextureDescriptor {
            label: gpu.label("live link capture"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Self { request, view, size, format, readback: Readback::new(gpu, width, height) }
    }

    /// What the frame draws into, in place of the surface's image or the offscreen target.
    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Adds the copy of the frame's `target` (this capture's [`Self::view`]) for reading back,
    /// after every pass that draws it.
    pub fn record<'f>(&'f self, graph: &mut FrameGraph<'f>, target: TextureId) {
        self.readback.record(graph, target);
    }

    /// Propagate a failed submission to every waiting client and release the encoder slot.
    pub fn refuse(self, error: &impl std::fmt::Display) {
        // A fatal render error drops the link immediately after this call.
        Responder::refuse_before_shutdown(
            self.request.replies,
            &format!("capture failed: {error}"),
            Duration::from_millis(250),
        );
    }

    /// Once frame number `frame` (as the status counts them) has been submitted: reads it back,
    /// waiting for the GPU, and answers the captures from a thread of its own, which compresses
    /// the PNG.
    pub fn finish(self, gpu: &GpuContext, frame: u64) {
        let Self {
            request: CaptureRequest { replies, permit }, size: (width, height), format, readback, ..
        } = self;
        let read = readback.read(gpu).and_then(|pixels| {
            if gpu.is_lost() {
                return Err("the GPU device was lost".to_owned());
            }
            if let Some(error) = gpu.first_error() {
                return Err(error.to_owned());
            }
            Ok(pixels)
        });
        let mut pixels = match read {
            Ok(pixels) => pixels,
            Err(error) => {
                for reply in replies {
                    reply.refuse(format!("the frame couldn't be read back: {error}"));
                }
                return;
            }
        };
        if matches!(format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb) {
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
        }
        // Keep ownership available on spawn failure so every accepted request gets a reply.
        let job = Arc::new(Mutex::new(Some((replies, pixels, permit))));
        let worker = job.clone();
        let spawned = std::thread::Builder::new().name("sapphire-capture".into()).spawn(move || {
            let (replies, pixels, _permit) = worker.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
                .take().expect("one worker takes the capture");
            let stopwatch = Stopwatch::start();
            match compress(width, height, pixels, MAX_CAPTURE) {
                Ok((halved, png)) => {
                    tracing::info!(target: LOG_TARGET, frame, width, height, halved, bytes = png.len(), elapsed = ?stopwatch.elapsed(), "live link captured a frame");
                    let captured = |png| ReplyBody::Captured(Capture { frame, width, height, halved, png });
                    // The last reply takes the PNG itself, so the usual single capture copies nothing.
                    let mut replies = replies;
                    let last = replies.pop();
                    for reply in replies {
                        reply.reply(captured(png.clone()));
                    }
                    if let Some(reply) = last {
                        reply.reply(captured(png));
                    }
                }
                Err(error) => {
                    for reply in replies {
                        reply.refuse(format!("the frame couldn't be compressed: {error}"));
                    }
                }
            }
        });
        if let Err(error) = spawned {
            let job = job.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
            if let Some((replies, _, _permit)) = job {
                for reply in replies {
                    reply.refuse(format!("the capture worker couldn't start: {error}"));
                }
            }
        }
    }
}

/// Writes the address live link listens at to `file`, through a temporary beside it and a rename, so whoever
/// waits for it reads the whole address or nothing: the editor's Play in game (M6 T19), which starts the app on
/// a port the OS picks.
fn write_address(file: &Path, address: SocketAddr) -> Result<(), String> {
    use std::io::Write as _;
    use std::sync::atomic::AtomicU64;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if file.file_name().is_none() {
        return Err(format!("--live-link-address {} needs a file name", file.display()));
    }
    let failed = |error| format!("--live-link-address {}: {error}", file.display());
    loop {
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let temporary = file.with_added_extension(format!("{}.{serial}.partial", std::process::id()));
        let mut output = match std::fs::File::create_new(&temporary) {
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            result => result.map_err(failed)?,
        };
        let written = write!(output, "{address}");
        drop(output);
        if let Err(error) = written.and_then(|()| std::fs::rename(&temporary, file)) {
            let _ = std::fs::remove_file(temporary);
            return Err(failed(error));
        }
        return Ok(());
    }
}

/// They need a GPU: run them with
/// `cargo test -p sapphire_sandbox --features dev --lib -- --ignored link::`.
#[cfg(test)]
mod gpu_tests {
    use std::net::SocketAddr;

    use sapphire_assets::MemoryPackSource;
    use sapphire_livelink::{Client, LinkError};
    use sapphire_rhi::{GpuContextDesc, GpuInstance, GpuInstanceDesc};

    use super::*;

    /// What a tool hears when the app takes its capture request and starts it at `size`.
    fn capture_at(gpu: &GpuContext, size: (u32, u32)) -> Result<(), LinkError> {
        let packs = Arc::new(LivePacks::new(MemoryPackSource::new()));
        let link =
            LiveLink::start(LinkMode::Listen(SocketAddr::from(([127, 0, 0, 1], 0))), packs).expect("a link");
        let address = link.address();
        let tool = std::thread::spawn(move || Client::connect(address).expect("a device").capture());
        let reply = loop {
            if let Some(Push::Capture { reply }) = link.poll() {
                break reply;
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        let request = CaptureRequest {
            replies: vec![reply],
            permit: CapturePermit::acquire(Arc::default()).expect("available"),
        };
        assert!(request.start(gpu, size, wgpu::TextureFormat::Rgba8UnormSrgb).is_none());
        tool.join().expect("the tool's thread").map(|_| ())
    }

    /// A capture of a minimized window (review PN-2): a zero-size texture would be a validation
    /// error, which panics in debug builds, rather than the refusal the tool hears.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_capture_with_no_pixels_is_refused() {
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        for size in [(0, 0), (0, 720)] {
            let error = capture_at(&gpu, size).expect_err("a refusal").to_string();
            assert!(error.contains("minimized"), "{size:?}: {error}");
        }
    }
}

/// They need no GPU, but compile only in `dev` builds, which CI tests in its GPU job: run them
/// with `cargo test -p sapphire_sandbox --features dev --lib -- --ignored link::`.
#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use sapphire_assets::pack::{Codec, PackAsset, write_pack};
    use sapphire_assets::{AssetBudgets, AssetId, AssetKind, AssetServer, MemoryPackSource};
    use sapphire_livelink::Client;

    use super::*;

    /// Whoever asked where the link listens hears why it can't say, as the app's start failing.
    #[test]
    fn an_address_that_cant_be_written_is_an_error() {
        let address = SocketAddr::from(([127, 0, 0, 1], 7811));
        let why = write_address(Path::new("no/such/folder/link.address"), address).expect_err("no folder");
        assert!(why.contains("--live-link-address"), "{why}");
        let folder = std::env::temp_dir().join(format!("sapphire_sandbox_address_{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("link.address");
        let neighbor = file.with_extension("partial");
        std::fs::write(&neighbor, "another launch").unwrap();
        write_address(&file, address).expect("written");
        assert_eq!(std::fs::read_to_string(&neighbor).unwrap(), "another launch");
        let directory = folder.join("directory");
        std::fs::create_dir(&directory).unwrap();
        assert!(write_address(&directory, address).is_err());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 3);
        assert_eq!(std::fs::read_to_string(&file).expect("there"), "127.0.0.1:7811");
        std::fs::remove_dir_all(folder).expect("cleaned up");
    }

    #[test]
    fn capture_capacity_includes_work_until_completion() {
        let active = Arc::default();
        let permit = CapturePermit::acquire(Arc::clone(&active)).expect("first frame");
        assert!(CapturePermit::acquire(Arc::clone(&active)).is_none());
        drop(permit);
        assert!(CapturePermit::acquire(active).is_some());
    }

    #[test]
    fn a_pushed_pack_changed_on_disk_is_told_of() {
        let packs = Arc::new(LivePacks::new(MemoryPackSource::new()));
        let mut server = AssetServer::new(packs.clone(), AssetBudgets::DESKTOP);
        assert_eq!(cook_not_in_use(&packs, "shared"), None, "the app reads its own file");

        let mode = LinkMode::Listen(SocketAddr::from(([127, 0, 0, 1], 0)));
        let link = LiveLink::start(mode, packs.clone()).expect("a link");
        let address = link.address();
        let id = AssetId::from_bytes([1; 16]);
        let asset = PackAsset::encode(id, AssetKind::Rig, Codec::Lz4, b"a rig", Vec::new(), 3).unwrap();
        let bytes = write_pack(vec![asset]).unwrap();
        let tool = std::thread::spawn(move || {
            Client::connect(address).expect("a device").push_pack("shared", &bytes)
        });
        let (pack, reply) = loop {
            if let Some(Push::Pack { pack, reply }) = link.poll() {
                break (pack, reply);
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        let outcome = pack.apply(&packs, &mut server).expect("served");
        reply.reply(ReplyBody::PackApplied(outcome));
        tool.join().expect("the tool's thread").expect("the push");

        let warning = cook_not_in_use(&packs, "shared").expect("the push is what the app reads");
        assert!(warning.contains("\"shared\"") && warning.contains("live link's push"), "{warning}");
        assert_eq!(cook_not_in_use(&packs, "zone"), None, "another pack is read from its file");
    }
}
