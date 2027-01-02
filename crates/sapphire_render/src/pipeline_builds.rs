//! The one route every pipeline is built through, and what it counts (M3 K1, exit test 7).
//!
//! A pipeline built while frames draw stalls the frame that wants it: a third of a second cold on an M5,
//! more on a phone. So every `create_render_pipeline` and `create_compute_pipeline` in the renderer goes
//! through [`PipelineBuilds`], which owns the pipeline cache they share and sorts what it builds into three:
//!
//! - **Prewarmed:** built while a renderer is made, by the warm-up ([`Renderer::warm`](crate::Renderer::warm),
//!   [`Renderer::prewarm`](crate::Renderer::prewarm) and its kin, the `warm_up` module), or under a load's
//!   [`Renderer::warm_load`](crate::Renderer::warm_load), when nothing draws.
//! - **Rebuilt:** an edit's new pipelines, built by `shader_builds`' job from what was already built, off the
//!   frame thread or with the app asking for that stall.
//! - **First use:** every other one, wherever it comes from: an upload of a mesh whose key nothing prewarmed,
//!   a post variant, the sky's, the interface's, a pipeline a probe grid's ambient constants asked for again, if nothing declared the grid.
//!   Exit test 7 asks for none of these after a load.
//!
//! And apart from why, where (M4 H1): a build on a warm-up thread (`sapphire_jobs::spawn_warm_up`) stalls no
//! frame, and any other, on the frame's thread or on a worker it waits on, stalls the frame that built it. Once a
//! renderer has prepared its first frame, every build of the second kind that isn't an edit's rebuild is a hitch
//! ([`PipelineStats::frame_thread_builds`]), named in the report as a first use is, and a bench fails on one as it
//! does on a first use (exit test 1).
//!
//! The count can't be escaped by a new owner: a test scans the workspace's sources for any other route to a
//! pipeline (`every_pipeline_goes_through_the_route`), and the GPU tests compare the ledger with what wgpu says
//! it holds, so a build on some path the scan can't read shows too.
//!
//! Each build but an edit's is kept in order too ([`Renderer::built_pipelines`](crate::Renderer::built_pipelines),
//! [`BuiltPipeline`]), so a load can be held to building each pipeline once (M6 Z1c, exit test 7): a constant a
//! load sets late (its fog volumes', the storm deck's shadow) builds every pipeline that takes it again, which
//! costs a load as much as a new one does.
//!
//! The ledger is one renderer's. A new tier's or a recovered device's renderer starts its own.
//!
//! Batches build on several threads at once (`shaders::BuildOn`). Where the driver makes broken pipelines that way
//! ([`GpuCaps::one_pipeline_at_a_time`](sapphire_rhi::GpuCaps::one_pipeline_at_a_time)), those threads take turns at
//! the creation itself ([`PipelineTurn`]): assembling, parsing and checking the shaders' WGSL still goes on at once,
//! but not what wgpu leaves for the creation on Vulkan, which is setting the constants and writing the SPIR-V.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use sapphire_assets::PipelineKey;
use sapphire_look::Dichromacy;
use sapphire_rhi::{GpuContext, PipelineTurn, wgpu};

use crate::LOG_TARGET;
use crate::materials::MaterialHandle;
use crate::post::PostVariants;

/// Who a pipeline is for: what a first-use build is named by, and a family of its own for each thing an app
/// or a pack can declare. A pack's meshes draw through [`Self::Mesh`], whichever pass they draw in: surfaces,
/// outlines, and the depth prepasses' pipelines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PipelineFamily {
    Mesh,
    Shadow,
    Skinning,
    Post,
    Effects,
    /// Effect meshes (M5 L5): a family of their own, built only for a load whose effects have mesh layers.
    EffectMeshes,
    /// Ground decals (M5 L7): a family of their own, built only for a load whose effects have decals.
    Decals,
    /// Bends (M5 L6): the offsets' pipeline and post's distorted composites, built only on a tier with them for a
    /// load whose effects bend.
    Distortion,
    /// Painted sheets (M6 N4b): the sprites' textured variant and its mask, built only for a load whose effects
    /// name sheets.
    EffectSheets,
    /// Banded light (M6 N5): the sprites' banded colour pipelines, beside the plain one and the textured one, built
    /// only for a load whose effects take banded light; and their ribbon path's (M6 N6b), built only for a load whose
    /// effects have banded strips.
    EffectBands,
    /// Banded mesh particles (M6 N7): the effect meshes' banded variant, built only for a load whose effects have
    /// mesh particles in banded light.
    EffectMeshBands,
    /// Stateless particles (M6 N8b): their pipeline and its sheet variant, built only for a load whose effects have
    /// stateless emitters.
    StatelessEffects,
    Sky,
    /// The water surface (M6 W3b): its surface and underside, built only for a load with water.
    Water,
    Ui,
    /// An inset's resolve (M3 U6): its meshes draw through [`Self::Mesh`].
    Inset,
    /// Depth of field's passes (M5 L8), an inset's soft backdrop among them.
    Focus,
    Ambient,
    Temporal,
    Lights,
    Debug,
    /// Falling rain and snow (M6 W6): one pipeline, built only for a load whose weather or day may precipitate.
    Precipitation,
    /// Light beams (M6 V10): one pipeline, built only for a zone with beams.
    Beams,
    /// Froxel fog (M6 V14a): two compute pipelines and a composite, built only for a zone that opts in on a tier
    /// with it.
    Froxels,
    /// Terrain's patches (M6 W13a): a family of its own, built only for a zone with terrain.
    Terrain,
    /// A frozen body's ice (M6 V6): its main pass's pipeline, the scene prepass's where that's read and an `Equal`
    /// twin where the main pass may take the prepass's depth, built only for a load with a frozen body.
    Ice,
    /// Screen-space reflections' march (M6 W10): one pipeline, built only on a renderer that traces them.
    ScreenReflections,
}

impl PipelineFamily {
    /// The name used in messages.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Mesh => "mesh",
            Self::Shadow => "shadow",
            Self::Skinning => "skinning",
            Self::Post => "post",
            Self::Effects => "effects",
            Self::EffectMeshes => "effect-meshes",
            Self::Decals => "decals",
            Self::Distortion => "distortion",
            Self::EffectSheets => "effect-sheets",
            Self::EffectBands => "effect-bands",
            Self::EffectMeshBands => "effect-mesh-bands",
            Self::StatelessEffects => "stateless-effects",
            Self::Sky => "sky",
            Self::Water => "water",
            Self::Ui => "ui",
            Self::Inset => "inset",
            Self::Focus => "focus",
            Self::Ambient => "ambient",
            Self::Temporal => "temporal",
            Self::Lights => "lights",
            Self::Debug => "debug",
            Self::Precipitation => "precipitation",
            Self::Beams => "beams",
            Self::Froxels => "froxels",
            Self::Terrain => "terrain",
            Self::Ice => "ice",
            Self::ScreenReflections => "screen-reflections",
        }
    }
}

impl fmt::Display for PipelineFamily {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// What a renderer has built, by why, and what stalled a frame (rule R9,
/// [`RenderStats::pipelines`](crate::RenderStats::pipelines); the module docs say what each means). Exit test 7's
/// budget for [`Self::first_use_builds`] after a load is 0, and exit test 1's for [`Self::hitches`] after the first
/// frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PipelineStats {
    pub prewarmed: u32,
    pub first_use_builds: u32,
    pub rebuilt: u32,
    /// Of all of them, those the warm-up's threads built, which no frame waited on.
    pub warmed_off_frame: u32,
    /// Builds after the renderer's first frame on the frame's thread, or on a worker it waited on: whatever they
    /// were, prewarmed or first use, each stalled a frame. An edit's rebuild isn't counted.
    pub frame_thread_builds: u32,
    /// Times the frame's thread waited for the warm-up after its first frame
    /// ([`Renderer::prewarm`](crate::Renderer::prewarm) while one builds).
    pub frame_waits: u32,
}

impl PipelineStats {
    /// Every pipeline it has built, whichever it replaced.
    pub const fn built(self) -> u32 {
        self.prewarmed + self.first_use_builds + self.rebuilt
    }

    /// The frames that stalled on a pipeline after the first: a build on the frame's thread, or a wait for one.
    pub const fn hitches(self) -> u32 {
        self.frame_thread_builds + self.frame_waits
    }
}

/// One pipeline built on first use: who for, and which, by its label and the constants that make it what it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirstUseBuild {
    pub family: PipelineFamily,
    pub pipeline: String,
}

impl fmt::Display for FirstUseBuild {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.family, self.pipeline)
    }
}

/// A pipeline a renderer has built, edits' aside, in the order it built them
/// ([`Renderer::built_pipelines`](crate::Renderer::built_pipelines)).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuiltPipeline {
    pub family: PipelineFamily,
    /// Its label, the constants that make it what it is, and its position format, as a first use is named.
    pub pipeline: String,
    /// What else sets it apart from one of the same name: its entry points, its depth and stencil, the faces it culls,
    /// what it writes and its samples.
    pub state: String,
}

impl BuiltPipeline {
    /// What it is without the constants a load decides ([`LOAD_CONSTANTS`]): two pipelines of one load alike in this
    /// are one built twice, the first before a constant it takes was known.
    #[must_use]
    pub fn without_load_constants(&self) -> Self {
        let loads = |word: &str| word.split_once('=').is_some_and(|(name, _)| LOAD_CONSTANTS.contains(&name));
        let kept: Vec<&str> = self.pipeline.split(' ').filter(|word| !loads(word)).collect();
        Self { pipeline: kept.join(" "), ..self.clone() }
    }
}

/// Whether a pipeline built from here on is labelled with its whole key ([`label_pipelines_by_key`]).
static KEY_LABELS: AtomicBool = AtomicBool::new(false);

/// Labels each pipeline built from here on, in every renderer of the process, with its whole key, its name and its
/// state as [`BuiltPipeline`] has them, in place of its name, so a GPU trace's `set_pipeline` lines tell one variant
/// of a name from another (M6 Z1c): what a build for tools turns on (the sandbox's `dev`). Off, the labels are the
/// names alone.
pub fn label_pipelines_by_key(on: bool) {
    KEY_LABELS.store(on, Ordering::Relaxed);
}

/// Those of `built`, a load's builds in order ([`Renderer::built_pipelines`](crate::Renderer::built_pipelines)), that
/// it built again later: the same pipeline, or the same but for a constant the load decided after it
/// ([`LOAD_CONSTANTS`]). A load that knows its constants before it builds has none (M6 Z1c, exit test 7).
#[must_use]
pub fn built_twice(built: &[BuiltPipeline]) -> Vec<&BuiltPipeline> {
    let keys: Vec<BuiltPipeline> = built.iter().map(BuiltPipeline::without_load_constants).collect();
    let again = |index: &usize| keys[index + 1..].contains(&keys[*index]);
    (0..built.len()).filter(again).map(|index| &built[index]).collect()
}

impl fmt::Display for BuiltPipeline {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {} ({})", self.family, self.pipeline, self.state)
    }
}

/// The constants a load decides, which every pipeline that takes one is built with once the renderer knows them and
/// keeps from then on: the zone's fog volumes' (M6 V2), the beams' own of them (V17) and its water's fog (W4), its
/// probe grid's (M3 C1) and reflection probes' (M5 L3), the storm deck's shadow (V12), grass's interaction buffer
/// and ring (W15b, G4b), and the rain's end at the water (H6b), set wherever the water's fog is and the tier's rain
/// meets water. One that a load builds both with and without (the wet and covered surfaces', the sky's storm) isn't
/// here.
pub const LOAD_CONSTANTS: [&str; 12] = [
    crate::fog::override_constant::VOLUMES,
    crate::fog::override_constant::VOLUME_FALLOFF,
    crate::fog::override_constant::UNDER_WATER,
    crate::fog::override_constant::BEAM_VOLUMES,
    crate::ambient::override_constant::PROBES,
    crate::ambient::override_constant::PROBES_PER_VERTEX,
    crate::ambient::override_constant::CELL_CLASSES,
    crate::ambient::override_constant::REFLECTION_PROBES,
    crate::shadows::override_constant::CLOUDS,
    crate::grass_trail::TRAIL_CONSTANT,
    crate::foliage::override_constant::GRASS_EDGE,
    crate::precipitation::WATER_CONSTANT,
];

/// Every first-use build a renderer has made, and the mesh keys they were for, which no prewarm had listed; and
/// every build a frame stalled on after the first ([`PipelineStats::frame_thread_builds`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FirstUseReport {
    pub builds: Vec<FirstUseBuild>,
    pub keys: Vec<PipelineKey>,
    /// Built on the frame's thread, or a worker it waited on, after the first frame: first uses among them.
    pub on_frame: Vec<FirstUseBuild>,
}

impl fmt::Display for FirstUseReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} first-use pipeline builds", self.builds.len())?;
        if !self.keys.is_empty() {
            f.write_str(", for mesh keys no inventory listed:")?;
            for key in &self.keys {
                write!(f, "\n  mesh {key}")?;
            }
        }
        for build in &self.builds {
            write!(f, "\n  {build}")?;
        }
        if !self.on_frame.is_empty() {
            write!(f, "\n{} built on a frame's thread after the first frame:", self.on_frame.len())?;
            for build in &self.on_frame {
                write!(f, "\n  {build}")?;
            }
        }
        Ok(())
    }
}

/// What a load declares its frames may draw through, for [`Renderer::prewarm`](crate::Renderer::prewarm). The
/// packs' tables say what their meshes do; the rest no table can say, so the app declares it. A renderer's
/// settings carry the rest: the shadow casters come with a key's format, and its passes come with the renderer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PipelineInventory {
    /// What meshes draw through ([`sapphire_assets::AssetServer::pipeline_keys`]), with any of the app's
    /// own making.
    pub meshes: BTreeSet<PipelineKey>,
    /// The post variants its screen effects may switch on, beyond the settings'.
    pub post: PostVariants,
    /// It plays particle effects.
    pub effects: bool,
    /// Its effects have mesh layers (M5 L5, `EffectLibrary::has_meshes`): their own pipelines, apart from the
    /// sprites', so a load whose effects have none builds none of them.
    pub effect_meshes: bool,
    /// Its effects have ground decals (M5 L7, `EffectLibrary::has_decals`): their own two pipelines, so a load
    /// whose effects have none builds none of them.
    pub decals: bool,
    /// Footprints may print in its frames (M6 V7: a zone whose ground has a print): the stamps' pipeline, of the
    /// decals' family, and their atlas, so the first print builds nothing. Undeclared, the first frame with a stamp
    /// builds it as a first use.
    pub footprints: bool,
    /// Its effects bend the picture behind them (M5 L6, `EffectLibrary::has_distortion`): the offsets' pipeline
    /// and post's distorted composites of the variants it's ready for, on a tier with bends; nothing on a tier
    /// without.
    pub distortion: bool,
    /// Its effects show painted sheets (M6 N4b, `EffectLibrary::has_sheets`): the sprites' textured variant and its
    /// mask, so a load whose effects name none builds neither.
    pub effect_sheets: bool,
    /// Its effects take banded light (M6 N5, `EffectLibrary::has_banded`): the sprites' banded colour pipeline, and
    /// the textured variant's with [`Self::effect_sheets`], so a load whose effects take none builds none of them.
    pub effect_bands: bool,
    /// Its effects have mesh particles in banded light (M6 N7, `EffectLibrary::has_banded_meshes`): the effect
    /// meshes' banded variant, beside [`Self::effect_meshes`]' pipelines, so a load whose effects have none builds
    /// none of it.
    pub effect_mesh_bands: bool,
    /// Its effects have strips in banded light (M6 N6b, `EffectLibrary::has_banded_strips`): the banded variant's
    /// ribbon path, for banded strips whether or not any quad is banded (its own flag, not [`Self::effect_bands`]'),
    /// its textured twin with [`Self::effect_sheets`], so a load whose effects have none builds none of it. Named in
    /// the `effect-bands` family, its entry `effect-strip-bands`.
    pub effect_strip_bands: bool,
    /// Its effects have stateless emitters (M6 N8b, `EffectLibrary::has_stateless`): the stateless particles'
    /// pipeline, and with [`Self::effect_sheets`] its sheet variant, so a load whose effects have none builds
    /// neither.
    pub stateless_effects: bool,
    /// It deforms meshes, with skinning or morphs.
    pub skinning: bool,
    /// It draws an interface: atlas quads and glyph pages go through the one pipeline this builds.
    pub ui: bool,
    /// It shows 3D insets (M3 U6): their resolve, and their soft backdrop where the tier has one (M5 L8).
    /// Their characters draw through `meshes`' keys.
    pub insets: bool,
    /// It pulls focus on the main view (M5 L8): depth of field's passes, where the tier has them; nothing on
    /// a tier without. A timeline with focus keys declares it.
    pub focus: bool,
    /// The sky materials it draws, uploaded by the time they're listed.
    pub sky: Vec<MaterialHandle>,
    /// Its weather may storm (M6 Y4: a zone's state with a storm deck, a trip's override, a cutscene's or a
    /// tool's): the sky's storm variants of every material drawn or listed, so that the deck coming in builds
    /// nothing. Undeclared, the first frame with a deck builds them as first uses.
    pub storm_sky: bool,
    /// Its weather or day may show the sky's optics (M6 V11: a rainbow after rain, a halo, an aurora, a moon that
    /// isn't full): their variants of every material drawn or listed, so the first frame with one builds nothing.
    /// Undeclared, it builds them as first uses.
    pub sky_optics: bool,
    /// Water bodies are uploaded after this (a zone's, M6 W3b): the water's two pipelines, so that their upload
    /// builds nothing.
    pub water: bool,
    /// A sea is uploaded after this (a zone's ocean, M6 H1b, `Renderer::upload_sea`): the sea's grid's two
    /// pipelines, so that its upload builds nothing. Part of the `water` family, its entry `ocean`.
    pub ocean: bool,
    /// A probe grid arrives after this (a zone's, M3 C1): the ambient pass's pipelines, and the environment
    /// and foliage surfaces with the grid's constants on, so that its arrival builds nothing.
    pub probe_grid: bool,
    /// Reflection probes are shown after this (a zone's, M5 L3): the composition's pipelines, and the
    /// environment surfaces with the probes' constant on, so that showing them builds nothing. Part of the
    /// `ambient` entry.
    pub reflection_probes: bool,
    /// Its frames may go wet (M5 L4: a zone's weather, its day's keyed weather or a tool's): the environment surfaces
    /// for a wet frame beside a dry frame's, both kept from then on, so that the weather changes without building
    /// any. Undeclared, nothing wet is built until a frame goes wet, which builds them as first uses.
    pub wet_surfaces: bool,
    /// Its frames may take a cover (M6 V5: snow, sand, ice or frost by a zone's weather, a trip's override, a
    /// cutscene's or a tool's): the environment surfaces for a covered frame beside a bare frame's (each wet and
    /// dry where [`Self::wet_surfaces`] is declared too), all kept from then on, so the cover coming in builds
    /// nothing. A tier that draws no cover builds none. Undeclared, nothing covered is built until a frame takes a
    /// cover, which builds them as first uses.
    pub cover_surfaces: bool,
    /// Rain or snow may fall in its frames (M6 W6: a zone's weather or day that may precipitate, a trip's
    /// override or a tool's state): the one pipeline of the [`precipitation`](crate::precipitation) pass, so the
    /// first drop builds nothing. Undeclared, the first frame with drops builds it as a first use.
    pub precipitation: bool,
    /// Its frames may draw light beams (M6 V10: a zone whose lights have them): the one pipeline of the
    /// [`beams`](crate::beams) pass, so the first beam builds nothing. Undeclared, the first frame with a beam
    /// builds it as a first use.
    pub beams: bool,
    /// Its frames may light froxel fog (M6 V14a: a zone that opts in, on a tier with it): the
    /// [`froxels`](crate::froxels) module's three pipelines, so the first frame that lights the grid builds nothing.
    /// Undeclared, that frame builds them as first uses; on a tier without froxels it builds nothing.
    pub froxels: bool,
    /// It draws a zone's terrain (M6 W13a, `Renderer::set_terrain`): terrain's pipelines, its main pass's, its
    /// prepass's, its `Equal` twin where the main pass may test against the prepass's depth and its caster where
    /// shadows are drawn, each with its alpha-tested variant for the quarters over a hole (M6 W13b), built with
    /// the ambient constants [`Self::probe_grid`] and [`Self::reflection_probes`] expect, so that setting the
    /// terrain builds nothing.
    pub terrain: bool,
    /// It has a frozen water body (M6 V6, `WaterLook::frozen`): the ice's pipelines (its prepass's too where the tier
    /// reads the scene prepass), built with the ambient constants [`Self::probe_grid`] and [`Self::reflection_probes`]
    /// expect and the fog volumes' where [`Self::fog_volumes`] is declared, so that the first frozen body builds
    /// nothing. A tier that draws no ice builds none.
    pub ice: bool,
    /// Its zone has fog volumes (M6 V2): every fogged pipeline (the mesh families' main passes and the sky's) with
    /// the tier's fog-volume constants on, kept from then on, so that the first frame with volumes builds
    /// nothing. Undeclared, that frame builds them as first uses.
    pub fog_volumes: bool,
    /// It places plants in the foliage field (M6 G2b, a zone with scatter): the field's pipelines, for each position
    /// format a foliage key of [`Self::meshes`] draws in (the main pass's, the scene prepass's where it is read and
    /// the casters' where shadows are on, each opaque and alpha-tested) and its impostors' one (M6 W16), so that
    /// setting the zone's kinds builds nothing.
    pub foliage_field: bool,
    /// Its zone's field has grass (M6 W15b, a zone with grass rules): the field's pipelines built reading grass's
    /// interaction buffer, and on a tier with the buffer its refill's, so that setting the kinds builds nothing.
    /// With [`Self::foliage_field`] alone it means nothing.
    pub grass_trail: bool,
    /// Its characters may fade (M1 C7, `--fade` or the proximity fade): the alpha-tested variants of the anime
    /// character surfaces built by then and of [`Self::meshes`]' own, with their outlines, eyes through hair and
    /// the prepasses' masked pipelines, which a fading character's opaque draws move to.
    pub fades: bool,
    /// Its views fade the environment's surfaces near the eye ([`ViewData::solid_fade`](crate::ViewData::solid_fade)):
    /// what the opaque ones built by then and of [`Self::meshes`]' own draw through there, which is the alpha-tested
    /// surfaces' pipelines and one of the scene prepass's.
    pub solid_fades: bool,
    /// It draws debug lines (M2 T1): their pass's pipeline, and the scene prepass's, whose depth it reads.
    pub debug_draw: bool,
    /// The dichromacies the colour-vision view shows ([`color_vision`](crate::color_vision), M4 A5): one post
    /// pipeline each. A debug view's pipeline is declared when the view is on, so a capture or a bench with it
    /// on builds nothing on the frame that first shows it. Part of the `debug` entry.
    pub color_vision: Vec<Dichromacy>,
}

impl PipelineInventory {
    /// The name of each entry: `mesh` and a key, `post`, `effects`, `effect-meshes`, `decals`, `distortion`,
    /// `effect-sheets`, `effect-bands`, `effect-mesh-bands`, `stateless-effects`, `skinning`, `ui`, `inset`,
    /// `focus`, `sky`, `water`, `ambient`, `precipitation`, `beams`, `froxels`, `terrain` and `ice` as a miss names
    /// them, and `effect-strip-bands`, `ocean`, `footprints`, `fades`, `solid-fades`, `wet`, `cover`, `fog-volumes`,
    /// `storm`, `optics`, `foliage-field`, `grass-trail` and `debug`.
    pub fn entries(&self) -> Vec<String> {
        let mut entries: Vec<String> = self.meshes.iter().map(|key| format!("mesh {key}")).collect();
        let others = [
            (PipelineFamily::Post.name(), self.post != PostVariants::NONE),
            (PipelineFamily::Effects.name(), self.effects),
            (PipelineFamily::EffectMeshes.name(), self.effect_meshes),
            (PipelineFamily::Decals.name(), self.decals),
            (PipelineFamily::Distortion.name(), self.distortion),
            (PipelineFamily::EffectSheets.name(), self.effect_sheets),
            (PipelineFamily::EffectBands.name(), self.effect_bands),
            (PipelineFamily::EffectMeshBands.name(), self.effect_mesh_bands),
            ("effect-strip-bands", self.effect_strip_bands),
            (PipelineFamily::StatelessEffects.name(), self.stateless_effects),
            (PipelineFamily::Skinning.name(), self.skinning),
            (PipelineFamily::Ui.name(), self.ui),
            (PipelineFamily::Inset.name(), self.insets),
            (PipelineFamily::Focus.name(), self.focus),
            (PipelineFamily::Sky.name(), !self.sky.is_empty()),
            (PipelineFamily::Water.name(), self.water),
            ("ocean", self.ocean),
            (PipelineFamily::Ambient.name(), self.probe_grid || self.reflection_probes),
            (PipelineFamily::Terrain.name(), self.terrain),
            (PipelineFamily::Ice.name(), self.ice),
            ("footprints", self.footprints),
            ("fades", self.fades),
            ("solid-fades", self.solid_fades),
            ("wet", self.wet_surfaces),
            ("cover", self.cover_surfaces),
            ("fog-volumes", self.fog_volumes),
            ("storm", self.storm_sky),
            ("optics", self.sky_optics),
            ("foliage-field", self.foliage_field),
            ("grass-trail", self.grass_trail),
            (PipelineFamily::Debug.name(), self.debug_draw || !self.color_vision.is_empty()),
            (PipelineFamily::Precipitation.name(), self.precipitation),
            (PipelineFamily::Beams.name(), self.beams),
            (PipelineFamily::Froxels.name(), self.froxels),
        ];
        entries.extend(others.into_iter().filter(|&(_, listed)| listed).map(|(name, _)| name.to_owned()));
        entries
    }

    /// Takes out the entry called `name` ([`Self::entries`]), saying whether it was there: what proves a miss
    /// fails.
    pub fn remove(&mut self, name: &str) -> bool {
        let listed = self.entries().iter().any(|entry| entry == name);
        match name {
            "post" => self.post = PostVariants::NONE,
            "effects" => self.effects = false,
            "effect-meshes" => self.effect_meshes = false,
            "decals" => self.decals = false,
            "footprints" => self.footprints = false,
            "distortion" => self.distortion = false,
            "effect-sheets" => self.effect_sheets = false,
            "effect-bands" => self.effect_bands = false,
            "effect-mesh-bands" => self.effect_mesh_bands = false,
            "effect-strip-bands" => self.effect_strip_bands = false,
            "stateless-effects" => self.stateless_effects = false,
            "skinning" => self.skinning = false,
            "ui" => self.ui = false,
            "inset" => self.insets = false,
            "focus" => self.focus = false,
            "sky" => self.sky.clear(),
            "water" => self.water = false,
            "ocean" => self.ocean = false,
            "ambient" => {
                self.probe_grid = false;
                self.reflection_probes = false;
            }
            "terrain" => self.terrain = false,
            "ice" => self.ice = false,
            "fades" => self.fades = false,
            "solid-fades" => self.solid_fades = false,
            "wet" => self.wet_surfaces = false,
            "cover" => self.cover_surfaces = false,
            "storm" => self.storm_sky = false,
            "optics" => self.sky_optics = false,
            "precipitation" => self.precipitation = false,
            "fog-volumes" => self.fog_volumes = false,
            "foliage-field" => self.foliage_field = false,
            "grass-trail" => self.grass_trail = false,
            "beams" => self.beams = false,
            "froxels" => self.froxels = false,
            "debug" => {
                self.debug_draw = false;
                self.color_vision.clear();
            }
            _ => self.meshes.retain(|key| format!("mesh {key}") != name),
        }
        listed
    }

    /// Adds what `other` lists: a warm-up asked for while another builds waits with every request since
    /// (`warm_up`), as a prewarm only adds.
    pub fn add(&mut self, other: &Self) {
        let Self {
            meshes,
            post,
            effects,
            effect_meshes,
            decals,
            footprints,
            distortion,
            effect_sheets,
            effect_bands,
            effect_mesh_bands,
            effect_strip_bands,
            stateless_effects,
            skinning,
            ui,
            insets,
            focus,
            sky,
            storm_sky,
            sky_optics,
            water,
            ocean,
            probe_grid,
            reflection_probes,
            wet_surfaces,
            cover_surfaces,
            precipitation,
            beams,
            froxels,
            terrain,
            ice,
            fog_volumes,
            foliage_field,
            grass_trail,
            fades,
            solid_fades,
            debug_draw,
            color_vision,
        } = other;
        self.meshes.extend(meshes.iter().copied());
        self.post |= *post;
        self.effects |= effects;
        self.effect_meshes |= effect_meshes;
        self.decals |= decals;
        self.footprints |= footprints;
        self.distortion |= distortion;
        self.effect_sheets |= effect_sheets;
        self.effect_bands |= effect_bands;
        self.effect_mesh_bands |= effect_mesh_bands;
        self.effect_strip_bands |= effect_strip_bands;
        self.stateless_effects |= stateless_effects;
        self.skinning |= skinning;
        self.ui |= ui;
        self.insets |= insets;
        self.focus |= focus;
        for material in sky {
            if !self.sky.contains(material) {
                self.sky.push(*material);
            }
        }
        self.storm_sky |= storm_sky;
        self.sky_optics |= sky_optics;
        self.water |= water;
        self.ocean |= ocean;
        self.probe_grid |= probe_grid;
        self.reflection_probes |= reflection_probes;
        self.wet_surfaces |= wet_surfaces;
        self.cover_surfaces |= cover_surfaces;
        self.precipitation |= precipitation;
        self.beams |= beams;
        self.froxels |= froxels;
        self.terrain |= terrain;
        self.ice |= ice;
        self.fog_volumes |= fog_volumes;
        self.foliage_field |= foliage_field;
        self.grass_trail |= grass_trail;
        self.fades |= fades;
        self.solid_fades |= solid_fades;
        self.debug_draw |= debug_draw;
        for dichromacy in color_vision {
            if !self.color_vision.contains(dichromacy) {
                self.color_vision.push(*dichromacy);
            }
        }
    }
}

#[derive(Default)]
struct Ledger {
    /// Open prewarms. While there are any, what's built is prewarmed, on whichever thread builds it.
    warming: AtomicU32,
    /// Other tiers' renderers being made with this ledger ([`PipelineBuilds::making_a_tier`]).
    tiers_made: AtomicU32,
    prewarmed: AtomicU32,
    first_use_builds: AtomicU32,
    rebuilt: AtomicU32,
    warmed_off_frame: AtomicU32,
    frame_thread_builds: AtomicU32,
    frame_waits: AtomicU32,
    /// Frames the renderer has started preparing, up to 2: from the second on, a build a frame waits on is a
    /// hitch.
    frames: AtomicU32,
    report: Mutex<FirstUseReport>,
    built: Mutex<Vec<BuiltPipeline>>,
}

thread_local! {
    /// Whether this thread is running a shader build's steps (`shader_builds`), which build one after another on
    /// one thread, inside its error scopes.
    static REBUILDING: Cell<bool> = const { Cell::new(false) };
}

/// While this lives, what its thread builds is an edit's rebuild rather than a first use.
pub(crate) struct Rebuilding(());

impl Rebuilding {
    pub(crate) fn begin() -> Self {
        REBUILDING.set(true);
        Self(())
    }
}

impl Drop for Rebuilding {
    fn drop(&mut self) {
        REBUILDING.set(false);
    }
}

/// While this lives, what's built is prewarmed, on whichever thread builds it.
#[must_use = "it counts builds as prewarmed only while it lives"]
pub struct PipelineWarmup(Arc<Ledger>);

impl fmt::Debug for PipelineWarmup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PipelineWarmup")
    }
}

impl Drop for PipelineWarmup {
    fn drop(&mut self) {
        self.0.warming.fetch_sub(1, Ordering::Relaxed);
    }
}

/// While this lives, another tier's renderer is being made with the ledger ([`PipelineBuilds::making_a_tier`]).
#[must_use = "the tier counts as being made only while it lives"]
pub(crate) struct MakingTier(Arc<Ledger>);

impl Drop for MakingTier {
    fn drop(&mut self) {
        self.0.tiers_made.fetch_sub(1, Ordering::Release);
    }
}

/// Pipelines the warm-up's threads have started building in this process, and those building at this moment
/// ([`warm_up_builds`]).
static WARM_UP_STARTED: AtomicU32 = AtomicU32::new(0);
static WARM_UP_BUILDING: AtomicU32 = AtomicU32::new(0);

/// The pipelines the warm-up's threads build, across the process (M5 X3): every renderer's, the one being made
/// on the pool among them, which no ledger of its own can say yet. What a traced frame reads beside its own
/// times, since a driver may hold a frame's GPU work behind compiles on other threads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WarmUpBuilds {
    /// Started since the process did.
    pub started: u32,
    /// Building at this moment.
    pub building: u32,
}

impl WarmUpBuilds {
    /// Those finished since the process started.
    #[must_use]
    pub const fn finished(self) -> u32 {
        self.started.saturating_sub(self.building)
    }
}

/// The pipelines the warm-up's threads have started and are building now, across the process: two atomic loads,
/// so a frame may read them as often as it likes.
#[must_use]
pub fn warm_up_builds() -> WarmUpBuilds {
    // Started first: a build that starts between the loads then counts as building and not yet started, so the
    // finished count can be one short for a read, never over and never going back.
    let started = WARM_UP_STARTED.load(Ordering::Relaxed);
    WarmUpBuilds { started, building: WARM_UP_BUILDING.load(Ordering::Relaxed) }
}

/// A pipeline building on a warm-up thread, counted while it lives.
struct Building;

impl Drop for Building {
    fn drop(&mut self) {
        WARM_UP_BUILDING.fetch_sub(1, Ordering::Relaxed);
    }
}

/// The route to a pipeline. See the [module docs](self). Clones share one ledger and one cache.
#[derive(Clone)]
pub(crate) struct PipelineBuilds {
    cache: Option<wgpu::PipelineCache>,
    /// Whether each creation waits for its turn.
    one_at_a_time: bool,
    ledger: Arc<Ledger>,
}

impl fmt::Debug for PipelineBuilds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PipelineBuilds").field("stats", &self.stats()).finish_non_exhaustive()
    }
}

impl PipelineBuilds {
    /// The route to `gpu`'s pipelines, with its cache, in the way its driver needs them made.
    pub(crate) fn of(gpu: &GpuContext) -> Self {
        Self {
            cache: gpu.pipeline_cache().cloned(),
            one_at_a_time: gpu.caps().one_pipeline_at_a_time,
            ledger: Arc::default(),
        }
    }

    /// A route with no cache, for a device whose driver takes its pipelines at once.
    #[cfg(test)]
    pub(crate) fn plain() -> Self {
        Self { cache: None, one_at_a_time: false, ledger: Arc::default() }
    }

    /// The pipeline cache, for the descriptor's `cache`.
    pub(crate) fn cache(&self) -> Option<&wgpu::PipelineCache> {
        self.cache.as_ref()
    }

    /// Counts what's built as prewarmed until what it returns drops.
    pub(crate) fn warming(&self) -> PipelineWarmup {
        self.ledger.warming.fetch_add(1, Ordering::Relaxed);
        PipelineWarmup(self.ledger.clone())
    }

    /// Builds a render pipeline for `family`.
    pub(crate) fn render(
        &self,
        device: &wgpu::Device,
        family: PipelineFamily,
        desc: &wgpu::RenderPipelineDescriptor<'_>,
    ) -> wgpu::RenderPipeline {
        let state = || {
            let depth = desc.depth_stencil.as_ref().map_or("none".to_owned(), |depth| {
                let test = depth.depth_compare.map_or("-".to_owned(), |test| format!("{test:?}"));
                let writes = if depth.depth_write_enabled == Some(true) { " written" } else { "" };
                let stencil = match depth.stencil == wgpu::StencilState::default() {
                    true => String::new(),
                    false => format!(" stencil {:?}", depth.stencil),
                };
                format!("{test}{writes}{stencil}")
            });
            let targets = desc.fragment.as_ref().map_or(&[][..], |state| state.targets);
            let targets: Vec<String> = targets
                .iter()
                .flatten()
                .map(|target| {
                    let blend = if target.blend.is_some() { " blended" } else { "" };
                    let writes = match target.write_mask == wgpu::ColorWrites::ALL {
                        true => String::new(),
                        false => format!(" {:?}", target.write_mask),
                    };
                    format!("{:?}{blend}{writes}", target.format)
                })
                .collect();
            format!(
                "{} {} depth {depth} cull {} into {} x{}",
                desc.vertex.entry_point.unwrap_or("-"),
                desc.fragment.as_ref().and_then(|state| state.entry_point).unwrap_or("-"),
                desc.primitive.cull_mode.map_or("-".to_owned(), |face| format!("{face:?}")),
                if targets.is_empty() { "depth alone".to_owned() } else { targets.join(" + ") },
                desc.multisample.count,
            )
        };
        let name = || {
            let fragment =
                desc.fragment.as_ref().map_or(&[][..], |state| state.compilation_options.constants);
            // A mesh's positions are the first per-vertex buffer's first attribute: its draw data is per instance.
            let per_vertex =
                |buffer: &&wgpu::VertexBufferLayout<'_>| buffer.step_mode == wgpu::VertexStepMode::Vertex;
            let positions = desc.vertex.buffers.iter().flatten().find(per_vertex);
            let format =
                positions.and_then(|buffer| buffer.attributes.first()).map(|attribute| attribute.format);
            name_of(desc.label, desc.vertex.compilation_options.constants, Some(fragment), format)
        };
        let (pipeline, keyed) = self.count(family, state, name);
        let labelled;
        let desc = match &keyed {
            Some(label) => {
                labelled = wgpu::RenderPipelineDescriptor { label: Some(label), ..desc.clone() };
                &labelled
            }
            None => desc,
        };
        let _building = self.building();
        let turn = self.turn();
        let stopwatch = sapphire_time::Stopwatch::start();
        let built = device.create_render_pipeline(desc);
        built_after(family, &pipeline, &stopwatch);
        drop(turn);
        built
    }

    /// Builds a compute pipeline for `family`.
    pub(crate) fn compute(
        &self,
        device: &wgpu::Device,
        family: PipelineFamily,
        desc: &wgpu::ComputePipelineDescriptor<'_>,
    ) -> wgpu::ComputePipeline {
        let state = || desc.entry_point.unwrap_or("-").to_owned();
        let name = || name_of(desc.label, desc.compilation_options.constants, None, None);
        let (pipeline, keyed) = self.count(family, state, name);
        let labelled;
        let desc = match &keyed {
            Some(label) => {
                labelled = wgpu::ComputePipelineDescriptor { label: Some(label), ..desc.clone() };
                &labelled
            }
            None => desc,
        };
        let _building = self.building();
        let turn = self.turn();
        let stopwatch = sapphire_time::Stopwatch::start();
        let built = device.create_compute_pipeline(desc);
        built_after(family, &pipeline, &stopwatch);
        drop(turn);
        built
    }

    /// Waits for this thread's turn to create a pipeline where the device's driver can't have two at once, and says how
    /// long that took in the log: a creation's own time leaves it out.
    fn turn(&self) -> Option<PipelineTurn> {
        self.one_at_a_time.then(|| {
            let stopwatch = sapphire_time::Stopwatch::start();
            let turn = PipelineTurn::wait();
            let waited = tenths_of_ms(&stopwatch);
            if waited > 0.0 {
                tracing::debug!(target: LOG_TARGET, ms = waited, "waited for a turn at a pipeline");
            }
            turn
        })
    }

    /// Marks another tier's renderer as being made with these builds, until what it returns drops: it builds on the
    /// warm-up's threads as frames go on, and each of its pipelines counts as prewarmed.
    pub(crate) fn making_a_tier(&self) -> MakingTier {
        self.ledger.tiers_made.fetch_add(1, Ordering::Relaxed);
        MakingTier(self.ledger.clone())
    }

    /// Whether another tier's renderer is being made with these builds.
    pub(crate) fn is_making_a_tier(&self) -> bool {
        self.ledger.tiers_made.load(Ordering::Acquire) > 0
    }

    /// Counts a pipeline building on a warm-up thread ([`warm_up_builds`]) until what it returns drops.
    fn building(&self) -> Option<Building> {
        sapphire_jobs::on_warm_up_thread().then(|| {
            WARM_UP_STARTED.fetch_add(1, Ordering::Relaxed);
            WARM_UP_BUILDING.fetch_add(1, Ordering::Relaxed);
            Building
        })
    }

    /// Counts a build and returns its name for timing and its optional GPU label from the same values.
    fn count(
        &self,
        family: PipelineFamily,
        state: impl FnOnce() -> String,
        name: impl FnOnce() -> String,
    ) -> (String, Option<String>) {
        let label = KEY_LABELS.load(Ordering::Relaxed);
        let ledger = &self.ledger;
        // On the warm-up's threads, no frame waits.
        let off_frame = sapphire_jobs::on_warm_up_thread();
        let rebuilding = REBUILDING.get();
        let pipeline = name();
        if rebuilding {
            ledger.rebuilt.fetch_add(1, Ordering::Relaxed);
            if off_frame {
                ledger.warmed_off_frame.fetch_add(1, Ordering::Relaxed);
            }
            let keyed = label.then(|| format!("{pipeline} ({})", state()));
            return (pipeline, keyed);
        }
        let built = BuiltPipeline { family, pipeline: pipeline.clone(), state: state() };
        let keyed = label.then(|| format!("{} ({})", built.pipeline, built.state));
        tracing::debug!(target: LOG_TARGET, %family, pipeline = %built.pipeline, state = %built.state, off_frame, "a pipeline builds");
        ledger.built.lock().unwrap_or_else(PoisonError::into_inner).push(built);
        if off_frame || ledger.warming.load(Ordering::Relaxed) > 0 {
            ledger.prewarmed.fetch_add(1, Ordering::Relaxed);
        } else {
            ledger.first_use_builds.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(
                target: LOG_TARGET,
                %family,
                %pipeline,
                "a pipeline built on first use, stalling what wanted it: list it in the load's inventory"
            );
            self.report().builds.push(FirstUseBuild { family, pipeline: pipeline.clone() });
        }
        if off_frame {
            ledger.warmed_off_frame.fetch_add(1, Ordering::Relaxed);
        } else if ledger.frames.load(Ordering::Relaxed) > 1 {
            ledger.frame_thread_builds.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(
                target: LOG_TARGET,
                %family,
                %pipeline,
                "a pipeline built on a frame's thread after the first frame: warm it up off the frame"
            );
            self.report().on_frame.push(FirstUseBuild { family, pipeline: pipeline.clone() });
        }
        (pipeline, keyed)
    }

    /// The renderer starts preparing a frame: from the second on, a build a frame waits on is a hitch.
    pub(crate) fn frame_started(&self) {
        let frames = &self.ledger.frames;
        if frames.load(Ordering::Relaxed) < 2 {
            frames.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// The frame's thread is about to wait for the warm-up: a hitch past the first frame.
    pub(crate) fn frame_waits(&self) {
        if self.ledger.frames.load(Ordering::Relaxed) > 1 {
            self.ledger.frame_waits.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(target: LOG_TARGET, "a frame waited for the pipeline warm-up after the first frame");
        }
    }

    /// Says `keys` drew first-use builds with no inventory having listed them, once each.
    pub(crate) fn unlisted(&self, keys: impl IntoIterator<Item = PipelineKey>) {
        let mut report = self.report();
        for key in keys {
            if !report.keys.contains(&key) {
                report.keys.push(key);
            }
        }
    }

    pub(crate) fn stats(&self) -> PipelineStats {
        let ledger = &self.ledger;
        PipelineStats {
            prewarmed: ledger.prewarmed.load(Ordering::Relaxed),
            first_use_builds: ledger.first_use_builds.load(Ordering::Relaxed),
            rebuilt: ledger.rebuilt.load(Ordering::Relaxed),
            warmed_off_frame: ledger.warmed_off_frame.load(Ordering::Relaxed),
            frame_thread_builds: ledger.frame_thread_builds.load(Ordering::Relaxed),
            frame_waits: ledger.frame_waits.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn first_use_report(&self) -> FirstUseReport {
        self.report().clone()
    }

    pub(crate) fn built(&self) -> Vec<BuiltPipeline> {
        self.ledger.built.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn report(&self) -> std::sync::MutexGuard<'_, FirstUseReport> {
        self.ledger.report.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A pipeline's name in a report: its label, the constants it sets, and the format of its first per-vertex
/// attribute, which is a mesh pipeline's position format.
fn name_of(
    label: Option<&str>,
    first: &[(&str, f64)],
    fragment: Option<&[(&str, f64)]>,
    format: Option<wgpu::VertexFormat>,
) -> String {
    let mut name = label.unwrap_or("unlabeled").to_owned();
    // A compute descriptor has just one set. Only identical overrides in both render stages
    // share a name. Preserve explicit zeroes, which may disable a nonzero shader default.
    for &(constant, value) in first {
        let stage =
            if fragment.is_some_and(|other| !other.contains(&(constant, value))) { "@vs" } else { "" };
        name.push_str(&format!(" {constant}={value}{stage}"));
    }
    for &(constant, value) in fragment.unwrap_or_default() {
        if !first.contains(&(constant, value)) {
            name.push_str(&format!(" {constant}={value}@fs"));
        }
    }
    if let Some(format) = format {
        name.push_str(&format!(" {format:?}"));
    }
    name
}

/// Says a build of `pipeline` ended, with how long it took since `stopwatch` started (M6 Z1d): beside `a pipeline
/// builds` at its start, a log then measures every build, not just the mesh pipelines'.
fn built_after(family: PipelineFamily, pipeline: &str, stopwatch: &sapphire_time::Stopwatch) {
    tracing::debug!(target: LOG_TARGET, %family, pipeline, ms = tenths_of_ms(stopwatch), "built a pipeline");
}

/// Milliseconds since `stopwatch` started, to a tenth.
fn tenths_of_ms(stopwatch: &sapphire_time::Stopwatch) -> f64 {
    (stopwatch.elapsed().as_secs_f64() * 10_000.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::*;

    /// Test code that makes a pipeline of its own, none of which a renderer ever draws through.
    const OTHER_ROUTES: [&str; 14] = [
        // The route itself.
        "crates/sapphire_render/src/pipeline_builds.rs",
        // Writes and reads a probe array to prove what `GpuCaps` says of cube arrays, with no renderer.
        "crates/sapphire_rhi/src/caps/gpu_tests.rs",
        // Runs a shader's own functions on values only the GPU sees: `#[cfg(test)]`, with no renderer.
        "crates/sapphire_render/src/shaders.rs",
        // Runs `frame.wgsl`'s shelter filter, gathered and loaded, over maps of its own, with no renderer (M6 V5d).
        "crates/sapphire_render/src/precipitation/gpu_tests.rs",
        // Draws the sky's shader into a target of its own, with no renderer.
        "crates/sapphire_render/src/sky/gpu_tests.rs",
        // Rasterises terrain's patches through its fetch to find cracks and read heights, with no renderer.
        "crates/sapphire_render/src/terrain/draw_tests.rs",
        // Evaluates stateless particles on the GPU to compare them with their CPU reference, with no renderer.
        "crates/sapphire_render/tests/gpu/procedural_particles.rs",
        // Draws one quad with a pixel occluded to see whether a depth-killed fragment runs whole for its
        // quad's derivatives, with no renderer.
        "crates/sapphire_render/tests/gpu/render/killed_fragments.rs",
        // Samples textures to prove they uploaded, with no renderer.
        "crates/sapphire_render/tests/gpu/texture.rs",
        // Sums the water's waves on the GPU to compare them with the CPU twin, with no renderer (M6 H1a).
        "crates/sapphire_render/tests/gpu/water.rs",
        // Reads the caustics' pattern's mean and spread on the GPU, with no renderer (M6 H4).
        "crates/sapphire_render/tests/gpu/water/caustics.rs",
        // Evaluates screen-space reflection ray refinement in an isolated compute shader.
        "crates/sapphire_render/tests/gpu/wet/ssr.rs",
        // Samples the wind field on the GPU to compare it with the CPU sampler, with no renderer.
        "crates/sapphire_render/tests/gpu/wind.rs",
        // Draws a ramp into a texture for a pane to show, with no renderer.
        "tools/sapphire_editor/tests/viewport.rs",
    ];

    /// Counts a build named `name`.
    fn count(builds: &PipelineBuilds, family: PipelineFamily, name: &str) {
        let _ = builds.count(family, String::new, || name.to_owned());
    }

    fn rust_files(dir: &Path, files: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).expect("a source directory") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                rust_files(&path, files);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                files.push(path);
            }
        }
    }

    /// Fails when a new route to a pipeline appears anywhere in the workspace: it would build past the count.
    /// Give it a family and go through [`PipelineBuilds`] (the module docs).
    #[test]
    fn every_pipeline_goes_through_the_route() {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut files = Vec::new();
        for dir in ["apps", "crates", "game", "tools", "xtask"] {
            rust_files(&workspace.join(dir), &mut files);
        }
        assert!(files.len() > 500, "the scan reads the workspace: {} files", files.len());
        let mut routes = Vec::new();
        for path in files {
            let relative = path.strip_prefix(&workspace).expect("under the workspace");
            let relative = relative.to_str().expect("a UTF-8 path").replace('\\', "/");
            let text = fs::read_to_string(&path).expect("a source file");
            // Spelled apart, so this file doesn't find itself saying them.
            for method in [concat!("create_render", "_pipeline"), concat!("create_compute", "_pipeline")] {
                if text.contains(method) {
                    routes.push(relative.clone());
                }
            }
        }
        routes.retain(|route| !OTHER_ROUTES.contains(&route.as_str()));
        assert_eq!(routes, Vec::<String>::new(), "these build pipelines past `PipelineBuilds`");
    }

    #[test]
    fn a_name_says_the_label_the_constants_on_and_the_format() {
        let name = name_of(
            Some("surface"),
            &[("A", 1.0), ("B", 0.0)],
            Some(&[("A", 1.0), ("C", 2.0)]),
            Some(wgpu::VertexFormat::Float32x3),
        );
        assert_eq!(name, "surface A=1 B=0@vs C=2@fs Float32x3");
        assert_eq!(name_of(None, &[], None, None), "unlabeled");
        assert_eq!(name_of(None, &[("A", 0.0)], None, None), "unlabeled A=0");
        let both = name_of(None, &[("A", 0.0)], Some(&[("A", 1.0)]), None);
        assert_eq!(both, "unlabeled A=0@vs A=1@fs");
    }

    /// A pipeline built before a constant its load decides was known is the same but for that constant; a wet
    /// frame's surface is another, kept beside the dry one's.
    #[test]
    fn a_pipeline_built_again_is_itself_but_for_the_loads_constants() {
        let built = |pipeline: &str| {
            let state = "vs fs depth Greater cull Back into Rgba16Float".to_owned();
            BuiltPipeline { family: PipelineFamily::Mesh, pipeline: pipeline.to_owned(), state }
        };
        let early = built("environment SHADOWS=1 Unorm16x4");
        let late = built("environment FOG_VOLUMES=8 SHADOWS=1 CLOUD_SHADOWS=1 AMBIENT_PROBES=1 Unorm16x4");
        let wet = built("environment FOG_VOLUMES=8 SHADOWS=1 WET_SURFACES=1 Unorm16x4");
        assert_ne!(early, late);
        assert_eq!(early.without_load_constants(), late.without_load_constants());
        assert_ne!(late.without_load_constants(), wet.without_load_constants());
        let builds = PipelineBuilds::plain();
        count(&builds, PipelineFamily::Sky, "sky");
        {
            let _rebuilding = Rebuilding::begin();
            count(&builds, PipelineFamily::Sky, "an edit's");
        }
        let names: Vec<String> = builds.built().into_iter().map(|built| built.pipeline).collect();
        assert_eq!(names, ["sky"], "in order, but for an edit's");
    }

    #[test]
    fn a_rebuild_on_its_thread_isnt_a_first_use_on_another() {
        let builds = PipelineBuilds::plain();
        {
            let _rebuilding = Rebuilding::begin();
            count(&builds, PipelineFamily::Post, "a rebuild");
            std::thread::scope(|scope| {
                scope.spawn(|| count(&builds, PipelineFamily::Sky, "sky"));
            });
        }
        let stats = builds.stats();
        assert_eq!((stats.rebuilt, stats.first_use_builds), (1, 1));
        assert_eq!(
            builds.first_use_report().builds,
            [FirstUseBuild { family: PipelineFamily::Sky, pipeline: "sky".to_owned() }]
        );
    }

    #[test]
    fn what_a_prewarm_builds_on_any_thread_is_prewarmed_and_nothing_after() {
        let builds = PipelineBuilds::plain();
        let warming = builds.warming();
        let nested = builds.warming();
        drop(nested);
        count(&builds, PipelineFamily::Post, "no name");
        std::thread::scope(|scope| {
            scope.spawn(|| count(&builds, PipelineFamily::Post, "no name"));
        });
        drop(warming);
        assert_eq!(builds.stats(), PipelineStats { prewarmed: 2, ..PipelineStats::default() });
        count(&builds, PipelineFamily::Ui, "ui");
        assert_eq!(
            builds.stats(),
            PipelineStats { prewarmed: 2, first_use_builds: 1, ..PipelineStats::default() }
        );
        assert_eq!(builds.stats().built(), 3);
    }

    /// Error scopes are per thread in wgpu 30, so a build on the job pool scopes itself on the thread that runs it.
    /// What wgpu refuses then reaches that build's scope alone, whichever thread the pool gave it (the waiting thread
    /// runs some), and neither the waiting thread's own scope nor the device's uncaptured handler sees it. M4's
    /// warm-up builds on this (H0).
    #[test]
    #[ignore = "needs a GPU"]
    fn a_build_refused_on_the_pool_reaches_only_its_own_scope() {
        use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc};

        use crate::shader_builds::scope_error;

        /// The one build whose fragment entry point doesn't exist.
        const REFUSED: usize = 5;
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        let device = gpu.device().clone();
        let uncaptured = Arc::new(AtomicU32::new(0));
        let counted = uncaptured.clone();
        device.on_uncaptured_error(Arc::new(move |_| {
            counted.fetch_add(1, Ordering::Relaxed);
        }));
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(
                "@vertex fn vs() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }
                 @fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }"
                    .into(),
            ),
        });
        let builds = PipelineBuilds::of(&gpu);
        let _warming = builds.warming();
        let waiting = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let caught = sapphire_jobs::scope(|scope| {
            for build in 0..16 {
                let (device, module, builds) = (device.clone(), module.clone(), builds.clone());
                scope.spawn(move || {
                    let fragment = if build == REFUSED { "missing" } else { "fs" };
                    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
                    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
                    builds.render(
                        &device,
                        PipelineFamily::Debug,
                        &wgpu::RenderPipelineDescriptor {
                            label: None,
                            layout: None,
                            vertex: wgpu::VertexState {
                                module: &module,
                                entry_point: Some("vs"),
                                compilation_options: Default::default(),
                                buffers: &[],
                            },
                            primitive: Default::default(),
                            depth_stencil: None,
                            multisample: Default::default(),
                            fragment: Some(wgpu::FragmentState {
                                module: &module,
                                entry_point: Some(fragment),
                                compilation_options: Default::default(),
                                targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
                            }),
                            multiview_mask: None,
                            cache: None,
                        },
                    );
                    let internal = scope_error(internal.pop());
                    let validation = scope_error(validation.pop());
                    internal.or(validation).is_some()
                });
            }
        });
        assert!(
            scope_error(waiting.pop()).is_none(),
            "the waiting thread's own scope sees no worker's refusal"
        );
        let refused: Vec<usize> =
            caught.iter().enumerate().filter(|&(_, &refused)| refused).map(|(build, _)| build).collect();
        assert_eq!(refused, [REFUSED], "only the refused build's scope caught it");
        assert_eq!(uncaptured.load(Ordering::Relaxed), 0, "nothing reached the uncaptured handler");
        assert_eq!(builds.stats().prewarmed, 16);
    }

    /// Where the driver can't have two threads creating pipelines, both kinds of build wait for the one before to
    /// end, whichever route it goes by; elsewhere nothing waits.
    #[test]
    #[ignore = "needs a GPU"]
    fn creations_take_turns_where_the_driver_needs_it() {
        use std::sync::mpsc;
        use std::time::Duration;

        use sapphire_rhi::{GpuContextDesc, GpuInstance, GpuInstanceDesc};

        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        let module = gpu.device().create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(
                "@vertex fn vs() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }
                 @compute @workgroup_size(1) fn cs() {}"
                    .into(),
            ),
        });
        let render = |builds: &PipelineBuilds| {
            let vertex = wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            };
            let desc = wgpu::RenderPipelineDescriptor {
                label: None,
                layout: None,
                vertex,
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: None,
                multiview_mask: None,
                cache: None,
            };
            builds.render(gpu.device(), PipelineFamily::Debug, &desc);
        };
        let compute = |builds: &PipelineBuilds| {
            let desc = wgpu::ComputePipelineDescriptor {
                label: None,
                layout: None,
                module: &module,
                entry_point: Some("cs"),
                compilation_options: Default::default(),
                cache: None,
            };
            builds.compute(gpu.device(), PipelineFamily::Debug, &desc);
        };
        let turns = PipelineBuilds { one_at_a_time: true, ..PipelineBuilds::plain() };
        for build in [&render as &(dyn Fn(&PipelineBuilds) + Sync), &compute] {
            let other = turns.turn();
            std::thread::scope(|scope| {
                let (done, built) = mpsc::channel();
                scope
                    .spawn(|| build(&PipelineBuilds::plain()))
                    .join()
                    .expect("no turn asked, none waited for");
                scope.spawn(move || {
                    build(&PipelineBuilds { one_at_a_time: true, ..PipelineBuilds::plain() });
                    done.send(()).expect("the test waits");
                });
                assert!(built.recv_timeout(Duration::from_millis(200)).is_err(), "another's turn isn't over");
                drop(other);
                built.recv_timeout(Duration::from_secs(60)).expect("its turn came");
            });
        }
    }

    #[test]
    fn past_the_first_frame_a_build_off_the_warm_up_is_a_hitch_and_one_on_it_isnt() {
        let builds = PipelineBuilds::plain();
        let warming = builds.warming();
        builds.frame_started();
        count(&builds, PipelineFamily::Post, "the first frame's builds are no hitch");
        builds.frame_waits();
        builds.frame_started();
        count(&builds, PipelineFamily::Sky, "sky");
        let (sender, receiver) = std::sync::mpsc::channel();
        let off = builds.clone();
        sapphire_jobs::spawn_warm_up(move || {
            count(&off, PipelineFamily::Mesh, "a warm-up's build is no hitch");
            sender.send(()).expect("the test waits");
        });
        receiver.recv().expect("the warm-up ran");
        {
            let _rebuilding = Rebuilding::begin();
            count(&builds, PipelineFamily::Post, "an edit's rebuild is no hitch");
        }
        builds.frame_waits();
        drop(warming);
        let stats = builds.stats();
        assert_eq!((stats.prewarmed, stats.rebuilt, stats.first_use_builds), (3, 1, 0));
        assert_eq!((stats.warmed_off_frame, stats.frame_thread_builds, stats.frame_waits), (1, 1, 1));
        assert_eq!(stats.hitches(), 2);
        let report = builds.first_use_report();
        assert_eq!(
            report.on_frame,
            [FirstUseBuild { family: PipelineFamily::Sky, pipeline: "sky".to_owned() }]
        );
        assert!(
            report.to_string().contains("1 built on a frame's thread after the first frame:\n  sky: sky")
        );
    }

    /// A build on a warm-up thread counts as building while it runs and finished after; one on any other
    /// thread isn't the warm-up's. Other tests build at once in this process, so the counts only bound.
    #[test]
    fn the_warm_ups_builds_count_while_they_run() {
        let builds = PipelineBuilds::plain();
        assert!(builds.building().is_none(), "the test's thread isn't the warm-up's");
        let before = warm_up_builds();
        let (held, release) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
        let off = builds.clone();
        sapphire_jobs::spawn_warm_up(move || {
            let building = off.building();
            held.0.send(building.is_some()).expect("the test waits");
            release.1.recv().expect("the test lets it go");
        });
        assert!(held.1.recv().expect("the warm-up ran"), "a warm-up thread's build counts");
        let during = warm_up_builds();
        assert!(during.building >= 1 && during.started > before.started, "{before:?} then {during:?}");
        release.0.send(()).expect("it waits");
        // Its count drops as it ends, after the send: wait for that, boundedly.
        for _ in 0..1000 {
            if warm_up_builds().finished() > before.finished() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("the build never counted as finished: {before:?} then {:?}", warm_up_builds());
    }

    /// A tier counts as being made from the ask until its renderer is, on every clone of the live renderer's builds.
    #[test]
    fn a_tier_is_being_made_until_its_mark_drops() {
        let builds = PipelineBuilds::plain();
        let next = builds.clone();
        assert!(!builds.is_making_a_tier());
        let (first, second) = (builds.making_a_tier(), next.making_a_tier());
        drop(first);
        assert!(builds.is_making_a_tier() && next.is_making_a_tier(), "the second is still being made");
        drop(second);
        assert!(!builds.is_making_a_tier());
        assert!(!PipelineBuilds::plain().is_making_a_tier(), "another renderer's builds");
    }

    #[test]
    fn an_unlisted_key_is_named_once() {
        let builds = PipelineBuilds::plain();
        let key = PipelineKey {
            family: sapphire_assets::material::MaterialFamily::Environment,
            flags: sapphire_assets::material::MaterialFlags::empty(),
            format: sapphire_assets::mesh::PositionFormat::Unorm16,
            reflection: false,
        };
        builds.unlisted([key, key]);
        builds.unlisted([key]);
        assert_eq!(builds.first_use_report().keys, [key]);
        assert!(builds.first_use_report().to_string().contains("mesh environment"));
    }
}
