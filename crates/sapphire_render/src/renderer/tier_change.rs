//! A tier change in place (M4 T3): the renderer made for another tier's [`RenderSettings`] on the warm-up's
//! threads, with every pipeline the live one has built, and swapped in between frames.
//!
//! Only what the settings shape changes hands. What the game's handles name stays: the mesh pool, the
//! materials, the scene's instances, skinning, the interface, the wind, the characters' entries and the
//! pipeline ledger. A new renderer would start empty, and every mesh, material and instance would go to it
//! again with new handles; this way the run, the fight and the HUD never learn the tier changed, except by the
//! look. The new owners are made with the live renderer's layouts, so what's bound with them binds with the new
//! pipelines, and with its ledger, so their builds count where its do.
//!
//! [`Renderer::build_tier`] starts it, [`TierBuild::is_ready`] says when it's done, and
//! [`Renderer::take_tier`] swaps it in, refusing one built for pipelines or shaders that have changed since, so a
//! frame after it never builds what the live renderer had (`frame_thread_builds` stays 0).
//!
//! A zone's terrain (M6 W13a) is the one thing laid out by the tier: its levels and pages are the tier's, and its
//! pipelines are built for the tier's target. The build builds its pipelines, and the take lays its tiles out
//! again on the new owners before anything changes hands, refusing the tier if its pages can't hold them.

use std::sync::Arc;
use std::sync::mpsc;

use sapphire_assets::probes::ArchivedProbeGrid;
use sapphire_rhi::{GpuContext, wgpu};

use super::{RenderError, RenderSettings, Renderer, Shared};
use crate::pipelines::MeshShape;
use crate::post::PostShape;
use crate::precipitation::PrecipitationDraw;
use crate::shaders::BuildOn;
use crate::temporal::TemporalStats;
use crate::vfx::VfxParts;

/// What the live renderer had built when a tier's build started: what the build builds, and what it checks
/// again when it's taken.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Held {
    mesh: MeshShape,
    post: PostShape,
    /// Whether the UI is built and, if so, whether it can draw a held frame.
    ui: Option<bool>,
    /// A grid held or expected, the reflection cube's prefilter, and reflection probes shown or expected
    /// ([`Ambient::held`](crate::ambient::Ambient)).
    ambient: (bool, bool, bool),
    /// The effects' pipelines, the sprites' and the meshes', with the mask's or not.
    effects: Option<VfxParts>,
    /// The sky's variants, as bits.
    sky: u8,
    /// The rain's pass (M6 W6), made or not: its pipeline draws after temporal AA's resolve on a tier with it and
    /// at the end of the main pass on one without, so a tier's own is built.
    precipitation: bool,
    /// Whether the rain's pass had its pipeline over froxel fog's grid (M6 V14b), built again where the next tier
    /// draws the grid.
    precipitation_lookups: bool,
    /// The beams' pass (M6 V10), made or not: after the resolve or in the main pass as the rain's.
    beams: bool,
    /// Froxel fog's grid and pipelines (M6 V14a), made or not: made again only on a tier that has them.
    froxels: bool,
    /// The water's pipelines (M6 W3b): the cooked bodies' and the sea's grid's (M6 H1b).
    water: crate::water::WaterParts,
    /// Terrain's pipelines, with terrain set (M6 W13a).
    terrain: bool,
    /// The ice's pipelines (M6 V6): the next tier's built where it draws ice.
    ice: bool,
    /// The fogged pipelines take the fog volumes' constants (M6 V2): the next tier's take its own.
    fog_volumes: bool,
    /// A storm deck was declared or drawn (M6 V12): the next tier's receivers cast its shadow, if it casts them.
    clouds: bool,
    /// The fogged pipelines draw the water's fog (M6 W4): the next tier's do too.
    under_water: bool,
    /// The shader sources' generation ([`RenderStats::shader_rebuilds`](super::RenderStats)).
    shader_rebuilds: u32,
    /// The position formats the foliage field has its pipelines for (M6 G2b).
    field: Vec<sapphire_assets::mesh::PositionFormat>,
    /// Whether it has its impostor pipeline (M6 W16).
    field_impostor: bool,
    /// Whether foliage reads grass's interaction buffer (M6 W15b): the next tier's reads it as that tier does.
    trail: bool,
    /// Whether deep snow's press is made (M6 V8a): the next tier's refill is built where that tier has a press.
    press: bool,
}

/// A renderer for another tier, building on the warm-up's threads ([`Renderer::build_tier`]).
#[derive(Debug)]
pub struct TierBuild {
    settings: RenderSettings,
    held: Held,
    receiver: mpsc::Receiver<Result<BuiltTier, RenderError>>,
    done: Option<Result<BuiltTier, RenderError>>,
}

#[derive(Debug)]
struct BuiltTier {
    renderer: Box<Renderer>,
    hold: Option<crate::ui::HeldPipeline>,
}

impl TierBuild {
    /// Whether it has finished, built or failed: [`Renderer::take_tier`] then never waits. Never blocks.
    pub fn is_ready(&mut self) -> bool {
        if self.done.is_none() {
            self.done = match self.receiver.try_recv() {
                Ok(done) => Some(done),
                Err(mpsc::TryRecvError::Empty) => None,
                // The task dropped its end without answering: it panicked.
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(RenderError::InvalidSettings {
                    field: "tier",
                    problem: "the tier's build stopped",
                })),
            };
        }
        self.done.is_some()
    }

    /// The settings it's for.
    pub fn settings(&self) -> &RenderSettings {
        &self.settings
    }
}

/// Why [`Renderer::take_tier`] didn't take a tier's renderer. The live one goes on as it was.
#[derive(Debug, thiserror::Error)]
pub enum TierRefused {
    /// It's still building: ask again when [`TierBuild::is_ready`] says so.
    #[error("the tier's renderer is still building")]
    NotReady,
    /// The live renderer built pipelines, or changed its shaders, since the build started: a frame after the
    /// swap would build them. Build again.
    #[error("the renderer built pipelines or changed shaders since the tier's build started")]
    Stale,
    /// A warm-up is building for the live renderer's owners ([`Renderer::is_warming`]): take it once that's in.
    #[error("a warm-up is building for the live renderer")]
    Warming,
    /// Its build failed, or the probe grid didn't fit it.
    #[error("the tier's renderer failed: {0}")]
    Failed(#[from] RenderError),
    /// The zone's terrain doesn't fit it: its pages can't hold what an eye can reach, say (M6 W13a).
    #[error("the zone's terrain doesn't fit the tier: {0}")]
    Terrain(#[from] crate::terrain::TerrainError),
}

impl Renderer {
    /// Starts making the renderer `settings` describe on the warm-up's threads, which no frame waits on, with
    /// every pipeline this one has built (M4 T3, the `tier_change` module): for [`Self::take_tier`] at a pause
    /// or a wipe. Fails at once while the shaders are edited (a development build's), whose pipelines are
    /// checked as they build, on the frame's thread.
    pub fn build_tier(
        &self,
        gpu: &Arc<GpuContext>,
        settings: RenderSettings,
    ) -> Result<TierBuild, RenderError> {
        if self.edited_shaders {
            return Err(RenderError::InvalidSettings {
                field: "tier",
                problem: "changes only with the compiled-in shaders",
            });
        }
        settings.validate().map_err(|(field, problem)| RenderError::InvalidSettings { field, problem })?;
        let held = self.held();
        let shared = Shared {
            layouts: self.layouts.clone(),
            pipeline_builds: self.pipeline_builds.clone(),
            shaders: self.shaders.clone(),
            edited_shaders: false,
            clouds: held.clouds,
        };
        let (sender, receiver) = mpsc::channel();
        let (gpu, format, task_settings, task_held) =
            (gpu.clone(), self.color_format, settings, held.clone());
        sapphire_jobs::spawn_warm_up(move || {
            profiling::scope!("Renderer::build_tier");
            let built = build(&gpu, format, task_settings, shared, &task_held);
            // The receiver may be gone: a build nobody waits for any more.
            let _ = sender.send(built);
        });
        tracing::info!(target: super::LOG_TARGET, "another tier's renderer builds off the frame");
        Ok(TierBuild { settings, held, receiver, done: None })
    }

    /// Swaps in `build`'s renderer between frames, before the next [`Self::prepare`], keeping every mesh,
    /// material and instance; `grid` is the zone's probe grid, if it has one ([`Self::set_probe_grid`]). The next
    /// frame is a camera cut, since temporal history and the shadows' caches start again. Nothing is built: a
    /// build that would need to (the live renderer built pipelines since it started) is [`TierRefused::Stale`].
    /// Refused, this renderer goes on as it was.
    pub fn take_tier(
        &mut self,
        mut build: TierBuild,
        grid: Option<&ArchivedProbeGrid>,
    ) -> Result<(), TierRefused> {
        if !build.is_ready() {
            return Err(TierRefused::NotReady);
        }
        if self.is_warming() {
            return Err(TierRefused::Warming);
        }
        let BuiltTier { renderer: mut next, hold } = build.done.take().expect("ready")?;
        if build.held != self.held() {
            return Err(TierRefused::Stale);
        }
        // The fallible part first, on the new owners alone: the terrain's tiles laid out again on the new
        // tier's levels and pages, through the pipelines the build built.
        next.set_probe_grid(grid)?;
        if let Some(terrain) = &self.terrain {
            next.set_terrain(Some(terrain.frame.tiles().clone()))?;
        }
        // Every reflection probe set goes over, the one shown composed again at the new tier's size (M5 L3).
        self.ambient.hand_probes_to(&mut next.ambient, &next.queue, &next.shaders)?;
        self.settle_last_frame();
        self.swap_owners(&mut next);
        self.ui.change_hold(self.settings.hold_scene, hold);
        tracing::info!(target: super::LOG_TARGET, temporal = self.settings.temporal, "the tier changed in place");
        Ok(())
    }

    /// What a tier's build builds of what this renderer has.
    fn held(&self) -> Held {
        Held {
            mesh: self.pipelines.shape(),
            post: self.post.held(),
            ui: self.ui.pipeline_built().then(|| self.ui.holds()),
            ambient: self.ambient.held(),
            effects: self.vfx.held(),
            sky: self.sky.ready(),
            precipitation: self.precipitation.is_some(),
            precipitation_lookups: self.precipitation.as_deref().is_some_and(PrecipitationDraw::has_lookups),
            beams: self.beams.is_some(),
            froxels: self.froxels.is_some(),
            water: self.water.held(),
            terrain: self.terrain.is_some(),
            ice: self.ice_built.is_some(),
            fog_volumes: self.pipelines.fog_volumes(),
            clouds: self.sky.storm_ready(),
            under_water: self.pipelines.under_water(),
            shader_rebuilds: self.stats.shader_rebuilds,
            field: self.field.built_formats(&self.pipelines),
            field_impostor: self.field.impostor_built(),
            trail: self.trail_wanted,
            press: self.press_wanted,
        }
    }

    /// Takes `next`'s settings and every owner they shape, keeping what the handles name, and binds them.
    fn swap_owners(&mut self, next: &mut Self) {
        use std::mem::swap;
        swap(&mut self.settings, &mut next.settings);
        // The depth counter's pipeline matches the new format and sample count. Readbacks
        // from the previous tier describe neither the new targets nor their measurements.
        swap(&mut self.unseen, &mut next.unseen);
        swap(&mut self.measure, &mut next.measure);
        self.stats.unseen = Default::default();
        self.stats.measured = Default::default();
        swap(&mut self.pipelines, &mut next.pipelines);
        swap(&mut self.frame_uniforms, &mut next.frame_uniforms);
        swap(&mut self.view_uniforms, &mut next.view_uniforms);
        swap(&mut self.view_bind_group, &mut next.view_bind_group);
        swap(&mut self.view_stride, &mut next.view_stride);
        swap(&mut self.first_inset_view, &mut next.first_inset_view);
        swap(&mut self.sky, &mut next.sky);
        swap(&mut self.lights, &mut next.lights);
        swap(&mut self.shadows, &mut next.shadows);
        swap(&mut self.ambient, &mut next.ambient);
        swap(&mut self.fog_cards, &mut next.fog_cards);
        swap(&mut self.vfx, &mut next.vfx);
        self.vfx.take_atlases(&mut next.vfx);
        // The water's bodies go over to the new tier's owner, and its default material with them.
        swap(&mut self.water, &mut next.water);
        self.water.take_bodies(&mut next.water);
        // The terrain laid out for the new tier, its pipelines and the layout they and its group were made with.
        swap(&mut self.terrain, &mut next.terrain);
        swap(&mut self.terrain_built, &mut next.terrain_built);
        swap(&mut self.terrain_layout, &mut next.terrain_layout);
        // Built from the sources this renderer's generation names, as the ice's below (M6 Z3).
        let sources = self.stats.shader_rebuilds;
        if let Some(terrain) = &mut self.terrain {
            terrain.built.0 = sources;
        }
        if let Some((_, stamp)) = &mut self.terrain_built {
            stamp.0 = sources;
        }
        self.stats.terrain_pipelines = self.terrain.as_ref().map_or(0, |terrain| terrain.pipelines.count());
        // The ice's pipelines built for the new tier's target and layers (M6 V6), from the sources this renderer's
        // generation names (the take checked they're the build's).
        swap(&mut self.ice_built, &mut next.ice_built);
        if let Some((_, stamp)) = &mut self.ice_built {
            stamp.0 = sources;
        }
        swap(&mut self.post, &mut next.post);
        swap(&mut self.insets, &mut next.insets);
        swap(&mut self.temporal, &mut next.temporal);
        swap(&mut self.precipitation, &mut next.precipitation);
        swap(&mut self.beams, &mut next.beams);
        // Made with the tier's renderer where it traces (M6 W10); its target follows the next frame's size, and it
        // learns the draw list's metals that ask for the trace.
        swap(&mut self.screen_reflections, &mut next.screen_reflections);
        self.find_metals();
        // Made with the tier's renderer where it mirrors characters in water (M6 W11); its target follows the next
        // frame's size, and the frame groups made below bind it.
        swap(&mut self.planar_reflection, &mut next.planar_reflection);
        swap(&mut self.froxels, &mut next.froxels);
        // A held picture was drawn on the tier just left (M6 F7): the next frame that holds takes it again.
        self.hold.retake();
        // The sky's default material was uploaded to the materials `next` made, which go with it.
        self.sky.share_default_material(&next.sky);
        // Made by the first frame that shows one again: they're a development build's.
        self.debug_views = None;
        // The foliage field keeps its plants and takes the pipelines built for the new tier (M6 G2b).
        self.field.take_pipelines(&mut next.field);
        self.characters.set_capsule_ao(self.settings.ambient_occlusion.capsules);
        self.shadows.set_character_buffer(&self.device, self.characters.buffer());
        self.ambient.set_character_buffer(self.characters.buffer());
        self.scene_bind_groups = super::create_scene_bind_groups(
            &self.device,
            &self.layouts,
            &self.scene,
            &self.materials,
            &self.fog_cards,
            &self.wind,
            self.field.trail(),
        );
        self.rebuild_frame_bind_groups();
        self.insets.redraw();
        // Shed passes and the rung's bias are the old owners'; the ladder gives them again with its
        // next step. The bias drops at once, not down the ramp: the change is a cut.
        self.shed = super::OptionalPasses::NONE;
        self.rung_lod_bias = crate::levels::RungBias::default();
        self.prepared = None;
        self.previous_clip_from_world = None;
        self.pending_cut = true;
        self.stats.temporal = TemporalStats { enabled: self.settings.temporal, ..TemporalStats::default() };
        self.update_pool_stats();
    }
}

/// The warm-up task's half: a renderer for `settings`, with every pipeline `held` lists built.
fn build(
    gpu: &GpuContext,
    format: wgpu::TextureFormat,
    settings: RenderSettings,
    shared: Shared,
    held: &Held,
) -> Result<BuiltTier, RenderError> {
    let mut next = Renderer::create(gpu, format, settings, shared)?;
    let on = BuildOn::Jobs;
    next.ambient.build_held(held.ambient, &next.shaders);
    let constants = next.ambient.constants();
    next.pipelines.set_ambient_constants(&next.device, constants);
    // The fog volumes' constants before anything is built, as the ambient ones are: every fogged pipeline is then
    // built once, with them.
    if held.fog_volumes || held.under_water {
        next.draw_fog_constants(on, held.fog_volumes, held.under_water);
    }
    // And the storm deck's shadow's (M6 V12), so every receiver is built once, casting it.
    if held.clouds {
        next.cast_clouds(on);
    }
    // And foliage's read of grass's interaction buffer (M6 W15b), before any foliage pipeline is built.
    if held.trail {
        next.read_trail(on);
    }
    next.pipelines.build_shape(&next.device, &held.mesh, on);
    // What its making left for those constants (M6 Z1c).
    next.start();
    for format in held.mesh.formats() {
        next.shadows.prepare_format(&next.device, format, &next.shaders);
    }
    next.post.build_held(&held.post, on);
    if let Some(parts) = held.effects {
        // The sprites' twins over froxel fog's grid (M6 V14b) only where the next tier draws the grid.
        let parts = VfxParts { lookups: parts.lookups && next.froxels_drawn(), ..parts };
        next.vfx.build(&next.shaders, parts, on);
    }
    next.sky.build_ready(held.sky, on);
    if held.precipitation {
        next.make_precipitation();
    }
    if held.beams {
        next.make_beams();
    }
    if held.press {
        next.make_press();
    }
    if held.froxels {
        next.make_froxels();
    }
    // The rain's pipeline over the grid (M6 V14b), where it was built.
    if held.precipitation_lookups {
        next.make_precipitation_lookups();
    }
    next.water.build(&next.shaders, on, held.water);
    // The bends with them where the tier dives (M6 H4), as a load with water declares them there: the tier left may
    // have had none.
    if held.water != crate::water::WaterParts::default() && next.water.has_dive() {
        next.vfx.build(&next.shaders, VfxParts { distortion: true, ..VfxParts::default() }, on);
        next.post.build_distortion(on);
    }
    if held.terrain {
        // Kept for the take's terrain, which finds them built so.
        next.terrain_pipelines();
    }
    if held.ice && next.settings.ice_surfaces.ice {
        next.ice_pipeline();
    }
    // The foliage field's, for the formats the live field has, against the layouts both share (M6 G2b).
    if next.settings.foliage_field.enabled {
        next.field.build_formats(&next.device, &next.pipelines, &held.field);
        if held.field_impostor {
            next.field.build_impostor(&next.device, &next.pipelines);
        }
    }
    let hold = (settings.hold_scene && held.ui == Some(false)).then(|| next.ui.build_hold(&next.shaders));
    if gpu.is_lost() {
        return Err(RenderError::DeviceLost);
    }
    Ok(BuiltTier { renderer: Box::new(next), hold })
}
