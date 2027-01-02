//! A stage: a GPU, cooked content and a scene, stepped and drawn. It's what turns a simulation and a
//! pack into a frame the renderer can draw, so an app, a game and the editor's viewport share one.
//!
//! It owns [`Scene`] (the ECS world, the fixed-step systems and what extracts a `FramePacket`), [`Content`]
//! (the asset server and what it uploaded) and [`Stage`], which holds them with a renderer on one device.
//! It owns no window, no command line, no main loop and no dev panel: those are the app's. What a frame draws
//! into is the caller's too. It also holds process setup ([`AppStartup`]) and worker starts ([`worker_starts`], M6 J3),
//! which the game and the sandbox share.
//!
//! # A frame
//!
//! ```no_run
//! use sapphire_platform::{AppInitError, Platform};
//! use sapphire_render::quality::QualitySettings;
//! use sapphire_rhi::wgpu;
//! use sapphire_stage::{Readback, Stage, StageDesc, headless_gpu};
//!
//! fn one_frame(platform: &Platform) -> Result<Vec<u8>, AppInitError> {
//!     const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
//!     let gpu = headless_gpu()?;
//!     let desc = StageDesc::new(platform.host(), &gpu, FORMAT, QualitySettings::default());
//!     let mut stage = Stage::new(platform.host(), gpu, desc)?;
//!     for _ in 0..60 {
//!         stage.step();
//!     }
//!     let target = stage.target(640, 360, wgpu::TextureUsages::COPY_SRC);
//!     let view = target.create_view(&wgpu::TextureViewDescriptor::default());
//!     let readback = Readback::new(&stage.gpu, 640, 360);
//!     stage.render_capture_frame(&view, 1.0, Some(&readback))?;
//!     stage.check_gpu()?;
//!     readback.read(&stage.gpu).map_err(AppInitError::msg)
//! }
//! ```
//!
//! **A window:** make the instance, the surface and `GpuContext::new(&instance, &desc, Some(&surface))`
//! yourself, give [`StageDesc`] the surface's format, and pass [`Stage::render`] the acquired image's view.
//! Nothing here reads a clock or asks for a surface.
//!
//! **With no loop:** a tool that isn't on the platform's loop names its content with
//! [`Host::with_content_at`](sapphire_platform::Host::with_content_at), and can share its device: a stage takes an
//! `Arc<GpuContext>` as well as a context, and drawing into a view of any size is all it asks of a frame. A lost
//! device takes the stage, so it's made again on the next one. The editor's viewport is this.
//!
//! **What it shows** is placed on [`Stage::scene`], before the first step, and what plays there is a
//! [`SceneShow`] of the caller's, in [`Stage::show`] by [`Stage::with_show`]. `apps/sapphire_sandbox`'s
//! `offscreen.rs` is every scene it can hold, flag by flag.
//!
//! **Tools:** [`FrameHooks`] on [`Stage::with_hooks`], for what a development build draws over a frame or swaps
//! in before it loads. The `dev` feature adds live tuning (`tuning`), and the packs live link pushes to
//! [`Content`]: an app's own `dev` turns it on.
//!
//! # What a game holds
//!
//! The fight and its HUD are `game_combat`'s and `game_ui`'s (M3 S2), on these seams:
//!
//! - **What plays** is a [`SceneShow`], which the caller owns and passes in: the stage calls it at each of a
//!   frame's points. It knows nothing of who's fighting or how many.
//! - **What loads:** the caller holds its own assets by [`Content::hold`] and reads them by [`Content::read`], and
//!   [`Content::load_graph_of`] keys a graph by a [`content::GraphKey`] the game names. A recolor is an
//!   [`content::UploadWatcher`].
//! - **Who's playable:** a playable kind's cooked document says what draws it, the caller reads its
//!   [`PlayableLook`] by the kind's ID ([`Content::playable_look`]) and hands it to the stage
//!   ([`lookdev::hold`]), and the stage finds everything of a character by its kind from then on
//!   ([`playable`]). It names no character.
//!
//! The sandbox's sample scenes, which a game never names, build only with the `samples` feature: the
//! swatches, the material, garment and face rigs, the courtyard with its plants and arcade, the outline scenes,
//! demo lights and debug draw's demo. The sandbox turns it on; a game leaves it off, and what it names is what's
//! left. The studio and the rim rig build either way: what they make of the character rides its upload, so a
//! new version replaces them in place, and they'd need an upload path of their own to leave.

// These docs are read with `--document-private-items`, as CI renders them: a module an app reaches into keeps
// its links to what stands behind it.
#![allow(rustdoc::private_intra_doc_links)]

pub mod anim_graph;
pub mod anim_levels;
pub mod animate;
pub mod audio;
pub mod bodies;
pub mod content;
pub mod cutin;
pub mod cvars;
pub mod darkness;
#[cfg(feature = "samples")]
pub mod debug_shapes;
pub mod environment;
mod extract;
#[cfg(feature = "samples")]
pub mod faces;
pub mod floaters;
#[cfg(feature = "samples")]
pub mod foliage;
mod frame;
#[cfg(feature = "samples")]
pub mod garments;
#[cfg(feature = "samples")]
pub mod glass;
mod grass_ring;
#[cfg(feature = "dev")]
pub mod hold_views;
pub mod ik;
#[cfg(feature = "samples")]
pub mod layers;
/// The tests' small skeletons with a body on them.
#[cfg(test)]
#[path = "../tests/limbed/mod.rs"]
mod limbed;
pub mod lookdev;
mod material_overrides;
pub mod orbit;
#[cfg(feature = "samples")]
mod outlines;
pub mod playable;
pub mod pose;
mod props;
pub mod ragdolls;
mod readback;
pub mod rims;
pub mod scene;
#[cfg(feature = "samples")]
mod shadow_party;
mod show;
pub mod showcase;
pub mod skinned;
mod startup;
pub mod studio;
#[cfg(feature = "samples")]
pub mod swatches;
mod terrain;
mod texture_levels;
pub mod turntable;
pub mod vfx;
pub mod wakes;
pub mod water;
mod zone_field;

pub use bodies::RenderPose;
#[cfg(feature = "tools")]
pub use content::CookTaken;
pub use content::SeaDraw;
pub use content::{Content, LaidWeather};
pub use extract::{RenderMesh, RenderTransform};
pub use frame::{
    CaptureTextures, FRAME, FrameHooks, FrameLaps, LoadingFrame, Stage, StageDesc, StageTimes, ToolFrame,
    gpu_failure, gpu_instance, headless_gpu, memory_ledger,
};
pub use material_overrides::MaterialOverrides;
pub use playable::{HeldWeapon, PlayableLook, WornPart};
pub use readback::Readback;
pub use scene::Scene;
pub use show::{ContentChanges, Placing, SceneShow};
pub use showcase::{InsetShot, Showcased};
pub use startup::AppStartup;
pub use terrain::ZoneGround;
pub use texture_levels::{
    ARRIVAL_HOLD, ARRIVAL_RAISE, ArrivalWaits, LONG_WAIT, RERAISE_WITHIN, TextureLevelState, TextureLowers,
    TextureStreaming, TextureStreamingStats, TextureWaits, WAIT_BINS, WaitReason, WaitReasons,
};

/// Log target for the stage.
pub(crate) const LOG_TARGET: &str = "sapphire::stage";

/// How an app's job system workers start (M6 J3), the one mapping from each pool to its
/// [`WorkerKind`](sapphire_platform::WorkerKind) that the game and the sandbox share, so the sandbox's probes
/// class their workers as the game does: each in its kind's class through `sapphire_platform::start_worker`,
/// the compute pool's as the frame's, in Android's hint session. The stage holds it because it sits over both
/// `sapphire_jobs` and `sapphire_platform`, siblings that can't name each other; it starts the audio-IO
/// worker the same way (`audio.rs`).
#[must_use]
pub fn worker_starts() -> sapphire_jobs::ThreadStarts {
    use sapphire_platform::{WorkerKind, start_worker};
    sapphire_jobs::ThreadStarts {
        compute: Some(|| start_worker(WorkerKind::Frame)),
        async_compute: Some(|| start_worker(WorkerKind::Io)),
        warm_up: Some(|| start_worker(WorkerKind::Compile)),
    }
}

/// mimalloc, counted, as an app's: tests hold allocations to what they should be.
#[cfg(test)]
#[global_allocator]
static GLOBAL: sapphire_core::alloc::EngineAllocator = sapphire_core::alloc::engine_allocator();
