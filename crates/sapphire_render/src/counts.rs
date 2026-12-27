//! What a frame submits, pass by pass (M5 B4): the draw calls, the instances and triangles they draw,
//! the mesh draws each pass looked at and what left the rest out, and the levels of detail drawn.
//! [`RenderStats::passes`](crate::RenderStats::passes) publishes them (rule R9), for the bench's rows,
//! the debug overlay and a playtest's report.
//!
//! - **Counted where the calls are made,** as each pass records: a mesh draw's group of draws
//!   (`MeshDraws`, the `draw` module) keeps a plain [`PassCounts`] on its stack and adds it to its pass's
//!   counters once, at the group's end; a pass of a few calls (the sky, the effects' sprites and
//!   effect meshes, post, the interface) adds what it drew once. Passes record on several threads at once, so each pass's
//!   counters are relaxed atomics only it adds to; a frame's adds are a few dozen. Nothing allocates,
//!   hashes or reads a clock, so the counters are on in every build, shipping ones too.
//! - **A frame's, read after its graph ran.** [`Renderer::record`](crate::Renderer::record) zeroes them,
//!   and the passes add as the graph executes; a pass the graph culled, or a frame that never ran, leaves
//!   its counts at zero. Read between a frame's record and its execution, they're zero.
//! - **"Culled" says by what:** a mesh draw a pass looked at and didn't draw counts against the first of
//!   its tests that left it out ([`PassCounts::culled_by_frustum`], [`PassCounts::culled_by_pass`],
//!   [`PassCounts::culled_by_cutoff`], and since M5 D3 [`PassCounts::culled_by_distance`] and
//!   [`PassCounts::culled_by_size`]). Draws of another view (an inset's, the world's) and of another
//!   set (an outline pass's surfaces without a hull) aren't looked at.
//! - **Levels of detail:** every mesh instance drawn counts in [`PassCounts::levels`] by the level it
//!   drew: a static draw's chosen level since M5 D4 (the `levels` module), level 0 for what deforms
//!   until m5-plan D5. A submesh its level simplified away isn't looked at, so `considered` still sums
//!   what was drawn and what was culled. The main view's switches of level are `RenderStats::levels`.
//! - **A run is one call** (M5 D2): equal neighbours in a view's list draw as one instanced call, which
//!   counts one in [`PassCounts::draws`] and its instances in [`PassCounts::instances`],
//!   [`PassCounts::triangles`], [`PassCounts::considered`] and the levels, as its draws counted one by
//!   one.
//! - **State changes** (M5 D1, [`StateChanges`]): the pipelines the mesh passes set, the materials they
//!   bind and the vertex buffers they bind for meshes' streams, the whole frame's together. What an
//!   order of each view's draws buys is exact here, where time is noisy.
//! - **The far world** (M6 J7, [`PassCounts::far_draws`] and [`PassCounts::far_triangles`]): of a pass's
//!   mesh draws, those whose instance's bounds lie wholly past each of [`FAR_METERS`] from the main view's
//!   camera, and their triangles, whatever view the pass draws: what a far impostor, a cluster hierarchy
//!   or a coarser cell could take, which no culling does. Each instance of a run counts by its own
//!   bounds, as [`PassCounts::levels`] counts it.
//! - **The far cells** (M6 J7b, [`PassCounts::cell_draws`] and [`PassCounts::cell_triangles`]): of those, the
//!   zone cells' instances whose whole cell lies past each distance (the `view_cull` module's cell band), what
//!   a cell's merged proxy could stand in for: a cell straddling a distance keeps all its instances.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::inset::MAX_INSETS;
use crate::shadows::MAX_CASCADES;
use crate::view_cull::Verdict;

/// The levels of detail [`PassCounts::levels`] tells apart: LOD0 and the cook's three coarser levels
/// (spec §5.27). A deeper level counts in the last.
pub const MESH_LEVELS: usize = 4;

/// The distances from the main view's camera, in meters, that [`PassCounts::far_draws`] counts mesh draws
/// wholly past (M6 J7), nearest first: 64 m is m6-plan J7's line, and the two beside it show the curve.
pub const FAR_METERS: [f32; 3] = [32.0, 64.0, 128.0];

/// Of [`FAR_METERS`], the index of 64 m: what the bench's frame rows and the unseen draws split by.
pub const PAST_64_M: usize = 1;

/// What one pass submitted in a frame, or the frame's sum ([`FrameCounts::total`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PassCounts {
    /// Draw calls submitted: mesh draws, outline hulls, the sky, the effects' quads, fullscreen
    /// triangles and the interface's batches.
    pub draws: u32,
    /// Instances those calls drew: a mesh draw's (a run's draws, M5 D2), each sprite or batch of quads
    /// its own.
    pub instances: u32,
    /// Triangles those calls drew, every instance's: a mesh draw's index range over three, a hull's the
    /// same as its surface's.
    pub triangles: u64,
    /// Of [`Self::triangles`], the anime character family's (M6 B6): its surfaces', eyes' and outline
    /// hulls', whether skinned or static.
    pub character_triangles: u64,
    /// Of [`Self::draws`], the anime character family's whose material binds a control map (M6 K4), surfaces'
    /// and outline hulls' both: a material whose cook folded its map into its regions binds none, so the
    /// count falls as the fold reaches a scene's figures. A run counts one, as in [`Self::draws`].
    pub control_draws: u32,
    /// Of [`Self::draws`], outline hulls.
    pub outline_draws: u32,
    /// Mesh draws the pass looked at: those of its set (surfaces, hulls, eyes through hair) standing in
    /// its view, drawn or culled.
    pub considered: u32,
    /// Of those, the ones their view's frustum left out (the `view_cull` module): the main pass, both
    /// prepasses, the debug views' replays and each inset's passes. A shadow view's own volume counts
    /// in [`Self::culled_by_pass`].
    pub culled_by_frustum: u32,
    /// Of those, the ones the pass's own pick left out: a cascade's caster test, a character map's
    /// character, the character prepass's listed characters. The casters a receiver reads (M5 L12's
    /// planner) are chosen in shading and leave no draw out, so they don't count here; a masked caster
    /// (an alpha-tested character variant) is a mesh draw of its pass like any other.
    pub culled_by_pass: u32,
    /// Of those, outline hulls past their material's distance cutoff
    /// ([`RenderStats::outlines_culled`](crate::RenderStats::outlines_culled) counts them by instance).
    pub culled_by_cutoff: u32,
    /// Of those, the ones past their tier's culling distance (M5 D3, `CullingThresholds::distance`): in
    /// the world's views and every cascade.
    pub culled_by_distance: u32,
    /// Of those, the ones smaller than their tier's least size (M5 D3): in output pixels in the world's
    /// views (`CullingThresholds::least_pixels`), in a cascade's own texels in it
    /// (`CullingThresholds::least_texels`).
    pub culled_by_size: u32,
    /// Mesh instances by the level of detail they drew, LOD0 first. They sum to the pass's mesh
    /// instances.
    pub levels: [u32; MESH_LEVELS],
    /// Of the mesh instances drawn, those whose bounds lie wholly past each of [`FAR_METERS`] from the
    /// main view's camera (M6 J7): the first counts past 32 m, so it holds the second's.
    pub far_draws: [u32; FAR_METERS.len()],
    /// Their triangles, as [`Self::far_draws`] counts them.
    pub far_triangles: [u64; FAR_METERS.len()],
    /// Of the mesh instances drawn, a zone cell's whose whole cell lies past each of [`FAR_METERS`] from the
    /// main view's camera (M6 J7b): each within the [`Self::far_draws`] beside it.
    pub cell_draws: [u32; FAR_METERS.len()],
    /// Their triangles, as [`Self::cell_draws`] counts them.
    pub cell_triangles: [u64; FAR_METERS.len()],
    /// Render passes the pass began after its first (M6 H4b): the main pass's second, which loads the scene's
    /// colour again and holds the scene prepass's depth read-only for what samples it (the refraction's water, the
    /// cards, a dive over `MainDepth::FromPrepass`). 0 for every other pass.
    pub split_render_passes: u32,
}

impl PassCounts {
    /// One draw call of `instances` instances of `triangles` triangles each, that isn't a scene mesh's
    /// (an effect mesh is one of these: it has no level).
    pub(crate) fn call(instances: u32, triangles: u64) -> Self {
        Self { draws: 1, instances, triangles: u64::from(instances) * triangles, ..Self::default() }
    }

    /// One fullscreen triangle.
    pub(crate) fn fullscreen() -> Self {
        Self::call(1, 1)
    }

    /// A mesh draw call of `instances` instances (a run of draws, M5 D2) of `indices` indices each at
    /// `level`, an outline hull or not.
    pub(crate) fn mesh_call(&mut self, instances: u32, indices: u32, level: u8, outline: bool) {
        self.draws += 1;
        self.instances += instances;
        self.triangles += u64::from(instances) * u64::from(indices / 3);
        self.outline_draws += u32::from(outline);
        self.levels[usize::from(level).min(MESH_LEVELS - 1)] += instances;
    }

    /// One mesh instance drawn of `triangles`, `band` of [`FAR_METERS`] from the main view's camera: past the
    /// first `band` of them (M6 J7, the `view_cull` module's band), and its zone cell, if it is one's, past the
    /// first `cell_band` (M6 J7b). Counted beside [`Self::mesh_call`], an instance at a time, so a run's
    /// instances count each by its own bounds.
    pub(crate) fn far(&mut self, band: u8, cell_band: u8, triangles: u32) {
        let past = usize::from(band).min(FAR_METERS.len());
        for (draws, sum) in self.far_draws[..past].iter_mut().zip(&mut self.far_triangles[..past]) {
            *draws += 1;
            *sum += u64::from(triangles);
        }
        let past = usize::from(cell_band).min(FAR_METERS.len());
        for (draws, sum) in self.cell_draws[..past].iter_mut().zip(&mut self.cell_triangles[..past]) {
            *draws += 1;
            *sum += u64::from(triangles);
        }
    }

    /// These counts, a group of draws of one surface variant's, with their triangles counted as characters'
    /// where the variant is an anime character's (`characters`).
    #[must_use]
    pub(crate) fn of_characters(self, characters: bool) -> Self {
        Self { character_triangles: if characters { self.triangles } else { 0 }, ..self }
    }

    /// One more mesh draw left out by `verdict`'s test (`view_cull`), or by the pass's own pick
    /// for a shadow view's volume ([`Verdict::Frustum`] there): none for one drawn.
    pub(crate) fn count_culled(&mut self, verdict: Verdict) {
        match verdict {
            // A swap's slot isn't looked at: its cell's other self is (M6 J7b).
            Verdict::Drawn | Verdict::Swapped => {}
            Verdict::Frustum => self.culled_by_frustum += 1,
            Verdict::Distance => self.culled_by_distance += 1,
            Verdict::Size => self.culled_by_size += 1,
        }
    }

    /// Mesh instances drawn, counted in [`Self::levels`]: a call a draw before runs (M5 D2).
    pub fn mesh_instances(&self) -> u32 {
        self.levels.iter().sum()
    }

    /// Mesh draws looked at and left out, by any test.
    pub fn culled(&self) -> u32 {
        self.culled_by_frustum
            + self.culled_by_pass
            + self.culled_by_cutoff
            + self.culled_by_distance
            + self.culled_by_size
    }

    /// `self` and `other` together.
    #[must_use]
    pub fn plus(&self, other: &Self) -> Self {
        let mut levels = self.levels;
        for (level, other) in levels.iter_mut().zip(other.levels) {
            *level += other;
        }
        let far_draws = std::array::from_fn(|band| self.far_draws[band] + other.far_draws[band]);
        let far_triangles = std::array::from_fn(|band| self.far_triangles[band] + other.far_triangles[band]);
        let cell_draws = std::array::from_fn(|band| self.cell_draws[band] + other.cell_draws[band]);
        let cell_triangles =
            std::array::from_fn(|band| self.cell_triangles[band] + other.cell_triangles[band]);
        Self {
            draws: self.draws + other.draws,
            instances: self.instances + other.instances,
            triangles: self.triangles + other.triangles,
            character_triangles: self.character_triangles + other.character_triangles,
            control_draws: self.control_draws + other.control_draws,
            outline_draws: self.outline_draws + other.outline_draws,
            considered: self.considered + other.considered,
            culled_by_frustum: self.culled_by_frustum + other.culled_by_frustum,
            culled_by_pass: self.culled_by_pass + other.culled_by_pass,
            culled_by_cutoff: self.culled_by_cutoff + other.culled_by_cutoff,
            culled_by_distance: self.culled_by_distance + other.culled_by_distance,
            culled_by_size: self.culled_by_size + other.culled_by_size,
            levels,
            far_draws,
            far_triangles,
            cell_draws,
            cell_triangles,
            split_render_passes: self.split_render_passes + other.split_render_passes,
        }
    }
}

/// What each pass of a frame submitted (see the [module docs](self)). Passes that draw nothing, the
/// uploads, skinning, light clusters, the sky cube's face, the ambient pass and the face maps' compute
/// pass, have no entry. The ambient pass's dispatches count in [`AmbientStats::dispatches`], and of
/// them the reflection probes' composition and prefilter (M5 L3) in
/// [`AmbientStats::probe_dispatches`]: probes add no draw, only shading in the passes that read them.
///
/// [`AmbientStats::dispatches`]: crate::AmbientStats::dispatches
/// [`AmbientStats::probe_dispatches`]: crate::AmbientStats::probe_dispatches
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameCounts {
    /// The character prepass: the listed characters' surfaces.
    pub character_prepass: PassCounts,
    /// The scene prepass, when a later pass reads it: surfaces and outline hulls.
    pub scene_prepass: PassCounts,
    /// The main pass: surfaces, outline hulls, eyes through hair, eye layers, fog cards, the sky and the
    /// effects (sprites and effect meshes) where no temporal AA follows, as on the phone tiers.
    pub main: PassCounts,
    /// Each shadow cascade drawn this frame, by its index.
    pub cascades: [PassCounts; MAX_CASCADES],
    /// The character shadow maps, all of the atlas's tiles.
    pub character_maps: PassCounts,
    /// Each inset drawn this frame, its character prepass and main pass together, by its index.
    pub insets: [PassCounts; MAX_INSETS],
    /// Temporal AA's passes and the effects drawn after its resolve (sprites and effect meshes): those
    /// draw after depth of field's passes where the frame has focus (M5 L8), and still count here.
    pub temporal: PassCounts,
    /// Post's passes: depth of field's three where the frame has focus (M5 L8), the effects' bends' offsets
    /// where the frame has a bend on a tier with them (M5 L6: a call of one instance a bend, its shape's
    /// triangles), the bloom chain, the fused composite, the colour-vision view's pass, and insets' resolves with
    /// any soft backdrop's pass before them.
    pub post: PassCounts,
    /// The phone tiers' upscale and sharpen after post's fused pass (M5 L14, `post`'s `upscale` module): two
    /// fullscreen triangles in a frame below render scale 1 on a tier that upscales along edges, none otherwise.
    pub upscale: PassCounts,
    /// The on-screen interface.
    pub ui: PassCounts,
    /// The debug views' replays and passes, and the debug lines.
    pub debug: PassCounts,
    /// The spot lights' shadows (M5 L16): every tile of the spot layer drawn this frame, the tiles'
    /// clears among its calls where the pass loads the layer.
    pub spots: PassCounts,
    /// The triangle that unpacks the characters' depth and IDs from the scene prepass's character
    /// section (M6 F4): one fullscreen triangle on a frame that draws the characters there, none on
    /// one that draws the two passes, so the character prepass's own counts are the same either way.
    pub character_unpack: PassCounts,
    /// The characters mirrored in water (M6 W11, the `planar_reflection` module): their surfaces, outline hulls and
    /// eyes on a frame that mirrors them, on Mobile-High; the clear of a frame after one that did, none.
    pub planar_reflection: PassCounts,
}

impl FrameCounts {
    /// Every pass, with the name a bench's row gives it.
    pub fn passes(&self) -> [(&'static str, &PassCounts); 12 + MAX_CASCADES + MAX_INSETS] {
        let [c0, c1, c2, c3] = &self.cascades;
        let [i0, i1] = &self.insets;
        [
            ("character prepass", &self.character_prepass),
            ("scene prepass", &self.scene_prepass),
            ("main", &self.main),
            ("cascade 0", c0),
            ("cascade 1", c1),
            ("cascade 2", c2),
            ("cascade 3", c3),
            ("character maps", &self.character_maps),
            ("inset 0", i0),
            ("inset 1", i1),
            ("temporal", &self.temporal),
            ("post", &self.post),
            ("upscale", &self.upscale),
            ("ui", &self.ui),
            ("debug", &self.debug),
            ("spot shadows", &self.spots),
            ("character unpack", &self.character_unpack),
            ("planar reflection", &self.planar_reflection),
        ]
    }

    /// The whole frame: every pass's counts summed.
    pub fn total(&self) -> PassCounts {
        self.passes().iter().fold(PassCounts::default(), |total, (_, pass)| total.plus(pass))
    }

    /// The shadow passes': every cascade's, the character maps' and the spot tiles'.
    pub fn shadows(&self) -> PassCounts {
        self.cascades.iter().fold(self.character_maps.plus(&self.spots), |total, pass| total.plus(pass))
    }
}

/// A pass [`PassCounters`] keeps counts for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Counted {
    CharacterPrepass,
    ScenePrepass,
    Main,
    /// A shadow cascade, below [`MAX_CASCADES`].
    Cascade(usize),
    CharacterMaps,
    /// An inset, below [`MAX_INSETS`].
    Inset(usize),
    Temporal,
    Post,
    Upscale,
    Ui,
    Debug,
    /// The spot shadows' pass (M5 L16).
    Spots,
    /// The character section's unpacking triangle (M6 F4).
    CharacterUnpack,
    /// The characters mirrored in water (M6 W11).
    Mirror,
}

impl Counted {
    const SLOTS: usize = 12 + MAX_CASCADES + MAX_INSETS;

    fn slot(self) -> usize {
        match self {
            Self::CharacterPrepass => 0,
            Self::ScenePrepass => 1,
            Self::Main => 2,
            Self::Cascade(index) => 3 + index.min(MAX_CASCADES - 1),
            Self::CharacterMaps => 3 + MAX_CASCADES,
            Self::Inset(index) => 4 + MAX_CASCADES + index.min(MAX_INSETS - 1),
            Self::Temporal => 4 + MAX_CASCADES + MAX_INSETS,
            Self::Post => 5 + MAX_CASCADES + MAX_INSETS,
            Self::Upscale => 6 + MAX_CASCADES + MAX_INSETS,
            Self::Ui => 7 + MAX_CASCADES + MAX_INSETS,
            Self::Debug => 8 + MAX_CASCADES + MAX_INSETS,
            Self::Spots => 9 + MAX_CASCADES + MAX_INSETS,
            Self::CharacterUnpack => 10 + MAX_CASCADES + MAX_INSETS,
            Self::Mirror => 11 + MAX_CASCADES + MAX_INSETS,
        }
    }
}

/// What a frame's mesh passes changed between draws (M5 D1): the state the draw list's order decides.
/// Every pass that draws meshes counts, the debug views' replays too; the sky, effects, post and the
/// interface don't.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StateChanges {
    /// Pipelines set for mesh draws.
    pub pipelines: u32,
    /// Material groups (group 3) bound.
    pub materials: u32,
    /// Vertex buffers bound for meshes' streams (positions, shading, surface, foliage and previous
    /// positions), excluding the draw records in slot 0.
    pub vertex_buffers: u32,
}

/// The frame's [`StateChanges`], which every mesh pass adds to: relaxed atomics, as [`Counter`]'s.
#[derive(Debug, Default)]
pub(crate) struct ChangeCounter {
    pipelines: AtomicU32,
    materials: AtomicU32,
    vertex_buffers: AtomicU32,
}

impl ChangeCounter {
    /// Adds `changes`, a group of draws' or a pass's.
    pub(crate) fn add(&self, changes: &StateChanges) {
        for (counter, value) in [
            (&self.pipelines, changes.pipelines),
            (&self.materials, changes.materials),
            (&self.vertex_buffers, changes.vertex_buffers),
        ] {
            if value != 0 {
                counter.fetch_add(value, Ordering::Relaxed);
            }
        }
    }

    fn read(&self) -> StateChanges {
        let read = |counter: &AtomicU32| counter.load(Ordering::Relaxed);
        StateChanges {
            pipelines: read(&self.pipelines),
            materials: read(&self.materials),
            vertex_buffers: read(&self.vertex_buffers),
        }
    }

    fn reset(&self) {
        for counter in [&self.pipelines, &self.materials, &self.vertex_buffers] {
            counter.store(0, Ordering::Relaxed);
        }
    }
}

/// The passes [`crate::Renderer::pipelines_by_pass`] counts the pipelines set in, in its order: each cascade's and each
/// inset's summed (M5 X4's diagnosis of a difference in `pipelines set` between two backends).
pub const PIPELINE_PASSES: [&str; 9] = [
    "character prepass",
    "scene prepass",
    "main",
    "cascades",
    "character maps",
    "insets",
    "spots",
    "debug",
    "planar reflection",
];

/// One pass's counters, which only its recording adds to.
#[derive(Debug, Default)]
pub(crate) struct Counter {
    /// Pipelines its mesh draws set: [`StateChanges::pipelines`], the pass's part.
    pipelines: AtomicU32,
    draws: AtomicU32,
    instances: AtomicU32,
    triangles: AtomicU64,
    character_triangles: AtomicU64,
    control_draws: AtomicU32,
    outline_draws: AtomicU32,
    considered: AtomicU32,
    culled_by_frustum: AtomicU32,
    culled_by_pass: AtomicU32,
    culled_by_cutoff: AtomicU32,
    culled_by_distance: AtomicU32,
    culled_by_size: AtomicU32,
    levels: [AtomicU32; MESH_LEVELS],
    far_draws: [AtomicU32; FAR_METERS.len()],
    far_triangles: [AtomicU64; FAR_METERS.len()],
    cell_draws: [AtomicU32; FAR_METERS.len()],
    cell_triangles: [AtomicU64; FAR_METERS.len()],
    split_render_passes: AtomicU32,
}

impl Counter {
    /// Adds `pipelines` set by the pass's mesh draws.
    pub(crate) fn add_pipelines(&self, pipelines: u32) {
        if pipelines != 0 {
            self.pipelines.fetch_add(pipelines, Ordering::Relaxed);
        }
    }

    /// Adds `counts`, what a group of the pass's calls submitted.
    pub(crate) fn add(&self, counts: &PassCounts) {
        let add = |counter: &AtomicU32, value: u32| {
            if value != 0 {
                counter.fetch_add(value, Ordering::Relaxed);
            }
        };
        add(&self.draws, counts.draws);
        add(&self.instances, counts.instances);
        if counts.triangles != 0 {
            self.triangles.fetch_add(counts.triangles, Ordering::Relaxed);
        }
        if counts.character_triangles != 0 {
            self.character_triangles.fetch_add(counts.character_triangles, Ordering::Relaxed);
        }
        add(&self.control_draws, counts.control_draws);
        add(&self.outline_draws, counts.outline_draws);
        add(&self.split_render_passes, counts.split_render_passes);
        add(&self.considered, counts.considered);
        add(&self.culled_by_frustum, counts.culled_by_frustum);
        add(&self.culled_by_pass, counts.culled_by_pass);
        add(&self.culled_by_cutoff, counts.culled_by_cutoff);
        add(&self.culled_by_distance, counts.culled_by_distance);
        add(&self.culled_by_size, counts.culled_by_size);
        for (counter, &value) in self.levels.iter().zip(&counts.levels) {
            add(counter, value);
        }
        let add_wide = |counter: &AtomicU64, value: u64| {
            if value != 0 {
                counter.fetch_add(value, Ordering::Relaxed);
            }
        };
        for (counter, &value) in self.far_draws.iter().zip(&counts.far_draws) {
            add(counter, value);
        }
        for (counter, &value) in self.far_triangles.iter().zip(&counts.far_triangles) {
            add_wide(counter, value);
        }
        for (counter, &value) in self.cell_draws.iter().zip(&counts.cell_draws) {
            add(counter, value);
        }
        for (counter, &value) in self.cell_triangles.iter().zip(&counts.cell_triangles) {
            add_wide(counter, value);
        }
    }

    fn read(&self) -> PassCounts {
        let read = |counter: &AtomicU32| counter.load(Ordering::Relaxed);
        PassCounts {
            draws: read(&self.draws),
            instances: read(&self.instances),
            triangles: self.triangles.load(Ordering::Relaxed),
            character_triangles: self.character_triangles.load(Ordering::Relaxed),
            control_draws: read(&self.control_draws),
            outline_draws: read(&self.outline_draws),
            considered: read(&self.considered),
            culled_by_frustum: read(&self.culled_by_frustum),
            culled_by_pass: read(&self.culled_by_pass),
            culled_by_cutoff: read(&self.culled_by_cutoff),
            culled_by_distance: read(&self.culled_by_distance),
            culled_by_size: read(&self.culled_by_size),
            levels: self.levels.each_ref().map(read),
            far_draws: self.far_draws.each_ref().map(read),
            far_triangles: self.far_triangles.each_ref().map(|counter| counter.load(Ordering::Relaxed)),
            cell_draws: self.cell_draws.each_ref().map(read),
            cell_triangles: self.cell_triangles.each_ref().map(|counter| counter.load(Ordering::Relaxed)),
            split_render_passes: read(&self.split_render_passes),
        }
    }

    fn reset(&self) {
        let zero = |counter: &AtomicU32| counter.store(0, Ordering::Relaxed);
        for counter in [
            &self.pipelines,
            &self.draws,
            &self.instances,
            &self.control_draws,
            &self.outline_draws,
            &self.considered,
            &self.culled_by_frustum,
            &self.culled_by_pass,
            &self.culled_by_cutoff,
            &self.culled_by_distance,
            &self.culled_by_size,
            &self.split_render_passes,
        ] {
            zero(counter);
        }
        self.triangles.store(0, Ordering::Relaxed);
        self.character_triangles.store(0, Ordering::Relaxed);
        self.levels.iter().for_each(zero);
        self.far_draws.iter().for_each(zero);
        self.cell_draws.iter().for_each(zero);
        for counter in self.far_triangles.iter().chain(&self.cell_triangles) {
            counter.store(0, Ordering::Relaxed);
        }
    }
}

/// Every counted pass's counters: the renderer's, zeroed at each record.
#[derive(Debug, Default)]
pub(crate) struct PassCounters {
    slots: [Counter; Counted::SLOTS],
    changes: ChangeCounter,
}

impl PassCounters {
    pub(crate) fn get(&self, pass: Counted) -> &Counter {
        &self.slots[pass.slot()]
    }

    /// The frame's state changes, which every mesh pass adds to.
    pub(crate) fn changes(&self) -> &ChangeCounter {
        &self.changes
    }

    /// What the mesh passes have changed since the last [`Self::reset`].
    pub(crate) fn read_changes(&self) -> StateChanges {
        self.changes.read()
    }

    /// The pipelines each of [`PIPELINE_PASSES`] set since the last [`Self::reset`]: they sum to
    /// [`Self::read_changes`]'s.
    pub(crate) fn pipelines_by_pass(&self) -> [u32; PIPELINE_PASSES.len()] {
        let read = |pass| self.get(pass).pipelines.load(Ordering::Relaxed);
        [
            read(Counted::CharacterPrepass),
            read(Counted::ScenePrepass),
            read(Counted::Main),
            (0..MAX_CASCADES).map(|index| read(Counted::Cascade(index))).sum(),
            read(Counted::CharacterMaps),
            (0..MAX_INSETS).map(|index| read(Counted::Inset(index))).sum(),
            read(Counted::Spots),
            read(Counted::Debug),
            read(Counted::Mirror),
        ]
    }

    /// Zeroes every pass's counts, for a frame about to record.
    pub(crate) fn reset(&self) {
        self.slots.iter().for_each(Counter::reset);
        self.changes.reset();
    }

    /// What every pass has added since the last [`Self::reset`].
    pub(crate) fn read(&self) -> FrameCounts {
        let read = |pass| self.get(pass).read();
        FrameCounts {
            character_prepass: read(Counted::CharacterPrepass),
            scene_prepass: read(Counted::ScenePrepass),
            main: read(Counted::Main),
            cascades: std::array::from_fn(|index| read(Counted::Cascade(index))),
            character_maps: read(Counted::CharacterMaps),
            insets: std::array::from_fn(|index| read(Counted::Inset(index))),
            temporal: read(Counted::Temporal),
            post: read(Counted::Post),
            upscale: read(Counted::Upscale),
            ui: read(Counted::Ui),
            debug: read(Counted::Debug),
            spots: read(Counted::Spots),
            character_unpack: read(Counted::CharacterUnpack),
            planar_reflection: read(Counted::Mirror),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every pass has a slot of its own, and every slot is a pass's.
    #[test]
    fn every_pass_counts_apart() {
        let counters = PassCounters::default();
        let passes = [
            Counted::CharacterPrepass,
            Counted::ScenePrepass,
            Counted::Main,
            Counted::Cascade(0),
            Counted::Cascade(1),
            Counted::Cascade(2),
            Counted::Cascade(3),
            Counted::CharacterMaps,
            Counted::Inset(0),
            Counted::Inset(1),
            Counted::Temporal,
            Counted::Post,
            Counted::Upscale,
            Counted::Ui,
            Counted::Debug,
            Counted::Spots,
            Counted::CharacterUnpack,
            Counted::Mirror,
        ];
        assert_eq!(passes.len(), Counted::SLOTS);
        for (index, pass) in passes.into_iter().enumerate() {
            counters.get(pass).add(&PassCounts::call(1, index as u64 + 1));
        }
        let read = counters.read();
        for (index, (name, pass)) in read.passes().into_iter().enumerate() {
            assert_eq!(pass.triangles, index as u64 + 1, "{name}");
            assert_eq!(pass.draws, 1, "{name}");
        }
        assert_eq!(read.total().draws, Counted::SLOTS as u32);
        counters.reset();
        assert_eq!(counters.read(), FrameCounts::default());
    }

    /// A mesh call counts its instances' triangles, their level (a level past the buckets in the last)
    /// and whether it's a hull; the levels sum to the mesh instances, which a run (M5 D2) makes more
    /// than the calls.
    #[test]
    fn mesh_calls_count_by_level() {
        let mut counts = PassCounts::default();
        counts.mesh_call(1, 36, 0, false);
        counts.mesh_call(1, 36, 0, true);
        counts.mesh_call(1, 12, 2, false);
        counts.mesh_call(1, 3, 9, false);
        assert_eq!((counts.draws, counts.instances, counts.triangles, counts.outline_draws), (4, 4, 29, 1));
        assert_eq!(counts.levels, [2, 0, 1, 1]);
        assert_eq!(counts.mesh_instances(), counts.draws);
        let sky = PassCounts::fullscreen();
        let both = counts.plus(&sky);
        assert_eq!((both.draws, both.triangles, both.mesh_instances()), (5, 30, 4));
        assert_eq!(PassCounts::call(5, 2).triangles, 10);
        // A run of three: one call.
        counts.mesh_call(3, 12, 0, false);
        assert_eq!((counts.draws, counts.instances, counts.triangles), (5, 7, 41));
        assert_eq!((counts.levels, counts.mesh_instances()), ([5, 0, 1, 1], 7));
    }

    /// The far split (M6 J7) counts a draw past every distance its band is beyond, so past 32 m holds past
    /// 64 m, which holds past 128 m; a band past the last counts in all three; it sums through a pass's
    /// counter and a frame's total, and starts over at zero.
    #[test]
    fn far_draws_count_past_each_distance_their_band_is_beyond() {
        let mut counts = PassCounts::default();
        // Bands 0 to 4 of a list's draws, triangles 1, 10, 100, 1,000 and 10,000, their cells' a band nearer
        // (M6 J7b; the first is no cell's).
        for (band, triangles) in [(0, 1), (1, 10), (2, 100), (3, 1_000), (9, 10_000)] {
            counts.mesh_call(1, triangles * 3, 0, false);
            counts.far(band, band.saturating_sub(1), triangles);
        }
        assert_eq!(counts.far_draws, [4, 3, 2]);
        assert_eq!(counts.far_triangles, [11_110, 11_100, 11_000]);
        assert_eq!(counts.cell_draws, [3, 2, 1]);
        assert_eq!(counts.cell_triangles, [11_100, 11_000, 10_000]);
        assert!(counts.far_draws.iter().all(|&far| far <= counts.mesh_instances()));
        let counters = PassCounters::default();
        counters.get(Counted::Main).add(&counts);
        counters.get(Counted::Cascade(2)).add(&counts);
        let frame = counters.read();
        assert_eq!(frame.main.far_draws, [4, 3, 2]);
        assert_eq!(frame.total().far_draws, [8, 6, 4]);
        assert_eq!(frame.shadows().far_triangles, [11_110, 11_100, 11_000]);
        assert_eq!(frame.total().cell_draws, [6, 4, 2]);
        counters.reset();
        assert_eq!(counters.read(), FrameCounts::default());
    }

    /// Counting a frame allocates nothing: adding a pass's counts, reading them and starting over.
    #[test]
    fn counting_allocates_nothing() {
        let counters = PassCounters::default();
        let mut counts = PassCounts::default();
        let ((), allocated) = sapphire_core::alloc::count_in_scope(|| {
            counts.mesh_call(1, 36, 0, true);
            counts.control_draws += 1;
            counters.get(Counted::Main).add(&counts);
            counters.get(Counted::Cascade(1)).add(&PassCounts::fullscreen());
            counters.changes().add(&StateChanges { pipelines: 1, materials: 2, vertex_buffers: 3 });
            assert_eq!(counters.read().total().draws, 2);
            assert_eq!(counters.read().main.control_draws, 1);
            assert_eq!(counters.read_changes().vertex_buffers, 3);
            counters.reset();
            assert_eq!(counters.read_changes(), StateChanges::default());
        });
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(allocated.allocations, 0, "{allocated:?}");
        }
    }
}
