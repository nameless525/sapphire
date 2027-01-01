//! Sapphire's renderer (spec §5.12). Anime characters in a stylized world, built on the
//! long-term structure: M0's scene passes, M1's frame graph, HDR post-processing and local lights.
//!
//! # Owns
//!
//! - The extract boundary's data (§4.6): the plain-data [`FramePacket`] and the
//!   [`FramePacketRing`] it is reused from. The renderer never sees gameplay or world types
//!   (rule R4): time of day (`sapphire_world::tod`, M1 W1) reaches it only as the packet's
//!   resolved scene constants (key light, sky gradient and layers, the sun, moon and celestial
//!   sphere, ambient, shadow tint, day/night factor, post with its compositing layers, and fog),
//!   and the character light rig (`sapphire_world::light_rig`, M1 C2) only as each character's
//!   resolved [`CharacterLighting`].
//! - Turning packets into pixels.
//! - The persistent GPU scene: a mesh pool (shared vertex-stream and index buffers), the
//!   material buffers, and instance and draw-record buffers kept across frames and updated from
//!   each packet's instance deltas. Only changed instances are uploaded, and the draw list is
//!   rebuilt only when the drawn set changes.
//! - Materials on the GPU (`materials`, M1 A3): cooked
//!   [`Material`](sapphire_assets::material::Material)s of every family in stable slots of their
//!   family's parameter buffer, each block copied as cooked, and their textures in group 3 (see
//!   "Material buffers" below). [`Renderer::update_material`] rewrites one slot: the path for
//!   hot reload and live link. The anime character family drives the anime character shader
//!   (`shaders/anime_character.wgsl`) and its outlines, the environment family the environment
//!   shader (`shaders/environment.wgsl`, M1 W4), and the foliage family the foliage shader
//!   (`shaders/foliage.wgsl`, M1 W6); all sample their textures through their cooked swizzles.
//! - Decoding cooked meshes on the GPU: the vertex shaders read the quantized streams of
//!   `sapphire_assets::mesh` as uploaded, byte for byte (see "Vertex streams" below).
//! - The scene pipelines: the anime character uber-shader and its inverted-hull outline, in
//!   one pipeline per static permutation (see "The anime character shader" below), and the
//!   environment uber-shader, per coverage (see "The environment shader" below), the foliage
//!   shader, per coverage ([`foliage`]), and the fog card shader. A mesh's submeshes may draw with
//!   any of the four families, and draws group by pipeline (see "Material families on meshes"
//!   below).
//! - Fog ([`fog`], M1 W3): the packet's distance and height [`Fog`], applied by one shared
//!   function at the final color of every world pass (the environment, anime characters and
//!   their outlines, fog cards) and of the sky, and fog cards: translucent sheets of the fog
//!   card family on meshes, lit by the fog, faded near the lens and (on the desktop tiers) where
//!   they meet geometry, drawn last and back to front.
//! - Foliage ([`foliage`], M1 W6): trees, bushes and grass of the foliage family, lit by the
//!   environment's light model on the volume normals the cooker transferred onto their cards,
//!   with canopy occlusion, a color gradient and light through thin leaves; swayed in the vertex
//!   stage by the packet's [`WindField`] in three levels (trunk, branch, leaf), alike in every pass
//!   that draws them, with the wind in their velocity; cut out by an alpha test in the main pass,
//!   the scene prepass and the shadow casters, or by alpha-to-coverage under MSAA where the tier
//!   asks ([`FoliageSettings`]).
//! - The sky (`sky`, M1 W2): the gradient, stars, the Milky Way and a nebula (M1 X1 part 2e), the
//!   sun's and moon's discs and glows, cirrus and the card clouds' band, painted or shaded by the
//!   key light (X1 part 2e), drawn at the far plane in the main pass from the
//!   packet's [`SkyLayers`] and its sky material, and a sky-only cubemap updated a face a frame
//!   for the probes and reflections that will read it (see "The sky" below).
//! - Local lights (`lights`, M1 R5): the packet's plain-data [`LocalLight`]s, culled to the
//!   view and capped, then listed for the mesh shaders by clustered forward+ (a 16 × 9 × 24 grid
//!   binned by a compute pass, desktop) or per-object lists (at most 4 per instance, chosen on
//!   the CPU, mobile), as [`RenderSettings::light_path`] says. Both paths run on every backend.
//!   The anime character shader lights by each local light in the key light's two-tone model,
//!   the environment shader through its terminator and wrapped falloff.
//! - Characters' light rigs and faces on the GPU (`characters`, M1 C2 and C3): each frame's
//!   [`CharacterInstance`]s, one entry per character in a per-frame buffer that the anime
//!   character shader finds through the instance (see "The anime character shader" and "Faces"
//!   below).
//! - Shadows ([`shadows`], M1 R4): the world key light's cascaded shadow maps, stable and partly
//!   cached, each character's own shadow (a map on desktop, its body's capsule on phones), the
//!   receivers every surface shader calls, and the pass that brings the environment's shadow to
//!   faces whole (see "Shadows" below).
//! - Post-processing ([`post`], M1 R3): HDR scene color, bloom, the tone curve and grade baked
//!   into blended 32³ LUTs, and the fused composite into the target, driven by plain-data
//!   [`PostParams`]; and in the same fused pass (M1 P2) anime compositing's layers: the
//!   diffusion glow, characters' own bloom (a mask in scene color's alpha), gradient ("para")
//!   layers, lens flares from the sun, a tinted vignette and the player's sharpening; then
//!   combat's screen effects (M1 P3). Post builds the pipeline variants its frames can draw: those
//!   of [`RenderSettings::post_variants`] with the renderer, the screen effects' when the app
//!   prewarms them ([`Renderer::prewarm_post`], [`PostVariants`]).
//! - Compute skinning and morph targets (`skinning`, M1 R2): every instance of a skinned or
//!   morphed mesh draws from output streams of its own, which one dispatch a frame writes from
//!   the packet's poses ([`SkinnedInstance`]); see "Skinned and morphed meshes" below.
//! - The prepasses (M1 R2, C5): a character prepass of the listed characters' depth and IDs on
//!   every tier, into persistent targets the main pass reads, and a scene prepass of depth,
//!   world normals and velocity as frame-graph transients, which the graph culls while nothing
//!   reads them ([`PrepassTargets`]).
//! - View culling (`view_cull`, review RA-O01, M5 D3): every view leaves out the instances wholly
//!   outside its frustum, by their posed bounds and their hulls' reach, and the tier's distance and
//!   size culling leaves out the far and the small ([`RenderSettings::view_culling`],
//!   [`RenderSettings::culling`], [`ViewCullingStats`]); skinning poses only what some view draws
//!   ([`Renderer::drawn_by`]).
//! - Temporal AA and upsampling ([`temporal`], M1 R7): the projection's sub-pixel jitter, and a
//!   resolve that works out the responsive mask as it reads the scene (M6 F6) and accumulates
//!   frames in a history at the target's size, upsampling a smaller scene, before bloom and
//!   grading. The desktop tiers resolve with it; phones keep 4× MSAA in tile memory
//!   ([`RenderSettings::temporal`]).
//! - Shader sources (`shaders`, M1 A8): the WGSL files compiled in ([`ShaderFile`]), the
//!   programs built from them, and rebuilding pipelines from edited text, checked with naga first
//!   so an error names its file and line, and kept out if anything fails. The renderer never reads
//!   a file (rule R5). Hot reload and live link build edits off the frame thread
//!   ([`Renderer::request_shader_sources`], the `shader_builds` module, M1 A8 follow-up 2): frames
//!   draw with the pipelines in use until the whole new set swaps in at a frame boundary;
//!   [`Renderer::set_shader_sources`] builds them on the calling thread.
//! - Replacing uploaded objects in place, under the same handles (M1 A8): materials
//!   ([`Renderer::update_material`], which also rebinds replaced textures) and meshes
//!   ([`Renderer::update_mesh`], whose old room in the mesh pool is given back).
//! - The frame graph ([`graph`]): pass culling and ordering, pooled transient textures,
//!   parallel recording and the frame's one submit.
//! - Texture uploads ([`texture`], M1 A2): cooked KTX2 textures to sampled GPU textures with
//!   every mip level, after checking that the device supports their format.
//! - Quality tiers ([`quality`], M1 R6): the tier table (`tiers.ron`, a versioned RON document
//!   compiled in), selecting a tier from the device class, [`GpuCaps`](sapphire_rhi::GpuCaps)
//!   and RAM, the `r.*` overrides, and each frame's render scale with dynamic resolution. The
//!   scene renders at the render scale ([`Renderer::set_render_scale`]) and post's final pass
//!   upsamples it to the target (see "Render scale" below).
//! - Debug views ([`debug_view`], M1 F5): the frame drawn as a wireframe, as overdraw, as the
//!   local lights each pixel walks, or as the anime characters' material IDs, ramp rows or
//!   outline widths, or each instance by its level, its textures' streaming, its culling or its
//!   instanced run (M5 X1's scale views), picked per frame ([`Renderer::set_debug_view`], the `r.debug_view` cvar).
//!   Each replays the main pass through copies of its own pipelines into a depth and stencil (or
//!   the characters' values) it reads, and draws over the frame after post. Off, the default,
//!   builds and draws nothing.
//! - The colour-vision view ([`color_vision`], M4 A5): the finished frame, the interface included, as
//!   a protanope, deuteranope or tritanope sees it by Machado et al.'s matrices, through one post
//!   pipeline drawn last (`r.color_vision`, [`Renderer::set_color_vision`]). Off builds and draws nothing.
//! - Debug draw ([`debug_draw`], M2 T1): the packet's lines as thick screen-space lines over the
//!   frame, depth-tested in the shader against the scene prepass's depth or on top. A frame with
//!   none builds and draws nothing.
//! - The frame's effects ([`vfx`], M2 E2): `FramePacket::vfx`'s quads and ribbons, simulated by
//!   `sapphire_vfx`, which this crate doesn't depend on, drawn instanced with their own fog, after
//!   every transparent surface: over temporal AA's resolved frame, which its history never sees, or
//!   at the end of the main pass without it. A frame with none builds and draws nothing, and a
//!   game prewarms their pipelines at load ([`Renderer::prewarm_vfx`]).
//! - The on-screen interface's draw (`ui`, M2 I2): the packet's [`UiDrawList`], quads over a
//!   distance field atlas, instanced in one pass after post and any debug view, under debug draw. A
//!   frame with no quads builds and draws nothing, so existing frames are unchanged.
//!
//! # Does not own
//!
//! - The look's plain types: the scene constants time of day resolves ([`SkyGradient`],
//!   [`Fog`], [`CharacterLighting`] and the rest) and post's input ([`PostParams`]) are
//!   `sapphire_look`'s, with the CPU models tools share (the sky's light as the probe grid takes
//!   it, [`Fog::ray`]). The packet carries them, and this crate re-exports them all, but they
//!   sit beneath it so the pipeline's probe bake and time of day's model use them without linking
//!   the renderer, and a shader edit rebuilds neither (M1 A8's follow-up).
//! - Extraction: the app's systems in the ECS `Extract` schedule fill the packet, using
//!   change detection so that only changed instances and poses reach it. Lights are sent whole
//!   every frame.
//! - Animation: poses arrive as finished skinning palettes (`model_from_joint ×
//!   inverse_bind_matrix` per palette entry) and morph weights; sampling, blending and IK are
//!   `sapphire_anim`'s (spec §5.13).
//! - Knowing the device: the app gives [`quality`] a device profile (its class and RAM from the
//!   platform, its GPU from `GpuCaps`) and creates the renderer with the chosen tier's
//!   [`RenderSettings`]. The renderer never reads the platform (rule R7).
//! - Measuring frames: the app passes the frame graph's GPU timings and its own frame time to
//!   dynamic resolution ([`quality::FrameTiming`]), and turns GPU timing on while it runs.
//! - Devices, surfaces and presentation: `sapphire_rhi` and the app. Each frame the app builds
//!   a [`graph::FrameGraph`], the renderer adds its passes ([`Renderer::prepare`],
//!   [`Renderer::record`]), and the app runs it on the [`graph::GraphExecutor`] it keeps.
//! - Mesh, texture and material cooking: meshes arrive as cooked
//!   [`sapphire_assets::mesh::ArchivedMesh`]es, read in place, with outline normals, vertex
//!   order and LODs done by the pipeline; textures as [`sapphire_assets::texture::Texture`] with
//!   their mip chains, compressed for the device's cook; materials as packed GPU blocks with
//!   their texture references checked against the textures' classes.
//! - Loading and resolving assets: the asset server (`sapphire_assets`, M1 A4) loads a mesh's
//!   materials and their textures before the mesh and hands the app each as cooked data, within
//!   a per-frame upload budget. The app hands [`Renderer::upload_material`] the textures a
//!   material names and [`Renderer::upload_slot_materials`] the materials a mesh's slots name,
//!   so the renderer sees cooked data and its own handles, never asset handles (rule R4).
//!
//! # Conventions
//!
//! - Right-handed world, Y up. Reverse-Z depth with an infinite far plane: depth 1 at the near
//!   plane, 0 at infinity, cleared to 0 and tested with `Greater` (better float precision).
//! - Shading is linear HDR light, unclamped, into `Rgba16Float` scene color. Post tone maps
//!   and grades it into the target, whose sRGB format encodes on write.
//! - Outline widths (`AnimeCharacterParams::edges.z`) are pixels at a 1080-pixel-high target,
//!   at the width curve's mid distance through a 45° lens (see "Outlines").
//!
//! # Submission paths
//!
//! Mesh indices are mesh-relative, and every draw reads its draw record (instance and
//! material) as an instance-step vertex attribute, never through `instance_index`. The same
//! shaders therefore serve two submission strategies:
//!
//! - **CPU-driven (portable everywhere):** one `draw_indexed` per draw or instanced run.
//!   With `GpuCaps::base_vertex_first_instance`, `first_instance` selects the first draw record
//!   in slot 0 and `base_vertex` selects a static mesh if its streams share one slab's numbering.
//!   Buffer offsets select streams numbered apart and, without that capability (the iOS Simulator,
//!   a macOS virtual machine), every stream and record.
//! - **GPU-driven (later, desktop first):** GPU culling writes multi-draw-indirect records
//!   whose `base_vertex` is the mesh's first vertex in its slab and whose `first_instance` is
//!   the draw record. One indirect batch per position format, since each format has its own
//!   slab and pipelines. Gated on `GpuCaps::multi_draw_indirect`.
//!
//! # Vertex streams
//!
//! A cooked mesh has three vertex streams decoded by `decode_vertex` in `shaders/frame.wgsl`
//! and an optional fourth stream read by the foliage shaders.
//!
//! | Slot | Stream | Bytes | Read by |
//! |---|---|---|---|
//! | 0 | draw record with instance, material and dequantization | 48, per instance | every mesh pass except field plants |
//! | 1 | positions as unorm16 across the bounds, or f32 | 8 or 12 | every mesh pass |
//! | 2 | shading: octahedral normal, and the outline normal in the normal's tangent frame (M1 C4) | 8 | surface shading, outline, scene prepass |
//! | 3 | surface with unorm16 UV, vertex color (AO, outline width, outline Z offset) and flags as unorm8 × 4 | 8 | surface shading, outlines, masked passes and foliage |
//! | 4 | previous positions in slot 1's format | 8 or 12 | scene prepass for non-foliage surfaces and hulls |
//! | 5 | wind weights, phase, gradient and hang depth | 8 | foliage passes |
//!
//! The dequantization travels in the draw record rather than a mesh table, so decoding costs
//! no binding (see the budget below). Both position formats share the shaders: f32 positions
//! use an identity transform, and only the pipelines' slot 1 attribute differs. f32-position
//! pipelines are built when the first such mesh, or skinned or morphed mesh, is uploaded.
//!
//! A skinned or morphed instance binds slots 1, 2 and 4 to its skinning outputs and slot 3 to
//! its mesh's surface stream. Static meshes bind the slab's positions again at slot 4 when
//! needed. Foliage uses slot 1 for both poses and applies each frame's wind and transform.
//! Every pass decodes positions through `object_position` (`frame.wgsl`) and marks its clip
//! position invariant, so the prepasses' depth is the main pass's, bit for bit.
//!
//! # Skinned and morphed meshes (M1 R2)
//!
//! A mesh with a skin or morph targets uploads its streams, influences and morph deltas to the
//! pool's deformable buffer rather than a slab (`mesh_pool`), and each of its instances gets
//! output streams of its own (`skinning`):
//!
//! - **Poses** come in the packet as [`SkinnedInstance`]s: a palette of
//!   `model_from_joint(bind.joint) × bind.inverse_bind_matrix` per
//!   [`SkinBind`](sapphire_assets::mesh::SkinBind), in the mesh's object space, and morph
//!   weights. Instances that hold still send none and keep their last pose; one never posed
//!   draws in its bind pose with every weight 0. A pose reaching past the mesh's cooked bounds
//!   carries its own (the `bounds` module), found from the palette and morph displacement, for the character's shadow
//!   map, its hulls' cutoff and its light list.
//! - **The skinning pass** runs once a frame, before everything that draws, as one dispatch
//!   over every instance posed since the last recorded frame: it decodes the bind pose to f32,
//!   adds the morph deltas (regrouped by vertex at upload, so a vertex walks only its own),
//!   blends four palette matrices per vertex, and writes f32 positions and
//!   [`VertexShading`](sapphire_assets::mesh::VertexShading) normals. Only the drawn LOD's
//!   prefix of the streams is skinned: LOD0, since skinned instances draw level 0 alone until
//!   m5-plan D5 (the `levels` module).
//! - **Draws** read those outputs through the f32 pipelines with an identity dequantization
//!   (slots 1 and 2), and the mesh's surface stream (slot 3).
//! - **Velocity:** each instance's positions are double-buffered, so the scene prepass reads
//!   this frame's and the last drawn frame's (slot 4); instance transforms and the view keep
//!   their last drawn matrices too.
//!
//! Static meshes are untouched: they cost nothing extra and their draws are as before.
//!
//! # The prepasses (M1 R2)
//!
//! [`Renderer::record`] adds two prepasses after skinning and before the main pass, and returns
//! their targets ([`PrepassTargets`]): all single-sampled, at the scene's size (see "Render
//! scale"), sampled and copyable. Velocity is in texture coordinates, so it holds at any render
//! scale, and when the scale changes between frames.
//!
//! - **Character prepass** ([`CHARACTER_PREPASS`], every tier, M1 C5; the `character_prepass`
//!   module): the depth (`Depth32Float`) and IDs (`Rg16Uint`: the character's entry and its
//!   part, body, face, hair or eye; R the nearest surface's, G the nearest but for hair, which
//!   hair draws last to leave alone, the **eye depth mask** of M1 C6) of the opaque and
//!   alpha-tested anime character surfaces of the instances the frame lists as characters
//!   ([`FramePacket::characters`]), static or deformed: opaque ones position-only, alpha-tested
//!   ones (and fading characters', M1 C7) through a masked pipeline that cuts them out as the
//!   main pass does (see "Material layers and the proximity fade"). Its targets are the
//!   renderer's own, persistent and imported into the graph, so it runs every frame with a view,
//!   and group 0 binds them (bindings 8–10) for the main pass: the rim, the bangs' shadow on
//!   faces, eyes through hair and the eyes' layers read it (see "Rim, hair and eyes through
//!   hair"), and temporal AA's responsive mask, which gives the characters it holds their
//!   reactivity (P1's 0.5; [`temporal`]).
//! - **Scene prepass** ([`SCENE_PREPASS`]): depth, world normals (octahedral, `Rg16Float`) and velocity
//!   (`Rg16Float`, texture coordinates) of every opaque instance, then of their outline hulls
//!   (M1 C4), which also write the outline mask (`R8Unorm`, 1 where a hull is nearest). The anime
//!   character family's alpha-tested surfaces and hulls are cut out of it as of the character
//!   prepass (M1 C7), foliage's cards by foliage's own pipelines (M1 W6). Its pipelines are built
//!   only where something reads it: temporal AA, GTAO, light shafts (M6 F3: Mobile-High's one reader,
//!   so its prepass runs on their frames alone), debug lines when they come, or a pass of an app's
//!   ([`Renderer::keep_scene_prepass`]).
//!   Characters move by their skinned positions, static meshes by their instance transform, and
//!   both by the camera's, never by temporal AA's jitter; a hull moves with its surface's
//!   vertices, so its depth is the main pass's hull's, and its velocity is its line's, the
//!   silhouette's motion (M1 P1). TAA (R7), GTAO, light shafts and screen-space edges read it.
//! - **One character geometry pass (M6 F4):** on a frame whose scene prepass runs for the renderer's
//!   own readers (temporal AA, GTAO or light shafts: the desktop tiers, and Mobile-High's shaft
//!   frames), the listed characters draw once, first in the scene prepass and in the character
//!   prepass's order, into its targets and one more, an `Rgba16Uint` colour holding the character
//!   prepass's IDs and the bits of the characters' depth (one target, since a pass binds four at
//!   the device floor): drawn before anything else, the depth they're tested against is theirs
//!   alone. The character prepass is then a triangle that
//!   unpacks that colour into its IDs and depth, so every reader finds the bytes the two passes wrote
//!   apart, but where a listed character's surface ties exactly in depth: there the character section's order
//!   decides the scene prepass's targets (against another instance the character, drawn first;
//!   among the listed characters' own surfaces, that section's order), where apart that pass's own
//!   order decided (a stated gate, spec §5.12). The rest of the scene prepass writes nothing to that colour and
//!   binds a group 0 of its own, the characters' without the targets the triangle writes. Mobile-Low,
//!   a frame whose scene prepass nothing of the renderer's reads, and the insets draw the two passes
//!   as before, and so does a dev measurement (`--character-prepass separate`,
//!   `RenderSettings::measure_separate_prepasses`).
//!
//! Temporal AA reads both (its depth, velocity and responsive mask). Without it the scene prepass
//! has no velocity target and its vertex stages leave the last frame's positions and wind alone
//! ([`RenderSettings::scene_velocity`] keeps them), and what GTAO reads costs 4.7 MB less at
//! Mobile-High's 1600 × 740. With nothing reading it, the frame graph culls it: a boxed closure a
//! frame and no GPU time.
//!
//! # A depth-equal main pass (M5 D10, M6 F5)
//!
//! Asked for, the main pass shades each pixel's visible surface alone: it loads the scene prepass's
//! depth, read-only, and its opaque and alpha-tested surfaces and their outline hulls test `Equal`
//! against it and write none ([`MainDepth::FromPrepass`], [`RenderSettings::main_depth`]). A stencil bit
//! beside that depth keeps exact ties for the first fragment drawn, as the pass's own depth did (below,
//! "Ties"); the Metal goldens it moves were re-taken by decision when the desktops took it (below, "What still
//! moves"). Every tier keeps its own depth ([`MainDepth::Own`]), and the desktops' `by_gpu` entry in `tiers.ron`
//! ([`quality::GpuChoice`], M6 F5b, landed by F5c) gives every integrated GPU on Metal the prepass's: Apple
//! silicon, an Intel Mac's integrated GPU (unmeasured) and CI's paravirtual Metal device, which wgpu reports as
//! integrated, so CI's Metal goldens draw as this Mac's do. The sandbox's `--main-depth own|prepass` chooses in
//! the entry's place (not in the game's flow, `--game`, which takes the tier's and its GPU's). The renderer's
//! "renderer created" line says which it took (`main_depth`).
//!
//! - **Where:** asked for, with temporal AA and one sample, so the prepass's depth is temporal AA's, at
//!   the scene's size and through the same jittered view as the main pass's
//!   ([`RenderSettings::main_depth_from_prepass`]: the desktop tiers' settings; a phone, MSAA, `--aa off`
//!   and the insets keep their own), on a device with 32-bit depth and a stencil (`Depth32FloatStencil8`:
//!   Metal and DX12 (WARP too) have it, Vulkan where the driver does; without it the renderer keeps its own depth and
//!   logs a warning once a process). A frame keeps its own depth too where the main pass has no `Equal` twin for
//!   a draw: an environment alpha-tested draw in the main view's list (`SurfaceVariant::ENVIRONMENT_ALPHA_TEST`,
//!   which the prepass cuts through a pipeline of its own since M6 Z3; no shipped content has one), or a foliage
//!   field draw whose twin isn't built yet, or an impostor tree where the prepass draws none (M6 W28a,
//!   `FieldSettings::impostor_prepass`, the sandbox's `--impostor-prepass off`).
//!   [`RenderStats::main_depth`] says which a frame took. The main view's runs ([`DrawRuns::EveryView`], [`DrawRuns::EveryViewOpaque`])
//!   compose with it: a run's instances draw in the order its draws would.
//! - **Who has a twin:** every depth-writing variant of the main pass draws in the prepass with the same
//!   clip position, `@invariant` in both and built by the same expression: the anime character surfaces
//!   (opaque, the masked alpha-tested ones and the two-sided ones), the environment's opaque ones, foliage
//!   (displaced by the same wind, cut out alike), the foliage field's plants and impostor trees (M6 W28a: the
//!   field's `Equal` twins of its surfaces and their weathered twins, and the impostor's, whose prepass piece cuts
//!   each card as the main pass does) and the hulls (plain and masked). An opaque environment surface that fades near
//!   the eye keeps its twin though the prepass cuts it (the `near` module): a pixel left out holds another surface's
//!   depth. Decals, eyes through
//!   hair, the sky, transparent surfaces, eye layers, fog cards and effects never wrote depth, so the pass
//!   writes none.
//! - **Ties:** under `Greater` the first fragment at a pixel's depth kept it; under `Equal` every tied
//!   fragment passes, so the twins also test the stencil's tie bit (`pipelines::TIE_BIT`, bit 0 alone;
//!   the others are free): each passes only where it is clear and sets it, and the main pass clears it.
//!   The first tied fragment keeps the pixel, in the pass's own order, between draws, between a hull and
//!   its surface and between triangles of one draw alike, which no order of draws could keep. A fragment
//!   that discards writes no bit, as it wrote no depth.
//! - **The depth's format:** where the renderer may take it, the scene's depth is `Depth32FloatStencil8`
//!   (`pipelines::scene_depth_format`): the scene prepass's (temporal AA's kept pair), the main pass's own
//!   on a frame that keeps it, the insets', and every pipeline that draws in them. The same 32-bit depth,
//!   so every reader reads the same values, through a view of its depth aspect
//!   ([`graph::FrameGraph::import_depth_stencil`]); the stencil stores as the depth does, so wgpu never
//!   zeroes an aspect in a pass of its own. Shadow maps and the character prepass keep `Depth32Float`. A
//!   renderer that can't take it builds every format as before.
//! - **Fog cards:** they fade against the depth the pass tests, which wgpu can't sample while a pass writes
//!   its stencil. On a frame that takes the prepass's depth and draws a card, the cards and the effects'
//!   mask draw in a second render pass, which loads the frame and holds the depth and stencil read-only,
//!   timed with the first as `main`: a load of the scene colour more on such frames.
//! - **Pipelines:** each surface variant that shares the prepass's depth, and each hull coverage, has an
//!   `Equal` twin beside its own, built only on a renderer that may load that depth, from the same modules
//!   and constants (on Metal the depth test isn't part of the compiled pipeline state, so a twin costs no
//!   compile): declared and prewarmed with what they twin, rebuilt with them on a shader edit, an ambient
//!   change and the weather's swap; a tier change in place builds them only where the new renderer may test
//!   `Equal` (M6 F5: elsewhere its depth has no stencil to hold them). A renderer that can't take it (the
//!   phones', and the desktops' off Metal's integrated GPUs) builds nothing new.
//! - **What still moves:** taken on every tier that can, the pass moves 211 of the 489 Metal golden
//!   captures, by 1 to 102 code values on at most 758 pixels each, none falling to black or losing over
//!   half its value (M6 F5's run; M5 D10's, before the bit, moved 175 of 437, `environment-day` by the
//!   same 25 pixels). It isn't ties: with the
//!   bit's test and write turned off, `environment-day` and `lookdev-move-dash` capture byte for byte what
//!   they do with it on. The pixels lie on silhouettes and scattered inside characters where their own
//!   surfaces overlap. Nor is it `Equal`, a fragment's depth, the stencil's format or the twins (M6 F5b):
//!   the twins testing `GreaterEqual` (read-only, as a pass can't write the depth it samples), or without
//!   the bit, draw the pass's bytes, and a renderer built for it that keeps its own depth draws the
//!   shipped bytes; a quad's killed lanes are whole on Metal (`render::killed_fragments`). At one frame
//!   the pixels move by a half-float step or two, which temporal AA carries: they move with which
//!   fragments the pass runs, by elimination (the pass's depth state is not separated from it), and no
//!   shader fix is known (unproven), so a GPU family that takes the pass re-baselines what it moves (spec
//!   §5.12's F5b note): the desktops' Metal captures it moves (295 of 740) were re-taken when they took
//!   it (M6 F5c). The `render::depth_equal` scenes read every byte alike.
//! - **What it can't count:** the fragments a tie turned away. wgpu's occlusion queries are boolean on
//!   Metal and no pipeline statistic counts stencil failures, so the stats say which depth a frame took,
//!   and the `render::depth_equal` GPU tests hold that the frame is the same.
//!
//! # Render scale
//!
//! Every pass before post's final one renders at the scene's size, [`scaled_size`] of the target
//! at the render scale: the main pass's attachments and the prepass targets, the views (whose
//! viewport sizes outline widths and light-cluster tiles) and the bloom chain. Post's fused pass
//! writes the target and upsamples bilinearly where the scene is smaller; at scale 1 it loads
//! texel for texel, so frames are exactly what they were without a render scale. Under temporal
//! AA the resolve writes the target's size instead, upsampling from jittered frames (TAAU), and
//! bloom and the fused pass follow it at that size. Passes added after the renderer's (the debug
//! overlay, UI) draw at the target's size. Each new size is one new set of transients in the
//! frame graph's pool, which is why dynamic resolution moves in steps.
//!
//! # Binding budget
//!
//! | Group | Binding | Stages | Contents | Written |
//! |---|---|---|---|---|
//! | 0 frame | 0: uniform | vertex, fragment | sun, sky, time, light counts, cluster depth slices, day/night, ambient, shadow tint, weather, the outline cutoffs' scale | `prepare` |
//! | 0 frame | 1: storage | fragment | local lights (`LocalLight`, 64 bytes each) | `prepare`, when they changed |
//! | 0 frame | 2: storage | fragment | light lists: one per cluster, or one per instance slot | the cluster pass, or `prepare` for changed instance lists |
//! | 0 frame | 3: storage | fragment | per-character data (`CharacterData`): the world's key light, then the frame's characters' light rigs, faces, shadows, ambient, fades (M1 C7), styles (M1 C8), material drives (M5 L11) with their expression binds (M6 A21) and weather (M6 W9), and reflection probes (M5 L3), 896 bytes each | the uploads pass, when they changed; the face pass writes each entry's shadow, and with a probe grid the ambient pass its ambient |
//! | 0 frame | 4: uniform | fragment | shadows (`ShadowUniforms`): light space, every cascade's and character map's area and depth transform, the capsules | the uploads pass, while shadows are on |
//! | 0 frame | 5, 6: depth textures | fragment | the shadow cascades (one array) and the character atlas | the shadow passes |
//! | 0 frame | 7: comparison sampler | fragment | shadow lookups, and the rim's depth step | — |
//! | 0 frame | 8, 9: textures | fragment | the character prepass's depth and IDs (`texture_depth_2d`, `texture_2d<u32>`; M1 C5) | the character prepass |
//! | 0 frame | 10: sampler | fragment | nearest, clamped: the character prepass's gathers (non-filtering) | — |
//! | 0 frame | 11: uniform | vertex, fragment | ambient (`AmbientUniforms`): the probe grid's placement and atlas layout, GTAO's texture size, the capsules, the sky faces the projection reads | the uploads pass |
//! | 0 frame | 12: 3D texture | vertex, fragment | the probe grid's relit atlas (one black texel without a grid) | the ambient pass's relight |
//! | 0 frame | 13: 3D `u32` texture | vertex, fragment | the probe grid's brick table | grid upload |
//! | 0 frame | 14: cube texture | fragment | the reflection cube's roughness mips (the sky cube without a grid) | the ambient pass's prefilter |
//! | 0 frame | 15: texture | fragment | GTAO's visibility and depth at half resolution (one open texel without GTAO) | the ambient pass's GTAO |
//! | 0 frame | 16: sampler | vertex, fragment | linear clamped: the atlas and the reflection cube | — |
//! | 0 frame | 23: `u32` texture | fragment | the shelter map (M6 W6), the roof heights about the camera the world's wet surfaces read (M6 W7); the world's frame group alone | when the camera's shelter moves |
//! | 0 frame | 25: texture | fragment | the traced reflections (M6 W10, `screen_reflections`), colour × confidence and confidence at half or a quarter of the scene's size, which the environment's wet surfaces, the water and the anime characters' reflection add read on a renderer that traces; the world's and the characters' frame groups (the sky's leaves it out); on Mobile-High, which traces nothing, the characters mirrored in water (M6 W11, `planar_reflection`) at half the scene's size, colour × coverage and coverage, which the water reads; a transparent 1 × 1 stand-in where neither is drawn, in every inset and in the mirror's own view | the screen reflections' pass, on a frame where something asks; the planar reflection's pass, on a frame that mirrors |
//! | 0 unpack | 24: `u32` texture | fragment | the scene prepass's `character values` (M6 F4), the only binding of the layout the character section's unpacking triangle binds (`Layouts::character_depth`); 24 is reserved for it, so group 0's own numbering never takes it | the scene prepass's character section |
//! | 0 frame | 26: storage | fragment | deep snow's press (M6 V8b, `trenches`): where its square lies, then its texels, which the weather's cover and the footprints' stamps read, then the cover patches' lattice window about the camera (M6 V5e, `cover_surfaces::lattice`) where the load may lay a cover; the world's frame group alone | the `grass trail` pass, after a refill of the press; the window's cells a step brings in, `prepare` |
//! | 1 view | uniform, dynamic offset | vertex, fragment, compute | matrices (this frame's and the last drawn one's view-projection), camera, viewport | `record` |
//! | 2 scene | 0: storage | vertex | instance transforms (current and last drawn) and character entries, by slot | `prepare`, changed instances only, and once more when they come to rest |
//! | 2 scene | 1: storage | vertex, fragment | the drawn family's material blocks, by slot: a scene group per family meshes draw with, each its own layout | the uploads pass, changed slots only |
//! | 3 material | 0–7: textures | fragment | one material's texture slots (the anime character family's eight, the environment's five), white 1×1 where unbound | material upload or update |
//! | 3 material | 8–10: samplers | fragment | trilinear repeating; linear clamped for ramps; nearest for material IDs | — |
//!
//! Group 0 has a layout per family (M5 L1, `pipelines::FrameGroup`), since wgpu counts a
//! pipeline layout's bindings by visibility, not by what its shaders read. The characters' (the
//! anime character family's surfaces, outlines and eyes through hair, and the scene and outline
//! prepasses) leaves out the probe atlas, the brick table, GTAO, the reflection probes' cells and
//! uniforms, the shelter map and the traced reflections (12, 13, 15, 18, 19, 23, 25) and deep
//! snow's press (26); the world's (the environment, foliage,
//! fog cards, terrain, the effects and the debug views' passes over the frame) leaves out the
//! characters' entries and the character prepass's depth and IDs (3, 8, 9). A renderer whose scene prepass draws the characters first (M6 F4) makes a third,
//! `FrameGroup::Prepass`, which that pass binds: the characters' without the character prepass's
//! depth and IDs (8, 9), which the triangle after it writes. The sky and its cube's faces bind a
//! fourth, `FrameGroup::Sky`: the world's without the shelter map and the traced reflections (23, 25) and deep snow's press (26), which no
//! sky reads, so the
//! sky's own group 2 keeps its storm noise (M6 Y4) within the fragment stage's 16 textures.
//! The frame makes a bind group of each, and the main pass binds a draw's family's as it binds
//! its scene group. At the device's floor of 16 sampled textures and 4 storage buffers a stage,
//! the anime character family's fragment stage has 1 texture free and no storage buffer, the
//! environment's none and none, fog cards' and foliage's 3 and none, since both groups bind the capsules
//! by cluster (22, M5 L18) and the world's the shelter map (23, M6 W7) and the traced reflections (25,
//! M6 W10) and, as a storage buffer, deep snow's press (26, M6 V8b); the sky's, with its group
//! 2, has no texture free and 2 storage buffers
//! (`pipelines::tests::each_family_counts_the_binding_slots_it_leaves_free`).
//!
//! Vertex buffers: slot 0 is the draw records, slots 1–4 a mesh's streams (above). The
//! prepasses bind groups 0–2 like the main pass, with the characters' frame group and the anime
//! character family's scene group for every family's draws but foliage's, and read no storage
//! buffer beyond that group's: the instances, and the anime character blocks for the outline
//! hulls' widths (M1 C4).
//!
//! The view group's buffer holds every view at a stride of the device's uniform offset
//! alignment: the main view (offset 0, written every frame), then the sky cube's six faces
//! (written once), then the shadows' views, every cascade and then every character map (written
//! in the frames that draw them). The sky's pipelines bind groups 0 and 1 as the scene's, their own group 2 (the
//! frame's `SkyUniforms`, one uniform at binding 2, past the scene group's bindings
//! `frame.wgsl` declares) and the sky family's group 3 (six texture slots, the nebula's the sixth
//! since M1 X1 part 2e, and the trilinear sampler), so the sky reads no storage buffer beyond
//! group 0's.
//!
//! A debug view ([`debug_view`], M1 F5) binds groups 0–3 as the main pass does in its replay,
//! with group 1 its own buffer holding the main view without TAA's jitter. Its pass over the
//! frame binds group 0, that view group, and a group 2 of its own: the replay's stencil
//! (`texture_2d<u32>`, binding 0) and depth (`texture_depth_2d`, binding 1), so it reads one
//! storage buffer, the light lists; the material views' group 2 holds the depth and the
//! characters' values (`texture_2d<f32>`, binding 2) in place of the stencil. Their replay's
//! copies of the anime character family's pipelines write those values through debug entry
//! points of the character and outline shaders, with the same bindings as the main pass. The wireframe's line indices pass (`cs_debug_lines`) binds a
//! group 0 of its own, all compute: the pool's indices copied (binding 20, read-only) and the
//! line indices (21, read-write), past the frame group's bindings that its file declares too.
//!
//! The skinning pass (`shaders/skinning.wgsl`) binds its own group 0, all compute:
//!
//! | Binding | Type | Contents | Written |
//! |---|---|---|---|
//! | 0 | storage | deformable meshes' streams, influences and regrouped morph deltas | mesh upload |
//! | 1 | storage | this frame's jobs, palettes (three rows each) and morph weights | `record`, through the staging belt |
//! | 2 | storage, read-write | every deformed instance's outputs: positions twice and normals | the skinning pass |
//!
//! The effects' pass (`shaders/vfx.wgsl`) binds the frame and view groups, then its own two, 2 for
//! the vertex stage's two storage buffers, its uniforms and sampler, and 3 for the shapes' map
//! and the scene's depth; its fragment stage binds no storage buffer of its own.
//!
//! Post passes bind their own two groups (`shaders/post.wgsl`): 0 holds the post constants
//! and a sampler, 1 the textures the pass reads (at most five: the fused pass's input, bloom,
//! the two LUTs and the diffusion glow's level; its input, the constants and the sampler are
//! visible to its vertex shader too, which measures the lens flare's visibility, M1 P2) and no
//! storage buffer. Temporal AA's two passes do the same
//! (`shaders/temporal.wgsl`, two samplers): the resolve, a compute pass, reads six textures,
//! writes the history as a storage texture and binds no storage buffer. The view
//! group's uniforms carry the jitter (appended in M1 R7: the unjittered `clip_from_world` and
//! the jitter itself). The light-cluster pass (`shaders/clusters.wgsl`)
//! binds its own group 0 (the frame constants, the lights read-only and the cluster lists
//! read-write: the same buffers; and at binding 3 its own buffer of the lights in view space,
//! which its first dispatch writes) and the view group as group 1. The ambient pass's dispatches
//! (`shaders/probes.wgsl`, `occlusion.wgsl`, M1 W5) bind an "ambient frame" group 0 of their
//! own (the frame constants and bindings 11–13 and 16, without the characters, which the
//! character dispatch binds read-write as its group 1) and their own group 3, or the view group
//! and group 2 for GTAO: at most two storage buffers a dispatch (the relight's grid words and sky
//! light).
//!
//! Storage buffers per stage are budgeted against the 4-per-stage floor of Vulkan 1.1 phones
//! (see `sapphire_rhi`): vertex 2 (instances, materials), fragment 4 (materials, lights, light
//! lists, characters), compute 3 in the cluster pass (lights, cluster lists, view-space lights)
//! and 3 in the skinning pass (sources, frame data, outputs). That leaves none in the fragment
//! stage, two in the vertex stage and one in each compute pass. The fragment stage's last went
//! to per-character data (M1 C2) because every later per-character need joins it rather than
//! taking a binding: faces' head basis and expressions (C3, beside the rig), the environment's
//! shadow over the face (R4), outlines lit by the rig (C4). Frame-wide data that is not per character goes into
//! uniforms or textures: the shadows' uniforms, cascades and character atlas (R4), the character
//! prepass's targets (C5), the ambient uniforms, the probe grid's atlas and brick table, the
//! reflection cube and GTAO (W5), whose relight packs the grid's data into one storage buffer
//! under the same floor. Group 3 is the last of the 4 bind groups the floor allows; the
//! prepasses, which read no material textures, leave it out, but for the masked ones (M1 C7) and
//! foliage's, which read the base color map for the alpha test. The anime character family binds 8
//! of the 16 sampled textures and 3 of the 16 samplers a fragment stage gets (trilinear, ramp,
//! and nearest for material IDs), leaving 8 textures for frame-wide ones: shadows take two (the
//! cascades and the character atlas) and a comparison sampler (R4), the character prepass two
//! (its depth and IDs) and a nearest sampler (C5), and W5's ambient the last four (the atlas, the
//! brick table, the reflection cube, which C7's reflection add reads too, and GTAO) and a linear
//! sampler: every sampled texture a fragment stage gets, and 10 samplers left. Those are what the
//! layout binds, and wgpu counts that whatever a shader reads: the frame's group 0 has one layout
//! for every mesh family, and the anime character shader samples 13 of the 16, the reflection
//! cube alone of W5's four. The other families bind 1 to 5 (the environment's
//! pipelines read five textures and two samplers, and the same four storage buffers as the anime
//! character's, its own family's in place of that one's). Local lights take
//! only two fragment bindings because both light paths share one list buffer layout, a count and
//! then 16-bit light indices, read by cluster index or by instance slot (passed from the vertex
//! stage as a flat varying). Compute skinning writes
//! vertex buffers and adds nothing to the vertex stage, and packs a mesh's streams, skin and
//! morphs into one buffer, and a frame's jobs, palettes and weights into another, to stay within
//! its four. Draw records are vertex data rather than a third vertex-stage storage buffer for the
//! same reason.
//!
//! # The anime character shader (M1 C1)
//!
//! `shaders/anime_character.wgsl` is one uber-shader for every anime character material (spec
//! §5.12): N·L, pushed toward shadow by vertex AO and the cast shadow and offset by the control
//! map's shadow bias, split at the material's threshold, with an authored shadow color from one
//! of two diffuse modes, ramp rows or two to three analytic bands, both per region. The control
//! map's material ID picks the region (read unfiltered from level 0), or the vertex's own
//! without a control map. The file's header has the details.
//!
//! - **Static permutations** are at most eight bits (`pipelines::Permutation`): of
//!   them, alpha test, transparency, faces, hair, eyes, the layers (M1 C7) and two sides (M1 C8)
//!   are shader variants today, through pipeline-overridable constants, and each
//!   variant's pipelines are built when a mesh or a material edit first needs them. Everything
//!   else (ramp or bands, a deep band, which maps are bound) is a branch on the block that every
//!   pixel of a draw takes alike.
//! - **Draw order** within the main pass: opaque surfaces, alpha-tested ones, their outlines
//!   (only for materials with one), eyes and brows through hair (M1 C5), the sky, then
//!   transparent surfaces blended over it. Draws are grouped by permutation; transparent ones
//!   keep the draw list's order.
//! - **The frame** gives the day/night factor ramp mode blends day and night rows by
//!   ([`FramePacket::day_night`], from time of day), and the ambient light the GI reads
//!   ([`FramePacket::ambient`], a sky-and-ground hemisphere: `ambient_light` in `frame.wgsl`).
//! - **The character light rig (M1 C2)** lights each character in place of the world's sun and
//!   plain ambient: its own key light (the light split, the shadow side's tone and the rim) and
//!   stylized GI, resolved per character by the world and carried by the packet
//!   ([`FramePacket::characters`]). The fragment shader reads the instance's entry of the
//!   per-character buffer (group 0 binding 3; the `characters` module) once, through the
//!   `character` index the vertex stage passes on flat from the instance data, and every
//!   key-light term takes the key from there. Instances the packet doesn't list read entry 0:
//!   the world's key light ([`FramePacket::sun`]) with unstyled GI. The GI is the ambient
//!   hemisphere at a normal turned toward a sphere around the head (where the rig gives one) by
//!   the region's sphere weight and bent toward the camera, HSV-clamped, tinted on skin by the
//!   region's skin weight, and occluded by vertex AO ([`CharacterGi`]). Local lights keep their
//!   own directions and take the rig's luminance ceiling.
//! - **The vertex contract** is `sapphire_assets::mesh`'s: vertex color R ambient occlusion, G
//!   outline-width scale, B outline Z-offset scale, and a flags byte whose low bits are the
//!   vertex's material ID.
//! - **Cast shadows** enter through one function, `cast_shadow`. Its contract with the light rig:
//!   it returns how much of the world's key light (the sun or the moon) reaches the point past
//!   environment casters alone, never the character's own geometry (characters don't
//!   self-shadow), however the rig turns the character's key; the split takes it as it takes
//!   vertex AO. R4 fills it with `cascade_visibility()` (`frame.wgsl`), since the cascades hold
//!   environment casters alone; an instance drawn with this family that isn't a character (a
//!   prop, the sandbox's pedestal) takes `shadow_visibility()`, as environment surfaces do. The
//!   face permutation never calls it (see "Faces").
//!
//! # Faces (M1 C3)
//!
//! A face material (`CharacterSurface::Face`) draws through the face permutation
//! (`PERMUTATION_FACE`), whose light split comes from the face's SDF map and the character's key
//! light in head space instead of N·L (the shader's header and
//! `sapphire_assets::character_maps`, "Head space", give the rules):
//!
//! - **The head** is the character's: each [`CharacterInstance`] carries a [`CharacterFace`]
//!   beside its lighting, a [`HeadBasis`] in world space (the head bone's pose this frame) and
//!   [`FaceExpression`] weights, which the renderer packs beside the rig in the instance's
//!   per-character entry (WGSL `CharacterData::face`). The fragment shader reads it through the
//!   same index as the rig. An instance the packet doesn't list reads entry 0's: a head at rest,
//!   facing +Z with +Y up, with no expression.
//! - **The key light** is the rig's, read once with the body's as `key_direction` and
//!   `key_radiance`: face code reads no light of its own.
//! - **The split** reads the map at the pixel's `u` and mirrored, intersects the horizontal and
//!   vertical channels, and turns the lit margin into the N·L of a sphere whose terminator
//!   follows the map, so occlusion, the control map's bias and locks, the threshold and the
//!   diffuse mode apply as on the body: a face's shadow tones are the body's. So does the rig's
//!   stylized GI, which spherizes a face by its regions' sphere weight.
//! - **Masks:** always-lit eyes and brows, a face highlight, and a nose line that appears as the
//!   head turns from the camera (the face mask); blush and gloom scaled per character (the
//!   expression map).
//! - **The bangs' shadow** (M1 C5): the character's own hair, toward the key light across the
//!   screen in the character prepass, occludes the split as a cast shadow would, so the face
//!   darkens into its authored shadow tone (see "Rim, hair and eyes through hair").
//! - **No cast shadow:** shadow maps are too coarse and unstable at face scale, so the face
//!   permutation doesn't call `cast_shadow` and reads no shadow map. An environment shadow
//!   reaches a face whole, per character (R4): the face pass samples the cascades over a sphere
//!   around the head once a frame, in frames where a face or an eye draws, and writes the result
//!   into the character's entry (`CharacterData::shadow`), which the face takes as occlusion of
//!   its split, with its always-lit eyes and brows, and the eye permutation as its own; never
//!   shadow-map texels on either.
//!
//! # Rim, hair and eyes through hair (M1 C5)
//!
//! The character prepass's readers, in `shaders/anime_character.wgsl` (its header has the
//! formulas) on every tier:
//!
//! - **The depth-offset rim** replaces C1's key-light Fresnel rim on characters' bodies, faces and
//!   hair. A pixel looks across the screen along its normal, the material's width in pixels at
//!   1080 rows (× the region's width scale, and like an outline's × its distance curve and model
//!   scale, so rim and lines keep their proportions at any distance and lens, though not its LOD
//!   cutoff), and compares the
//!   character depth there against its own plus the material's threshold (a filtered
//!   comparison): the rim is where the character ends against what lies well behind it, or
//!   against no character. Where the pixel there is the same character's, the region's overlap
//!   scales it (an arm over the torso). A Fresnel gate and the region's strength scale it. Per
//!   light, the light gate keeps it to the lit side by the material's amount (WuWa) and ZZZ's
//!   back-light weighting scales it by 1 − V·L; it takes the light's radiance, the rig's rim
//!   scale and a tint (half albedo, half white, × the region's rim color). **Local lights rim
//!   too,** through the same mask: a rim from only the strongest light would pop as lights
//!   reorder. Unlisted instances, eyes and transparent surfaces have none.
//! - **Hair** (the hair permutation): the hair mask's occlusion (B) and highlight (R, with G
//!   shifting it), and a band in the key light's color over one of three placements, picked on a
//!   branch: a painted band where N·H on the GI normals passes 1 − width, an angel ring at a
//!   height of the view-space normal (it holds still on screen), or Kajiya-Kay along the
//!   strands. **Decision: strands run along UV v** (root to tip), the direction taken from the
//!   screen derivatives of the position and v, since meshes carry no tangents; hair cards and
//!   strips are authored that way.
//! - **The bangs' shadow on faces:** the face pixel steps toward the key light across the screen
//!   (the material's distance at its depth, the light's view-space direction unnormalized, so a
//!   light along the view casts a short shadow) and gathers the prepass there: the bilinearly
//!   weighted share of its own character's hair more than 5 mm nearer than the face, × the
//!   strength, occludes the split. **Decision: the same on mobile,** where the plan had offset
//!   bangs and a stencil: the prepass runs on every tier anyway, and this costs two gathers and
//!   no extra draw.
//! - **Eyes and brows through hair:** face materials (their always-lit mask) and eye materials
//!   that ask for it (`MaterialFlags::THROUGH_HAIR`) draw a second time after the outlines,
//!   through a pipeline of their variant's own (`fs_through_hair`, blended, no depth write):
//!   where the prepass's ID is the character's own hair and the eye lies within the material's
//!   distance behind it, at the material's opacity faded as the camera turns from head-forward
//!   past its yaw and pitch, at the hair's depth nudged nearer, so what hides the hair hides
//!   them, and fogged as the surface is (`fogged_pixel` at the eye's own position with its character's
//!   share, M1 W3). The rim and the hair's highlight are lit before the surface's one `fogged_pixel`.
//!   Writing depth turns early depth testing off, so the pass tests the prepass first and shades
//!   only the 2 × 2 quads with a pixel under the character's own hair (an answer made the same
//!   across each quad, so the shading's derivatives hold).
//!   **Decision: the ID's two part bits do the stencil's work:** a hardware stencil would
//!   need the main pass's depth-stencil format and a third pass on tilers, while the IDs exist
//!   anyway. They are also C6's hook: eye and brow pixels are marked, and eyes have their own
//!   permutation and through-hair pipeline.
//! - **Counters** ([`CharacterPrepassStats`] in [`RenderStats::character_prepass`]): the
//!   prepass's draws, the characters with a face under the bangs' shadow, the eye and face draws
//!   through hair, and the eye layers' draws (M1 C6); [`RenderStats`] counts hair and eye draws by
//!   variant too.
//!
//! # Anime eyes (M1 C6)
//!
//! Eyes are layered meshes on the eye permutation, built on C5's eye part and its hook, not a
//! system beside them. `shaders/anime_character.wgsl`'s header has the formulas.
//!
//! - **Layers:** each eye material names one (`EyeShading::layer`, the block's `modes.w` third
//!   byte): the eye itself, opaque or alpha-tested, which writes depth and the prepass's eye part;
//!   then, blended, the upper lid's shadow on the eye white (in the eye's shadow tone), the iris
//!   and the highlights. The blended layers are one variant (`SurfaceVariant::EYE_LAYERS`, eye ×
//!   transparent: no new permutation bit), drawn with the transparents after the sky, sorted by
//!   layer and then draw (the draw list's sort key, from the material record's layer), with depth
//!   compared greater-or-equal so a layer modeled on the eye's own surface passes.
//! - **The eye depth mask** is the prepass's second ID. Hair draws last, through a prepass
//!   pipeline that writes R alone, so G holds the nearest surface but for hair. A layer blends only
//!   where G is its character's own eye: a lid (the face) closing over the eye hides the iris and
//!   highlights whatever their depth, and a gaze carrying the iris past the eye white is clipped
//!   there. Eyes through hair test G against their own part too, so a closed eye stays hidden
//!   under the bangs, and the layers draw through by their coverage.
//!   **Decision: the mask is a second channel, not a stencil or another pass.** The prepass
//!   already draws every eye; the second channel costs 2 bytes a pixel and one more write mask.
//! - **Parallax refraction fake** on the eye and iris layers: the base color is read offset along
//!   the surface by the view's along-surface part × the material's depth × the eye mask's R (or
//!   a dome over the iris ellipse, or whole), through the gradients of u and v from screen
//!   derivatives (no tangents). Offset-limited, so it never runs off at grazing angles.
//! - **Highlights** drift (a 2 : 3 Lissajous across the model's front, in the vertex stage) and
//!   sparkle (a sharpened sine), on the packet's time (R4), at a phase per instance slot.
//! - **Fog:** every layer ends in `fogged_pixel` with its character's share, as the surface does.
//!
//! # Material layers and the proximity fade (M1 C7)
//!
//! `shaders/anime_character.wgsl` (its header has the formulas; spec §5.12 "Anime character
//! shading" and "Proximity fade"):
//!
//! - **Layers** over the base shading, each off until a region turns it on, so materials from
//!   before them draw exactly as they did (but for a matcap they named, which now shades), and
//!   each a branch on the block's flags
//!   (`AnimeCharacterParams::FLAG_SPECULAR` and on, `modes.x` bits 12–16), compiled in only for
//!   materials with a layer (`MaterialFlags::LAYERS`, the permutation bit that took the skinned
//!   bit's place) and for eyes: the stylized highlight (thresholded Blinn or minimal GGX of N·H on the key light,
//!   sized by the control map's B and masked by its R, on the lit side, tinted by the albedo);
//!   the matcap (one color or four grayscale spheremaps by the view-space normal, added in the
//!   key light or multiplying the albedo, at a lit and a shadow strength); the reflection add
//!   (above metallic 0.9: W5's reflection cube along the reflected view, the sky at the
//!   ambient's scale, at the region's roughness's mip, × the albedo, on every tier, which the
//!   ambient pass prefilters while a reflective material draws, grid or not); stockings (denier
//!   by N·V, a sheen along the fabric's UV axis and a weave faded to its average before it
//!   aliases); and emission, unlit, breathing over a period at a phase per
//!   instance slot. A body's layer mask (the surface mask slot: R matcap, G metallic, B
//!   emission, A stocking density) paints where each shows. An emissive pixel's glow share ×
//!   the material's bloom is written as the world's share of the pixel (scene color alpha), so
//!   post blooms it as the world's light while the character around it keeps its restrained
//!   bloom (P2's character mask). Compiled into every variant, the never-taken branches cost
//!   the main pass a few percent; behind the bit, materials without a layer pay nothing for
//!   them (spec §5.12 has the measurements).
//! - **The proximity fade** ([`CharacterInstance::opacity`], which `sapphire_world::fade`
//!   resolves from the camera's distance to the body): a screen-space 4 × 4 ordered dither,
//!   turned by the character's entry and, under temporal AA, through its sixteen thresholds in a
//!   16-frame cycle, that every pass drawing the character shares (the `characters` module's docs have the passes): its opaque draws move to
//!   the alpha-tested variants while it fades, so opaque pipelines never discard; the character
//!   and scene prepasses and the outline hulls' prepass draw those variants through masked
//!   pipelines (`prepass.wgsl`, `outline.wgsl`'s `*_masked`), which bind the family's group 3 and
//!   cut out by the alpha test (the base color's alpha × its map's against the cutoff) and the
//!   dither as the main pass does, so the rim, the bangs' shadow, eyes through hair, the
//!   responsive mask and reprojection see the character where it is drawn and alpha-tested
//!   cards at their drawn shape. Under temporal AA the turning pattern resolves into a blend:
//!   the masked scene prepasses mark a fading character's surfaces and hulls in the outline
//!   mask, and the responsive mask gives them the world's reactivity, so the history keeps every
//!   turn of the pattern, moving or not, and the dither's order puts the character and what lies
//!   behind it in every 3 × 3 neighborhood from a fade of 3/16 to 13/16, so the resolve's clip
//!   keeps the blend;
//!   under MSAA the alpha-tested variants' covered entry points (`fs_*_covered`) write a share
//!   of each pixel's samples instead, and the single-sampled prepasses keep the pixels where it
//!   isn't empty. A fading character takes no rim; its shadow stays whole until it's gone. Only
//!   the anime character family fades.
//! - **Driven materials and see-through regions** (M5 L11, [`MaterialDrive`]): branches of the
//!   same shader, no permutation of their own. A character's dissolve cuts its pixels by a value
//!   noise over the UVs (an integer hash, no texture) in every pass the fade cuts, routed as a
//!   fade is, its edge glowing; its emission's scale and a flash ride in its entry. A region's
//!   opacity below 1 dithers its pixels as the fade does, its material drawn through the
//!   alpha-tested variants; its glass reflects the sky by Fresnel, a layer.
//! - **Cutting pixels out** (the alpha test, the dither): decided after every derivative,
//!   discarded at the entry points' one exit after the shading, with only quads cut out whole
//!   leaving early (frame.wgsl's `quad_any`; docs/conventions.md): Apple's Metal compiler has
//!   miscompiled earlier per-pixel discards, writing the cut pixels black with their depth.
//! - **Counters:** [`RenderStats::faded_characters`] and [`RenderStats::faded_draws`].
//!
//! # The environment shader (M1 W4)
//!
//! `shaders/environment.wgsl` is one uber-shader for every environment material: a stylized GGX
//! for the world, softer and less contrasty than the characters drawn over it, so they read on top
//! (look pillar 4). The file's header has the model, and the `environment` module its tiers:
//!
//! - **The key light** is the world's ([`FramePacket::sun`], the frame uniforms' `sun_*`), never a
//!   character's rig. Its N·L, pushed toward shadow by the cast shadow in half-Lambert space,
//!   passes a terminator remap `smoothstep(-w, w, ·)` whose half-width grows with view distance,
//!   so far shading softens into painted masses; the lit side falls off as wrapped Lambert; inside
//!   the terminator the key light keeps time of day's shadow tint ([`FramePacket::shadow_tint`])
//!   times the material's, so shadows are colored, never black; a terminator band (a one-row ramp
//!   read at the terminator's value) tints the transition.
//! - **Ambient light** is the frame's hemisphere (`ambient_light`, shared with the characters'
//!   GI), occluded by vertex AO and the mask map's AO and cavity.
//! - **Specular** is GGX under a clamp, with the roughness remapped into the material's range,
//!   plus the hemisphere's reflection, or with a probe grid the prefiltered sky cube's (M1 W5,
//!   the [`ambient`] module); a zero specular mask leaves a surface matte at every angle.
//!   The tier picks the model ([`EnvironmentSpecular`]): full on desktop, approximate on
//!   Mobile-High, none on Mobile-Low.
//! - **Distance desaturation** greys the albedo with view distance, keeping the light's hue;
//!   **emission** adds HDR light, as much of it as time of day's emission scale shows
//!   ([`FramePacket::emission_scale`], M1 W1's keyed emission) but for the share its material
//!   keeps steady at every hour.
//! - **Local lights** come from the same lists the anime character shader walks.
//! - **Cast shadows** enter through one function, `cast_shadow`, which R4 fills with
//!   `shadow_visibility()` (`frame.wgsl`): the key light's visibility past the cascades (the
//!   environment's casters) and every character's own shadow (its map on desktop, its capsule on
//!   phones). It joins the terminator's input, so shadows take its remap, tint and band.
//! - **Wet surfaces (M5 L4):** the frame's weather ([`Weather`]) darkens porous surfaces, glosses
//!   every surface with a film of water and fills puddles in a world-space mask on flat ground,
//!   which reflect the zone's probes; a dry frame skips it in a uniform branch (the `environment`
//!   module's "Wet surfaces"). Mobile-Low darkens only.
//! - **Outlines:** the environment draws no inverted hull in M1 (decision): its edges are the
//!   spec's screen-space edge pass, a later desktop option; props that should read like
//!   characters use the anime character family.
//! - **The final color** is produced in one place at the end of the fragment shader, where the
//!   frame's fog joins it (`fogged_pixel`, M1 W3).
//!
//! # Shadows (M1 R4)
//!
//! The [`shadows`] module has the design; in short:
//!
//! - **Who casts and receives:** the frame's character list classifies. Environment instances
//!   cast into the cascades and receive everything; characters cast only their own shadow (a
//!   tile of the character atlas on desktop, their [`CharacterBody`]'s capsule on phones) and
//!   receive the cascades and a few other characters' own shadows (M5 L12,
//!   [`ShadowSettings::others`]), never their own, so they never shadow themselves. Alpha-tested
//!   anime character surfaces cast their cutout, and a dissolve's cut.
//! - **The cascades:** 4 on desktop and 2 on phones ([`ShadowSettings`] per tier), fit to
//!   spheres around the view's slices and snapped to texels under a quantized key light, the far
//!   ones cached and drawn in turns; a tent PCF that receivers' splits and terminators threshold.
//! - **Passes:** side effects before the main pass (each cascade drawn, the character atlas, the
//!   face pass), never jittered; [`RenderSettings::shadows`] `None` draws none and compiles the
//!   shaders as they were. [`ShadowStats`] in [`RenderStats::shadows`] count them.
//! - **Mesh bounds** live in the mesh records (the cooked bounds as a sphere), which the
//!   per-object light lists, the outlines' LOD cutoff, the casters' culling and the main view's
//!   (`view_cull`) read.
//! - **Outlines:** lit lines receive the cast shadow as their surface does (a face's line the
//!   face pass's whole value); hulls cast none.
//!
//! # Material families on meshes (M1 W4)
//!
//! A mesh's material slots bind anime character, environment, fog card (M1 W3) or foliage (M1 W6)
//! materials, mixed freely, and [`Renderer::upload_mesh`] takes all four (the sky family is
//! [`RenderError::NotDrawable`]; foliage needs a static mesh with a foliage stream, else
//! [`RenderError::NoFoliageStream`] or [`RenderError::DeformedFoliage`]). Each submesh draws
//! through its family's shader:
//!
//! - **Surface variants** are a coverage (opaque, alpha-tested, transparent) and a shading: the
//!   anime character shader for a part (body, face, hair, eye), the environment shader, the
//!   foliage shader (M1 W6), or the fog card shader (always transparent). With the layered and
//!   the two-sided ones they're 49, each a pipeline per position format, built when a draw first needs it; the opaque and alpha-tested
//!   face and eye variants have a through-hair pipeline too (M1 C5).
//! - **Draws sort by pipeline:** the draw list groups them by position format and variant, so the
//!   families never interleave whatever order instances and submeshes come in. In each coverage
//!   characters draw before the world (the environment, then foliage), so depth rejects the
//!   world behind them; then the characters' outlines, the sky, transparent surfaces of both,
//!   and fog cards last, back to front by their instances' bounds (the [`fog`] module).
//! - **Scene groups:** each family's pipelines bind group 2 with its own parameter buffer beside
//!   the instances (and a third binding of the family's own: fog cards' depth, foliage's wind);
//!   the main pass rebinds group 2 only when the family changes.
//! - **The prepasses** draw every family's opaque and alpha-tested surfaces into the scene
//!   prepass (depth, normals, velocity, which temporal AA reads), foliage through pipelines of
//!   its own that bind group 3 and cut its cards out, and the anime character family's
//!   alpha-tested variants through masked pipelines that do the same (M1 C7); the character
//!   prepass draws the anime character family's surfaces of the instances the frame lists as
//!   characters alone, so a skinned prop or an anime-shaded pedestal is never taken for a
//!   character.
//!
//! # Outlines (M1 C4)
//!
//! Outlines v2 (`shaders/outline.wgsl`, whose header gives the formulas; spec §5.12
//! "Outlines") draw the anime line art as inverted hulls, one per outlined draw, after the
//! opaque surfaces in the main pass and again in the scene prepass:
//!
//! - **Outline normals** are smoothed normals the cooker bakes or the artist authors, stored in
//!   the tangent frame of the vertex's own normal, a frame derived from the normal alone
//!   (`sapphire_assets::mesh::outline_frame`), so split vertices at a hard edge share one hull
//!   direction and the hull stays closed. Compute skinning carries them across with the normal
//!   (see the `skinning` module).
//! - **Width:** the material's width in pixels at 1080 rows × the region's scale × vertex color
//!   G × the material's model scale × a two-segment curve over the *effective distance*, the
//!   view depth normalized to a 45° field of view, so a line keeps its width wherever a
//!   character looks the same size. Outside the curve the line keeps its width in the world.
//! - **Extrusion** in view space, with the normal's depth replaced by the material's flatten
//!   amount, and a push-back along the view ray (Z offset × vertex color B), both through one
//!   unjittered matrix so the prepass's hull lands where the main pass's does.
//! - **Color:** the region's outline color, blended toward it × albedo, lit as the surface is:
//!   the rig's key light through the light split and shadow tone, plus its GI flattened toward
//!   the camera, by the material's lighting weight.
//! - **LOD cutoff:** past a material's cutoff (effective meters, × `r.outline_distance`,
//!   [`Renderer::set_outline_distance`]) the frame drops the hull, per draw, on the instance's
//!   bounding sphere (the `outlines` module); the width fades out over the cutoff's last
//!   quarter first. [`RenderStats::outline_draws`] and [`RenderStats::outlines_culled`] count
//!   both.
//! - **Velocity:** the scene prepass draws each hull with this frame's and the last drawn
//!   frame's clip positions and writes its line's velocity, the silhouette's motion rather than
//!   the hull point's (M1 P1), and the outline mask, which makes lines fully reactive in the
//!   responsive mask ([`temporal`]): under TAA a moving line follows the silhouette and is
//!   drawn from the current frame.
//!
//! # The sky (M1 W2)
//!
//! `shaders/sky.wgsl` draws the sky over a fullscreen triangle at the far plane, in the main pass
//! after the opaque surfaces and their outlines (depth test `Equal`, so only uncovered pixels
//! shade) and before transparent ones, and the same shader without the discs into the sky cube.
//! The `sky` module has the details:
//!
//! - **Layers**, back to front: the gradient (`sky_color()` in `frame.wgsl`, unchanged, which the
//!   anime character shader reads for ambient), stars, the Milky Way and the material's nebula
//!   on the turning celestial sphere, the glows, the discs, cirrus and the card clouds, whose
//!   map holds painted light or, for a material that says so, the clouds' shape for the key
//!   light to shade (M1 X1 part 2e). A layer at zero is skipped on a
//!   branch every pixel takes alike, and leaves the gradient exactly as it was; under the
//!   horizon, and where a cloud texel covers nothing, pixels skip the layers that add nothing.
//!   The nebula's and the lit clouds' pipeline variants are built only for a material that has
//!   them, on its first draw.
//! - **Data:** time of day's [`SkyLayers`] (disc colors and glows, star brightness, the nebula's
//!   colors, cloud tones and coverage) and [`Celestial`] (where the bodies are, and the sphere's
//!   turn), and the
//!   packet's sky material ([`FramePacket::sky_material`]), or [`SkyMaterial::default`]
//!   (`sapphire_assets::material`), which the renderer uploads at creation. The CPU folds them,
//!   with the clouds' drift reduced in `f64` from the packet's unwrapped time, into one uniform
//!   block a frame.
//! - **The sky cube:** the sky without geometry, discs or stars, `Rg11b10Ufloat` (or
//!   `Rgba16Float`), one level, 256² on desktop, 128² on Mobile-High and 64² on Mobile-Low
//!   ([`SkySettings`] per tier), all six faces on the first frame and then a face every frame
//!   (every other one on Mobile-Low), in a side-effect pass before the main pass. Its readers are the ambient probes
//!   and reflections (W4, W5, C7).
//! - **Stats:** [`SkyStats`] in [`RenderStats::sky`]: the layers drawn, the pipelines built, the
//!   cube's faces and sky materials that weren't.
//!
//! [`SkyMaterial::default`]: sapphire_assets::material::SkyMaterial
//!
//! # Material buffers
//!
//! Each material family has a parameter buffer of its own, an array of its block
//! (`shaders/materials.wgsl`, mirroring `sapphire_assets::material`): 1,584 bytes for the anime
//! character family (1,120 until the material layers, M1 C7; 944 until the depth-offset rim's
//! per-region settings, M1 C5; 896 until outlines v2, M1 C4), 80 to 160 for the others. One shared array would pad every slot to the
//! largest block, and a pipeline only reads its own family, so each family's pipelines bind
//! their buffer as group 2 binding 1 and the storage-buffer budget above is unchanged. The sky
//! draws one material at a time and reads its block from the CPU mirror into its frame uniforms
//! (see "The sky"), so the GPU copy of the sky family's buffer goes unread. A draw
//! record's `material` is the slot in that buffer; a slot is kept until its material is freed
//! and written through a CPU mirror, so editing a material uploads its one block with the next
//! frame and nothing else. Every family uploads and binds its textures today; meshes draw with
//! the anime character and environment families, so [`Renderer::upload_mesh`] accepts their
//! materials, and the sky draws with a sky material.
//!
//! Material textures are sampled with explicit gradients (taken once per pixel, in uniform
//! control flow) so that unbound slots can be skipped on a branch, and every sample goes through
//! the slot's swizzle code from the block, which makes ASTC's two-channel textures read as
//! BC5's do.
//!
//! # Later milestones
//!
//! - **M1:** material/mesh draw sorting within each pipeline's group (draws already group by pipeline,
//!   M1 W4). The [`FramePacket`] grows with the systems that
//!   feed it: VFX and UI, plus UI-inset views (shadow views are the renderer's own,
//!   derived from the key light).
//! - **Skinning** (see the `skinning` module): skinning only visible instances, at their
//!   selected LOD's prefix; exact normals for
//!   non-uniformly scaled joints; outline-normal deltas for morph targets that bend hard edges;
//!   vertex pulling for multi-draw-indirect of skinned instances.
//! - **Prepasses:** an `Equal` twin for the environment's alpha-tested surfaces, which the scene prepass
//!   cuts since M6 Z3 (the anime character family's since M1 C7, foliage's since M1 W6), so a frame that
//!   draws one can test `Equal` too (see "A depth-equal main pass").
//! - **Local lights** (see the `lights` module): cluster occupancy counted on the GPU, light
//!   layers (VFX lights kept off faces and rims), local-light shadows, and two-level culling for
//!   hundreds of lights.
//! - **Levels of detail past D5's:** static draws choose theirs since M5 D4 and the characters the
//!   stage lets draw coarser since M5 D5 (the `levels` module), skinning only the finest drawn
//!   level's prefix ([`DrawnBy::finest`]); foliage, fog cards and what deforms without being a
//!   character draw level 0, and a switch pops (no crossfade, no impostors).
//! - **Android pre-rotation:** whether the compositor rotates every frame has to be measured
//!   on a real phone first (spec open question Q14).
//! - **Upscaling** (spec §5.12, "Anti-aliasing and upscaling"): temporal AA upsamples on the
//!   desktop tiers (M1 R7); elsewhere, below render scale 1, the scene is upsampled bilinearly.
//!   A spatial upscaler (an FSR1-style EASU and RCAS port, or MetalFX spatial) takes over on
//!   phones, and DLSS or MetalFX temporal can replace the resolve ([`temporal`] module docs);
//!   the quality tiers' render scale and dynamic resolution drive their input size.
//! - **The environment shader** (see above): screen-space edges for the environment (desktop); rain on
//!   terrain and foliage, which stay dry under M6 W7's rain on surfaces (the `rain_surfaces` module).
//! - **The sky** (see the `sky` module's later milestones): weather, moon phases, cloud shadows,
//!   a cheaper sky filling the view, and its cubes as frame graph resources.
//! - **The anime character shader** (see above): screen-space reflections on the desktop tiers
//!   for the reflection add, which reads W5's prefiltered reflection cube at the region's
//!   roughness on every tier today; the proximity fade could give fading pixels their own
//!   responsive weight, so temporal AA settles the dither faster. Outlines take their width's
//!   region per vertex (the vertex stage reads no textures): a width texture would make group 3
//!   visible to it. Cooked MikkTSpace tangents replace the normal map's screen-derivative frame
//!   (outline normals need none: their frame is derived from the normal), and give Kajiya-Kay a
//!   strand direction of the mesh's own.
//! - **Rim, hair and eyes through hair** (see above): a rim against the environment's depth
//!   step too (today anything that isn't a character counts as far behind), from a scene depth
//!   every tier keeps; a per-character rim scale in `CharacterData` if one material needs two;
//!   the bangs' shadow from local lights; faces through hair for transparent faces; a rim mask
//!   texture (MToon's `rimMultiplyTexture`) if per-region strength proves too coarse; under
//!   MSAA, a through-hair depth nudge from the hair depth's slope (today a fixed ratio from the
//!   pixel center's depth, which samples of bangs steeper than about 80° to the view can fail).
//! - **Anime eyes** (see above): the eye depth mask is single-sampled, so under MSAA a layer's
//!   edge against a lid steps by whole pixels (a per-sample mask, or a coverage-weighted one from
//!   a gather, if close-ups show it); through hair, each layer blends over the hair on its own, so
//!   stacked layers pale the iris a little where the eye white shows under its coverage (a
//!   composite of the layers in one draw would fix it); highlights share their instance's phase
//!   (a per-material phase offset if one eye's two highlights should glint apart); a refracted
//!   ray (an index of refraction) instead of the offset limit, if the shift should grow toward
//!   grazing angles.
//! - **Faces** (see above): light layers,
//!   so local lights split on faces by the face map or not at all (today they split on the
//!   face's normals, as on the body); a face-SDF threshold debug view (F5's views).
//! - **Shadows** (see the [`shadows`] module's later milestones): alpha-tested casters of the
//!   other families cut out (foliage's do, M1 W6), characters shadowing each other, a static far
//!   term past the cascades, cheaper receivers (a smaller far tent or a desktop shadow mask),
//!   clearing only the atlas tiles drawn, cloud shadows and local-light shadows, and GPU culling
//!   of casters.
//! - **Permutations' remaining passes:** the prepasses cut the other families' alpha-tested
//!   materials out (a variant binding group 3, as foliage's do) once something reads them;
//!   transparent surfaces sort back to front with draw sorting; alpha-to-coverage for the other
//!   families' alpha-tested surfaces under MSAA (foliage writes its own sample mask).
//! - **Anisotropic filtering** joins the quality tiers.
//! - **Shader builds** (see the `shader_builds` module): M4's PSO warm-up builds a pack's listed
//!   pipelines ([`Renderer::prewarm`], at a load since M3 K1) on workers while the game draws, and a cache of
//!   pipelines by descriptor lets a build in flight take the pipelines built lazily meanwhile
//!   instead of starting again; WESL imports replace the concatenation.

pub mod after_resolve;
pub mod ambient;
pub mod beams;
mod bind_cache;
mod bounds;
mod buffer;
mod character_prepass;
mod characters;
pub mod color_vision;
pub mod counts;
pub mod cover_surfaces;
mod coverage;
pub mod debug_draw;
pub mod debug_view;
mod draw;
mod environment;
pub mod fog;
pub mod foliage;
pub mod foliage_field;
mod frame;
pub mod froxels;
mod gpu_types;
pub mod graph;
pub mod grass_trail;
mod held;
pub mod ice_surfaces;
pub mod inset;
mod interface_screen;
mod levels;
mod lights;
mod materials;
mod measure;
mod memory_ledger;
mod mesh_pool;
mod mip_streaming;
mod near;
mod outlines;
mod overlays;
mod raise_staging;
// The GPU tests' panic counter, for the lib's tests that lose a device on purpose.
#[cfg(test)]
#[path = "../tests/gpu/panics.rs"]
mod panics;
mod pipeline_builds;
mod pipelines;
pub mod planar_reflection;
pub mod post;
pub mod precipitation;
pub mod quality;
pub mod rain_surfaces;
mod readbacks;
mod renderer;
mod retire;
mod scene;
pub mod screen_reflections;
mod shader_builds;
mod shaders;
pub mod shadows;
mod skinning;
mod sky;
pub mod snow_press;
pub mod temporal;
pub mod terrain;
pub mod texture;
pub mod trenches;
mod ui;
mod unseen;
pub mod vfx;
mod view_cull;
mod warm_up;
pub mod water;
pub mod wind;

pub use ambient::{
    AmbientOcclusion, AmbientStats, GtaoSettings, MAX_PROBE_KEYS, ProbeKeys, ReflectionProbesHandle,
    ReflectionSettings,
};
pub use beams::{Beam, BeamSettings, BeamStats};
pub use character_prepass::CharacterPrepassStats;
pub use characters::{character_shade_light, one_character};
pub use color_vision::ColorVision;
pub use counts::{FrameCounts, MESH_LEVELS, PIPELINE_PASSES, PassCounts, StateChanges};
pub use cover_surfaces::{CoverLattice, CoverSurfaceSettings, CoverSurfaceStats, Glints};
pub use coverage::{TextureCoverage, TextureCoverageFrame, texture_streams};
pub use debug_draw::DebugDrawPassStats;
pub use debug_view::{CullPose, DebugView, DebugViewStats, StreamedTops};
pub use draw::{DrawRuns, RunStats};
pub use environment::{EnvironmentSettings, EnvironmentSpecular, ProbeLookup};
pub use fog::{
    BeamFogVolumes, FOG_LIFT_SLOTS, FOG_VOLUME_SLOTS, FogStats, FogVolumeSettings, FogVolumeSkip,
    LateFogVolumes, MAX_UNDERWATER_DENSITY, Underwater, WATERLINE_BAND,
};
pub use foliage::{FoliageSettings, FoliageWeather, FoliageWeatherStats, LocalAir};
pub use foliage_field::{
    FieldChunk, FieldError, FieldImpostor, FieldInstance, FieldKind, FieldPreview, FieldSettings, FieldStats,
    FieldVertex,
};
pub use frame::{
    CameraData, CasterReach, CellPart, CharacterBody, CharacterDetail, CharacterFace, CharacterInstance,
    CharacterWeather, FaceExpression, Footing, FramePacket, FramePacketRing, HeadBasis, InsetCutIn,
    InsetView, InstanceDeltas, InstanceId, LightKind, LocalLight, MAX_STORM_CELLS, MaterialDrive,
    MeshInstance, MoonPhase, PacketRange, Rainbow, ShadowRole, SkinnedInstance, SkyOptics, StormCell,
    StormDeck, StormSky, ViewData, Weather, Wind, WindField, WindVolume,
};
pub use froxels::{FroxelAir, FroxelStats};
pub use grass_trail::{GrassTrailSettings, GrassTrailStats};
pub use held::{HELD_CLEAR_PASS, HoldStats};
pub use ice_surfaces::{IceSurfaceSettings, IceSurfaceStats};
pub use inset::{InsetSettings, InsetStats, MAX_INSETS, Supersample};
pub use interface_screen::InterfaceScreen;
pub use lights::capsule_bins::{BINNED_CAPSULES, CapsuleBinStats, UNBINNED_CAPSULES};
pub use lights::{LightPath, LightStats, MAX_LIGHTS};
pub use materials::MaterialHandle;
#[doc(hidden)]
pub use measure::{
    CharacterCleanups, CharacterSwitches, HullShadow, MaterialRead, MeasuredPixels, ShadowSwitches,
};
pub use memory_ledger::{LEDGER_ROWS, LedgerRow, MemoryLedger};
pub use mesh_pool::{MeshHandle, MeshPoolStats, VariantSlot};
pub use near::DepthFade;
pub use pipeline_builds::{
    BuiltPipeline, FirstUseBuild, FirstUseReport, LOAD_CONSTANTS, PipelineFamily, PipelineInventory,
    PipelineStats, PipelineWarmup, WarmUpBuilds, built_twice, label_pipelines_by_key, warm_up_builds,
};
pub use planar_reflection::PlanarReflectionStats;
pub use post::{
    ADAPTATION_BAND, ADAPTATION_DEAD_BAND, ADAPTATION_KEY, ADAPTATION_PASS, AdaptationStats, BloomParams,
    CharacterBloom, ChromaticAberration, ColorGrade, Crt, DepthOfFieldSettings, Desaturation, Diffusion,
    DrawnEffects, Duotone, EffectCoverage, EffectScale, FLARE_EASE_LEFT, FLARE_EASE_SECONDS, FLARE_PASS,
    Flash, Focus, GLARE_GAIN, GLARE_SURROUND, GLARE_TAPS, GLARE_THRESHOLD, GlareSettings, Glitch,
    GradientBlend, GradientLayer, GradientShape, Halftone, Inversion, LensFlare, LightShafts,
    MAX_BLOOM_LEVELS, MAX_GRADIENT_LAYERS, MAX_RADIAL_BLUR_TAPS, MAX_SHAFT_LENGTH, MAX_SHAFT_TAPS,
    MIN_SHAFT_TAPS, PostEffectSettings, PostEffects, PostParams, PostStats, PostVariants, RadialBlur,
    SHAFT_MARCH_PASS, SHAFT_MASK_PASS, SHAFT_PASSES, ShaftSource, SpeedLines, ToneCurve, UPSCALE_PASSES,
    Upscaler, Vignette, VignetteTint, adaptation_step, adaptation_wanted, flare_eased, flare_share,
    shaft_taps,
};
pub use precipitation::{
    PrecipitationFrame, PrecipitationKinds, PrecipitationSettings, PrecipitationStats, SheetStreaks,
    ShelterMap, ShelterRead,
};
pub use rain_surfaces::{RainSurfaceSettings, RainSurfaceStats};
pub use screen_reflections::{ScreenReflectionStats, ScreenReflections};
pub use snow_press::{PressRefill, SnowPressSettings, SnowPressStats};
pub use unseen::UnseenDraws;
pub use water::{
    MAX_FALLS, MAX_RING_EVENTS, OceanSettings, RING_EVENT_LIFE, RING_EVENT_SPEED, RingEvent, WaterCaustics,
    WaterFall, WaterFalls, WaterHandle, WaterInfo, WaterLook, WaterReflection, WaterSettings, WaterStats,
    WaterSurface,
};
pub use wind::WindSettings;
// The frame's look, which the packet carries and time of day resolves: plain data of a crate of
// its own, beneath the renderer and time of day, so tools that light by it link neither.
pub use after_resolve::AfterResolvePasses;
pub use levels::{LevelSettings, LevelStats, LevelsMode};
pub use mip_streaming::{DEFAULT_MIP_BUDGET, MipStreamingStats};
pub use raise_staging::{RaiseLanding, RaiseStaging, gate as staging_gate};
pub use renderer::{
    CHARACTER_PREPASS, HELD_UPLOADS_PASS, HalfPrecision, MAIN_PASS, MIN_RENDER_SCALE, MainDepth, Msaa,
    PREPASSES, PrepassTargets, RenderError, RenderSettings, RenderStats, RenderTimings, Renderer,
    SCENE_PREPASS, ShaderUpdate, TierBuild, TierRefused, scaled_size,
};
pub use sapphire_look::{
    AmbientLight, CameraRim, Celestial, CharacterGi, CharacterLight, CharacterLighting, CharacterShade,
    CloudLight, DirectionalLight, Fog, FogLayer, FogLift, FogVolume, FogVolumeShape, HeightFog,
    MAX_FOCUS_BLUR, Nebula, SkyDisc, SkyGradient, SkyLayers, UiAtlas, UiDrawList, UiFieldFormat,
    UiGlyphStats, UiPageState, UiPageUpload, UiQuad, UiRun, UiSource, VfxAtlasId, VfxBend, VfxBound,
    VfxDecal, VfxDecalBlend, VfxDecalShape, VfxDistortion, VfxErosion, VfxFlipbook, VfxFrame, VfxLight,
    VfxMesh, VfxMeshParticle, VfxMeshShape, VfxOwners, VfxPattern, VfxPointLight, VfxRibbonPoint, VfxShape,
    VfxSheet, VfxSheetFrame, VfxSheetTiming, VfxSprite, VfxSpriteBend, VfxStamp, VfxStatelessEmitter,
    VfxStats,
};
pub use scene::{DrawListChange, DrawListRebuild};
pub use shader_builds::{ShaderBuildStats, ShaderOutcome, ShaderRequest};
pub use shaders::{ShaderError, ShaderFile, ShaderSources};
pub use shadows::{
    CascadeCache, CascadeRefit, CasterCulling, DeckShadow, HOLD_SHARE, LightLatch, ShadowFilter,
    ShadowSettings, ShadowStats,
};
pub use skinning::SkinningStats;
pub use sky::{SkySettings, SkyStats};
pub use temporal::{HistoryReset, ResolveOutputs, TemporalStats, TemporalUpscaler, UpscalerFallback};
pub use ui::{UI_PASS, UiStats};
pub use vfx::VfxRenderStats;
pub use vfx::atlas::{EffectAtlas, EffectAtlasError, layer_table as effect_atlas_layers};
pub use vfx::distortion::{DistortionResolution, PASS as DISTORTION_PASS};
pub use view_cull::{CullingMode, CullingThresholds, DrawnBy, FAR_PROXY_LINE, ViewCullingStats};
pub use warm_up::{WarmUpProgress, WarmUpRequest, WarmUpStats};

/// Log target for this crate.
pub(crate) const LOG_TARGET: &str = "sapphire::render";

/// The system's allocator, counted: unit tests hold a frame's counting to no allocation (M5 B4).
#[cfg(test)]
#[global_allocator]
static GLOBAL: sapphire_core::alloc::CountingAllocator<std::alloc::System> =
    sapphire_core::alloc::CountingAllocator::new(std::alloc::System);
