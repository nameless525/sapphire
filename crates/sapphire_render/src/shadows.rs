//! Shadows (M1 R4; spec §5.12 "Lighting", look pillars 2 and 4): the world key light's cascaded
//! shadow maps, each character's own shadow, and what every surface receives. Anime shadows are
//! clean, stable shapes in colored tones, so this module is built for stability first: no acne,
//! no shimmering edges as the camera or the sun moves, and no noisy self-shadowing on
//! characters.
//!
//! # Who casts and who receives
//!
//! **Decision: the frame's character list classifies.** An instance listed in
//! [`FramePacket::characters`](crate::FramePacket::characters) with a valid entry is a character
//! this frame; every other instance is environment. No flag or layer of its own: the renderer
//! already resolves each instance's character entry per frame (`InstanceData::character`, M1
//! C2), and the shaders branch on that same index, so casting and receiving can never disagree.
//! The planner classifies from that resolution itself (the `characters` module's table, M1
//! review RS-005), not from the packet again: an instance past the 16,383 entries the
//! character prepass's IDs hold shades as the world and casts as the world, and an instance
//! listed twice in two states casts with the body of the entry it reads.
//!
//! | | casts into | receives |
//! |---|---|---|
//! | environment | the cascades | the cascades, every character's own shadow |
//! | character | its own shadow only (a map on desktop, a capsule on phones) | the cascades, and a few other characters' own shadows (M5 L12) |
//!
//! So a character never shadows itself, C2's contract for `cast_shadow`: the cascades hold
//! environment casters alone, and a character's own shadow is received by the environment and by
//! the other characters, never by its own instances ("Characters shadowing each other").
//!
//! - **Character bodies** ([`CharacterBody`](crate::CharacterBody)) group a character's
//!   instances: instances whose entries have equal bodies are one character, which draws one
//!   map or casts one capsule. A body no instance's entry has (an instance listed again in
//!   another state left it) casts nothing.
//! - **Faces and eyes** never sample a shadow map (C3's contract). A small compute pass
//!   (`face shadows`) samples the cascades over a sphere around each character's head once a
//!   frame, in frames where a face or an eye draws, and writes the result into the character's
//!   entry (`CharacterData::shadow`), which the face and eye permutations take as occlusion: an
//!   environment shadow reaches a head whole, even one that draws eyes and no face.
//!
//! # The cascades
//!
//! `cascades` maps of `resolution` texels, layers of one `Depth32Float` array, reverse-Z (depth 1
//! toward the light, cleared to 0), cover the view out to `distance` ([`ShadowSettings`], per
//! tier: 4 on desktop, 2 on phones). The `fit` module says how they stay still:
//!
//! - **The key light is quantized:** the shadow slope is rounded to 5 mm per meter of height, so
//!   slow time-of-day motion leaves the maps exactly still between steps.
//! - **And latched** (M6 S1, [`ShadowSettings::light_latch`], [`LightLatch`]): the shadows hold the
//!   step they took until `frames` frames have passed, or until the newest step is `steps` steps
//!   from it, whichever comes first, and take the newest at once on a camera cut, on the first
//!   frame with a view and after a frame without one. A hard two-tone edge carries a step of a few
//!   centimetres better than a cascade redrawn every frame or two costs: with the hour running
//!   at dusk the quantized light steps every few frames, and each step draws every cascade again.
//!   The shading's key light isn't latched, only the direction the maps are cast along. Each
//!   tier's numbers, and what they hold back, are in `tiers.ron`.
//! - **Stable fits:** each cascade covers the sphere around its slice of the view frustum, whose
//!   size never changes as the camera turns, centered on whole texels of light space, so the
//!   grid stays fixed to the world as the camera moves. Shadow views are never jittered (temporal
//!   AA jitters the main view alone).
//! - **Caching:** the farthest `cached_cascades` are drawn in turns, one a frame (with one, every
//!   other frame), and otherwise sampled as last drawn, with the matrices they were drawn with.
//!   All are drawn again when the shadows take a new light (a step, as latched), on a camera
//!   cut and after a frame without a view; a cached one early once the view has moved an eighth of its width. A
//!   cascade nothing casts into is drawn once, empty, and then left as it is (under its new fit)
//!   until something does. The cache keeps only what was drawn (M1 review RA-001): a frame can
//!   be prepared and lose its passes (never recorded, or recorded into a graph that was
//!   dropped, rejected or sized to nothing), so a cascade pass marks that it ran when it
//!   records, and the cascades a frame planned without that mark are drawn again with the
//!   next.
//! - **Keeping the cascades** (M5 D8, [`ShadowSettings::cache`], [`CascadeCache`]; `Held` on every
//!   tier, since it costs no memory). Kept, a cascade is drawn only when its fit moved or its
//!   casters changed, on its turn for a cached one: the depth it holds is what drawing it would
//!   write. The plan keeps per slot what each map holds (its cascade bits and levels as last drawn)
//!   and compares the frame's casters with it, so nothing is hashed: a caster that came, left,
//!   changed level or moved by itself leaves the maps it is in or was in stale, and foliage in the
//!   wind, or where grass's trail moves it (M6 S1g, "Grass's trail" below), the fresh cascades it is
//!   in. Moving by itself means what changes its depth without the
//!   plan seeing a new caster list: a skinned or morphed environment instance (characters cast into
//!   maps of their own, never the cascades), an instance moved this frame (its transform isn't the
//!   one it was last drawn with), and one cast through a pipeline that reads a texture (alpha-tested
//!   foliage, the masked anime character variants) on a frame a texture its material binds was
//!   raised, lowered or rewritten: only those (M5 Z3a), so the streamer at work leaves held what
//!   doesn't read what it changed. The renderer hands the plan each material it rebinds or that
//!   binds a texture rewritten in place, and the plan finds their cut-out casters in a list sorted
//!   by material that it makes once a draw list build.
//!   The slots' freed and meshed lists say what left, came or changed mesh, whatever slot it
//!   reuses; a mesh or material replaced in place or rebuilt shaders forget every map. A lost frame
//!   forgets each cascade it drew, as in turns, so the next frame fits and draws it again: what the
//!   plan keeps is of what a map holds, never of what a lost frame would have drawn. Held, a cached
//!   cascade keeps its fit on its turn until the view's has moved a 64th of its width
//!   ([`HOLD_SHARE`]), across the light or along it (M5 Z3a: along it, its depth range trails the
//!   view's as its square does), inside the eighth it already trailed by before an early refit: a walk
//!   redraws the far cascades every few metres instead of every other frame, and a sampled view
//!   shows no receiver the view's fits cover left uncovered by the held ones. `Turns` draws as before, for comparisons and the
//!   golden scenes from before it that move (the sandbox's `--shadow-cache`). An instance the packet
//!   names as casting into the fresh cascades alone (M6 H5, [`CasterReach::Fresh`](crate::CasterReach::Fresh), a floater riding
//!   the waves) is none of a cached cascade's casters, so its motion never draws a cached one again.
//! - **Refits over two frames** (M6 S1b, [`ShadowSettings::refit`], [`CascadeRefit`]; split on Desktop-High, its halves
//!   balanced since line 78, below; whole on the other tiers).
//!   Held, a cached cascade that takes the view's place on its turn draws its whole map again on that frame, the frames
//!   where a walk's shadows cost most. Split, it draws it on two of its turns: the first draws the casters of its first
//!   meshes, half its triangles at their levels (the mesh crossing the line split, so the halves draw about the draws a
//!   whole map does; meshes and casters in order of where they stand, slot and handle, which follow streaming's order
//!   and vary run to run, breaking only exact ties), into the refit map (one more map of a cascade's size, a texture of
//!   its own, 16 MiB at 2048²), while receivers read the old fit and its map; its next turn copies the refit map into
//!   the cascade's layer and draws the rest there, the foliage field's and terrain's casters with them, and receivers
//!   read the new fit from that frame. So no receiver reads a half-drawn map, and depth being the nearest of what
//!   draws, in any order, the map is the one drawing it whole writes, texel for texel, for casters that don't sway.
//!   Each held cascade's work stays on its own turns, as drawn whole, so no frame draws more of the held cascades than
//!   before. One refit is in flight at a time: one due while another's waits for its second half waits for its own next
//!   turn. The old fit covers the turns it waits: it trails the view by the hold share and a few frames, inside the
//!   eighth an early refit allows. Only a held place taken on its turn, at its size, splits; a new light, a cut, an
//!   early refit, a new size and a fit anything moves in by itself draw whole. A second half whose first no longer
//!   stands (an instance it drew moved, left, changed level or mesh since, or every kept map was forgotten) and a refit
//!   the view jumped a quarter radius from draw whole (the jump at once); a lost frame that drew its first half forgets
//!   the refit, and one between its halves keeps it, since the refit map holds what it held. A still view never refits,
//!   so a still picture is drawn as before. [`ShadowStats::refit_halves`] and [`ShadowStats::refits_split`] count them.
//! - **Balanced halves** (M6 S1f, [`CascadeRefit::Balanced`]; Desktop-High's since its timed probes, line 78). Split,
//!   the second half draws the rest of the instances and all of the foliage field and terrain, so on a nature frame it
//!   is about the whole map.
//!   Balanced, those split too, each by half its triangles: the first half lists the field's casting chunks for the new
//!   fit and draws those first in its order (a chunk whole in one half; the chunks the grass trail can push, rooted
//!   within a cell of its square, all in the first, whose frame's trail they read), terrain its patches' quarters
//!   (half of them by count, each the same mesh), and the instances as split. The rest is kept as listed and drawn in
//!   the second half as the first half's frame had it: the field's chunks at the levels, plant ranges and air they
//!   had, through a group binding the first half's wind (a copy of its buffer) and a trail at rest (none of them is
//!   pushed); terrain's quarters through a group binding the first half's uniforms (its eye, which their levels morph
//!   by). So the map is a whole draw's at the first half's frame, texel for texel, still or moving, but for instances
//!   that sway, which draw at their own half's frame as split's do (their flutter is under a held cascade's texels,
//!   below), and receivers read it a turn later as split. It stands while what the
//!   halves draw from does: a cell holding chunks kept for the second half placed again or taken (whose ranges other
//!   plants may take), the plants laid out again, the field's kinds set again or a casting kind's texture changed
//!   (`FieldCasters::turn`), a terrain tile edited or an eye moved far enough for a page its patches read to leave
//!   (`TerrainHold`) draw the refit whole. A new cell takes free ranges and doesn't turn the field, but a cell whose
//!   casting plants change still forgets the kept maps, as under split (the renderer's `forget_maps`), which spoils
//!   the refit in flight and draws it whole too. A field over its tier's cap in the new fit draws all its chunks in the
//!   first half. Where what casts into the new fit changed between the halves, the second half's map is left stale and
//!   drawn again on its next turn. [`ShadowStats::refit_masks`] says which cascades draw which half, so the sandbox
//!   counts each half's triangles.
//! - **Casters culled to the receivers in view** (M6 S1g, [`ShadowSettings::caster_cull`], [`CasterCulling`]; `View` on
//!   every tier). A caster's sphere meeting a cascade's fit, the square around the sphere of its slice of the view,
//!   puts it in the cascade, though much of that square holds no receiver the frame shades: behind the eye, past the
//!   view's sides, and wherever the light looks across the view. A receiver reads only around itself (its lookup moves
//!   off its surface by at most three texels, and the tent's taps read within four of that and one to spare), and
//!   every receiver the main view shades lies in its frustum, within the shadows' reach for any read at all. So each
//!   cascade drawn fresh draws only the casters whose discs in light space, grown by `region::READ_TEXELS` of its
//!   texels, meet the frustum to the reach seen along the light, or a disc of the other readers: every character
//!   whole (the planar reflection mirrors one whatever of it the frame shows) and each head the face pass samples
//!   around (the `region` module). Every texel a receiver reads is then written as the fit's cull writes it, and the
//!   visibility it reads is the same to the bit; the texels no receiver reads may differ. The foliage field's chunks
//!   and terrain's patches are culled into those cascades by the same test (a terrain node by its box's sphere). The
//!   field lists every chunk its fit holds and ranks and counts them under its cap as the fit's listing does, drawing
//!   only those that meet the region, so a cascade over the cap draws the fit's draws less what no receiver reads.
//!   Held cascades cull by their fits as before, so a held refit's halves (S1b, S1f) are untouched.
//!   - **Kept maps.** A fresh map culled this way is judged by what its fit holds: the instances' records
//!     (`SlotCaster::fitted`) and the field's hold every caster the fit lists, culled or not, so it goes stale
//!     wherever the fit's own map would. It goes stale too where the frame's region doesn't lie within the one it was
//!     culled to (with `region::KEEP_SLACK` the culling grew by). Drawn again for that alone, where the fit's cull
//!     keeps its map (replayed), it chooses its casters from the eye its map's were chosen from: the field ranks its
//!     chunks under the cap from it, and terrain's patches are chosen and morph from it, through uniforms of that eye
//!     (`TerrainDraw::draw_cast`), so it draws what the fit's kept map holds wherever a receiver reads. A chunk of the
//!     field changing its level on a replayed frame leaves the cascade stale as it leaves the fit's kept map, and a
//!     replayed frame that is lost keeps its fits and owes the next a replay (`plan::ShadowPlan::not_drawn`).
//!   - **Grass's trail** moves the plants its bodies and blasts push, while they push it and while it refills, and is
//!     tracked as the wind is: wherever it moves a casting plant at all (its bend, its flatten or its cut not at rest,
//!     this frame or as the last frame that ran left it: `GrassTrail::stirred`), the fresh cascades are drawn again
//!     in both culls, so neither keeps nor replays a map under it (the field's `FieldCasters::trailed`, an entity's
//!     foliage by its root, `plan::CasterCull::trail`). The trail's frame is prepared before the plan, so it is this
//!     frame's. A chunk's listing box, which the trail grows, differs only where the trail bends, which it stirs, so
//!     the field's kept records stay as the fit's. An entity's foliage rooted in the stirred ground grows its sphere
//!     by as far as the push may carry it (`grass_trail::trail_margin`), in both culls and the main view's, so a
//!     cascade culled to the view draws a pushed plant wherever its shadow reaches a receiver. Before, the fit's own
//!     kept maps went stale under a moving trail. The cost: with a still eye in still air, a body standing or moving
//!     within a casting chunk's 16 m square of roots keeps every fresh cascade drawn every frame, and a dash's or a
//!     landing's cut keeps them drawn for about 20 s while it regrows; the counted walks' eyes move nearly every
//!     frame, which draws the fresh cascades anyway, so their counts can't show it.
//!   - **Left out of that claim:** what the fit's kept map holds of a state the plan doesn't track, which a replay
//!     draws as it is now. A map kept from the frame the wind stops holds its last sway, where a replay after it
//!     draws the plants at rest, the truth, and they can't sway back without the wind, which draws both again.
//!     Terrain's hold (`TerrainHold`) can't lapse while a fresh map is kept: an edit forgets the kept maps
//!     (`Renderer::edit_terrain`), and its page margin is metres where a fresh fit stands only while the eye moves
//!     under a texel. Spot tiles cull by their fits, so they are drawn alike under both culls, but a kept tile tracks
//!     only the wind: under either cull it can hold the trail's push as it was when the tile was drawn, the field's
//!     plants' and an entity's.
//!   - Off for a frame with an inset (its instances read the maps far from the view), with a scale view's cull pose
//!     (the cascades fit to it while the passes draw from the camera), with a camera off its axis or not in
//!     perspective, or where receivers classify (S3's bounds read squares past the tent).
//! - **Casters** are the depth-writing surfaces of environment instances (opaque and
//!   alpha-tested, drawn solid but for the anime character family's, below; transparent ones cast
//!   nothing, as in the prepasses), culled per
//!   cascade by their bounding spheres, a skinned or morphed environment instance's posed ones
//!   (M5 D3: around its pending pose and its last drawn one). Outline hulls cast nothing.
//!   Casters are drawn two-sided, so single-sided walls cast, with a slope-scaled depth bias
//!   (`CASTER_BIAS`).
//! - **Masked casters** (M5 L12): the alpha-tested anime character variants cast through a
//!   pipeline of their own (`prepass.wgsl`'s, built with the format's first of them while shadows
//!   are on) that cuts them as the main pass does, into the cascades and the character atlas alike:
//!   a hair card casts its cutout rather than its quad, a dissolving character's cut part casts
//!   nothing, and a see-through region casts its share through the dither, which holds still in a
//!   shadow view and which the receivers' tent filters into a lighter shadow. The proximity fade
//!   leaves a shadow whole, and a character faded or dissolved all the way casts nothing (the
//!   `characters` module's groups). It costs a texture read in the depth pass only for those
//!   variants: opaque casters keep the shared pipelines, with no fragment stage. A fading or
//!   dissolving character's opaque draws, which the draw list moves to those variants, go through
//!   it too, and so keep the dissolve's cut.
//! - **Foliage** (M1 W6) casts through casters of its own (the [`foliage`](crate::foliage)
//!   module's, built with its surfaces): displaced by the wind as the main pass draws it, so
//!   shadows sway with the leaves, and its alpha-tested cards cut out by their base color's
//!   alpha, so a canopy casts its leaves' shapes rather than its cards'. Its leaf cards are
//!   world-space geometry, cast as they stand. Culling pads a foliage instance's sphere by as far
//!   as the frame's wind can carry its vertices (its materials' reach × the wind's strength × its
//!   strongest gust), so a leaf swaying past its cooked bounds stays in the cascade it shades.
//!   **Decision: cached cascades stay cached with foliage in them.** Drawing in turns, their
//!   foliage casters redraw on the cascade's turn (every other frame on every tier), so foliage's
//!   shadows there lag the leaves by up to a frame and move at half the frame rate. The visible
//!   effect is small: at the sample tree's breeze, a frame moves a branch tip at most 1.6 cm and a
//!   leaf at full flutter 3.4 cm (4 and 9 cm at 2.5 times the breeze), against the cached
//!   cascades' texels of about 2.7 and 9.4 cm on Desktop-High at the sandbox's 43° lens, under a
//!   tent of five of them, on plants 15 m and more away. In a gale the far dapple steps at half
//!   rate. Redrawing both cached cascades every frame would bring back all the caster work caching
//!   saves (a fourth cascade a frame on Desktop-High), which far foliage's shadows don't earn.
//!   Kept (M5 D8), the same rule holds in every mode: the wind doesn't leave a cached cascade
//!   stale, so a foliage shadow in one rests as last drawn until its fit moves or something else in
//!   it changes, while the fresh cascades a windy plant is in are drawn every frame, as in turns.
//! - **Billboards and impostors** (M2) face the light in the shadow passes without code of their
//!   own: their vertex shaders orient cards by the view's axes (`ViewUniforms::view_from_world`),
//!   never by the main camera, and each shadow view carries the light's axes.
//!
//! # Receiving
//!
//! `frame.wgsl` holds the receivers' functions, which every shader that shades by the key light
//! calls: `shadow_visibility()` for environment surfaces, `cascade_visibility()` for characters, and
//! `cascade_visibility_once()` for outline hulls' lines (M6 P2), the cascades alone in one compare
//! read, so a shipping line takes no character's map and no capsule.
//!
//! - **Selection:** a point takes the first cascade whose square holds it with room for the
//!   filter, so cached cascades (drawn from where the camera was) are selected by what they
//!   really cover; in a cascade's outer tenth it blends into the next. Shadows fade out over the
//!   last tenth of the distance.
//! - **Bias:** the point moves off the surface along its normal by half a texel, plus half the
//!   filter's width where the light grazes it (`sin θ`), so a lit plane never shadows itself
//!   under the filter. Casters carry a slope-scaled raster bias. Together they hold peter-panning
//!   to a few texels (the GPU tests hold both).
//! - **Filter: a tent PCF** (Castaño 2013): 5 × 5 texels in 9 bilinear compare taps on desktop,
//!   3 × 3 in 4 on phones ([`ShadowFilter`]). It is a smooth field with no noise, the same in
//!   every frame and stable under temporal AA; the receivers threshold it (the anime character
//!   shader's light split, W4's terminator), which turns it into a clean edge along a smooth
//!   contour through the texels rather than a staircase. A rotated Poisson disc was rejected: it
//!   needs temporal AA to hide its noise, which phones don't run.
//! - **Tint:** shadows are colored, never black. The visibility enters each receiver's split as
//!   occlusion, so a shadowed point takes the shadow side's tones: the environment shader's
//!   terminator keeps W1's [`FramePacket::shadow_tint`](crate::FramePacket::shadow_tint) of the
//!   key light there (W4), and anime character surfaces go into their authored shade tones (C1).
//!
//! # Characters' own shadows
//!
//! - **Desktop** (`character_shadow`): the characters nearest the camera, at most
//!   [`MAX_CHARACTER_MAPS`], each draw a map of their own: an orthographic frustum from the same
//!   quantized key light around the character's body and its instances' bounds, padded and
//!   texel-snapped, `character_resolution` texels across, a tile of one atlas drawn in one pass.
//!   It reaches 40 m past the character away from the light, fading over the last quarter, and
//!   gives crisp contact shadows under the feet.
//! - **Phones,** and characters past the desktop's maps: the body's capsule casts a soft shadow
//!   analytically (the closest approach of the light's ray from the receiver to the capsule's
//!   axis, against a radius that softens with distance). No map, no pass. At most
//!   [`MAX_CAPSULES`] (64) with capsules by cluster on, the default, and 16 with them off
//!   (`RenderSettings::capsule_bins`, M5 L18): each frame the CPU marks which capsules can reach
//!   each light cluster (`lights::capsule_bins`), and an environment or foliage pixel multiplies
//!   only its cluster's, in index order, which with 16 or fewer is the plain loop's every byte
//!   (outline pixels did too until M6 P2; a shipping line now takes no capsule, and only the dev
//!   arm `HullShadow::Both` reads them). A crowd's ambient characters ([`ShadowRole::Ambient`](crate::ShadowRole)) cast
//!   their capsules on desktop too, leaving the maps to the named ones.
//!
//! # Characters shadowing each other (M5 L12)
//!
//! A named character receives the own shadows of up to [`ShadowSettings::others`] other characters
//! (4 on Desktop-High, 2 on the other tiers; at most [`MAX_OTHERS`]): their tiles of the atlas
//! where they draw one, their capsules otherwise, which on phones is always. No pass, map or
//! binding is added: the receiver samples the tiles and capsules every frame already has.
//!
//! - **Who:** the planner chooses for each named character within the shadow distance, after the
//!   maps and capsules are given out (`plan::ShadowPlan::receive`). A caster is every other
//!   character casting a map or a capsule whose shadow can fall on the receiver: in light space
//!   their spheres' discs overlap, the caster isn't wholly behind the receiver and the receiver
//!   isn't wholly past the caster's reach (40 m for a map, 8 m for a capsule). Each candidate's
//!   weight grows from 0 to 1 over a quarter metre past each of those edges, where its shadow
//!   can't yet touch the receiver, so its fading never shows.
//! - **The pick, and why it never pops:** candidates rank by their distance from the receiver
//!   along the light, a weight below 1 pushing them far back, and the nearest take the slots. The
//!   last one chosen yields its weight to the first left out as their ranks come within half a
//!   metre, so two casters trade a slot only at weight 0, and a caster entering or leaving the set
//!   fades. Nothing is kept between frames: the weights follow the characters' positions
//!   continuously, frame after frame (a CPU test walks casters across every edge and holds each
//!   weight's step). A character changing between a map and its capsule (the ninth nearest the
//!   camera on desktop) still switches shadows at once, as the environment sees it do.
//! - **Maps, then capsules (M6 P1):** of a receiver's slots, at most
//!   [`ShadowSettings::received_maps`] read a caster's map (2 on both desktop tiers); a caster
//!   that draws one but ranks past them is read by its body's capsule instead, about 40
//!   operations and no texture read against the map's nine taps: another character's shadow is
//!   a soft darkening the two-tone split already blurs. The last caster read by its map and the
//!   first read by its capsule each fade against the cap's edge, the other side's rank taken over
//!   every caster ranked, their weights falling to 0 as their ranks come within a quarter metre,
//!   so the two trade forms at weight 0 and none pops; as at the slots' end, two casters as far
//!   along the light as each other there both read faint until one draws ahead.
//!   A caster read by its capsule that draws a map has no capsule casting onto the world, so the
//!   planner packs one for each map in a tail past the casting ones (`ShadowUniforms::capsules`
//!   at `MAX_CAPSULES + map`, [`CAPSULE_ENTRIES`] in all), which only received slots read: the
//!   world's loops stop at `counts.z` and the capsule bins are built from those. Its index never
//!   depends on how many capsules cast, so a full list (the district fight's 64) changes nothing.
//! - **Where it's read:** each character's entry carries its slots (`GpuReceived`: a caster index
//!   and a weight each, 32 bytes, in R4's `CharacterShadow` after the face pass's visibility, so
//!   `drive` stays last), which the `characters` module takes from the plan before it uploads
//!   them. The anime character shader multiplies the cascades' visibility by each slot's map or
//!   capsule lookup (the environment's own `character_map_lookup` and `capsule_lookup`, the same
//!   tent and bias), taken by its weight; a character with no slot taken reads exactly 1, so one
//!   alone draws as before.
//! - **How it looks:** the visibility goes into the light split as occlusion, as the cascades' does,
//!   so another character's shadow lands in the receiver's authored shadow tones and shade hue: no
//!   grey multiply. Its tiles are the caster's own, which never hold the receiver, so there's no
//!   acne, and they're texel-snapped under the quantized light, so their edges hold still as either
//!   character or the camera moves. Faces and eyes take it per pixel, multiplied into the face
//!   pass's environment shadow: the light split then takes the darker of the face map's shadow and
//!   the cast one, and always-lit eyes and brows go into it with the face.
//! - **Crowds:** an ambient character ([`ShadowRole::Ambient`](crate::ShadowRole)) receives none and
//!   casts only its capsule, so dozens of them cost the named ones a few capsule slots and each
//!   other nothing.
//!
//! # Spot lights' shadows (M5 L16)
//!
//! A spot light whose author flagged it (`LightKind::Spot::shadow`) casts, on a tier with
//! [`ShadowSettings::spots`] (Desktop-High 4, Desktop-Low 2, phones none). The `spots` module plans
//! them: which flagged spots cast (those whose cone reaches the view, nearest first, a cone just
//! outside it ranked further by how far the camera would turn to see it, the last one fading out
//! before it gives its tile up; none wider than 120°), the perspective each tile looks through, and
//! the cache.
//!
//! - **Where:** one more layer of the cascades' array, the spot layer, 2 × 2 tiles of half a
//!   cascade's resolution. Not the character atlas: its pass clears it whole every frame a character
//!   draws a map, and a spot tile is meant to outlive frames. Nothing that walks the cascades sees
//!   the layer: the cascades are `cascades` layers from 0, the cache, the plan's fits, the debug
//!   views and the `cascade N` counts are indexed by cascade, and the spot views have their own
//!   `Walk::Spot` lists, views (after the character maps') and counter (`Counted::Spots`).
//! - **Cached:** a tile is drawn again only when its spot was just given it or moved, when what
//!   casts into it changed (a signature of its casters' slots, meshes, levels and transforms), when
//!   something in it moves by itself (characters, skinned instances, foliage in the wind) or a
//!   texture a caster in it reads as it casts changed, as for the cascades (M5 Z3a), or when a mesh
//!   or material was replaced or shaders rebuilt (`Shadows::forget_spots`). The spot pass
//!   (`spot shadows`) clears the layer when every tile a spot holds is drawn, else loads it and
//!   clears each tile it draws with a tiny pipeline of its own (`vs_clear_tile`). A lost frame
//!   forgets the tiles it drew.
//! - **Casters:** everything a cascade would take inside the tile's view, at the level its texel
//!   asks for there, with the shared casters' bias; characters and their masked parts too, one that
//!   chooses its level by error (M5 D5) at its tile's as at its map's, so skinning skins no more of it
//!   for a lamp (M5 Z3g), one kept whole at level 0. Then the foliage field's plants (M6 G2d) that cast
//!   inside the tile's view, at the level they cast at in the cascades: the field signs them before the
//!   plan (`FieldCasters::spots`), which folds that into the tile's signature, and lists their
//!   draws after its own cull (the `foliage_field` module).
//! - **Receivers:** the local lights' loops (environment, anime character, foliage): a light's
//!   record names its tile (`GpuLight::cone`'s z), and `spot_visibility` in `frame.wgsl` takes the
//!   cascades' tent and bias at the tile's texel, its center kept inside the tile so the filter never
//!   reads a neighbour, into that light's terminator or split. All behind `SPOT_SHADOWS`, a pipeline
//!   constant on only where the tier casts spots.
//!
//! # The storm deck's shadow (M6 V12)
//!
//! Under a storm the ground darkens in great soft patches under the deck's thick parts, drifting with it
//! (the `clouds` module has the design): a factor on the key light's visibility in `cascade_visibility` and
//! `cascade_visibility_once`, so every receiver takes it, past the cascades' reach too. Its numbers ride in
//! `ShadowUniforms::clouds`, which the face pass binds as the receivers do; [`ShadowSettings::clouds`] says
//! which tiers take it, and the `CLOUD_SHADOWS` constant is on there from the first load that may storm.
//!
//! # Classified receiving (M6 S3)
//!
//! Every receiver filters its cascade lookup through the tent (`cascade_lookup` in `frame.wgsl`), though
//! the look thresholds the result into a hard two-tone edge, so all but a band a few texels wide reads
//! exactly lit or exactly shadowed. Where [`ShadowSettings::classify`] is on, a lookup first reads its
//! cascade's **bounds**, the nearest and farthest caster under its whole footprint, and its taps read the
//! map only where its reference passes some casters' comparison and fails others'. Elsewhere every tap
//! takes the one value they would all have read (1 or 0), and the weights are summed as the tent sums
//! them, so the pixels are the tent's to the bit on Metal, where it was proved (exactness is the compiled
//! code's): a hard 1 wasn't, since a tent of agreeing taps can land an ulp off 1 under Metal's fast math.
//! Exactness is proven on Metal only: on lavapipe the classified path drew 167 pixels of a desktop frame
//! apart from the tent's, by up to 45 codes (line 44's CI), for a cause not yet found (lavapipe's filtered
//! compare, or a footprint or precision gap real GPUs could share). No tier may turn it on until it is
//! shown to match the tent on lavapipe and WARP, or the gap is found.
//!
//! - **The bounds** are a further layer of the cascades' array (the bounds layer, after the spot layer),
//!   so receivers read them through the binding they already have, by `textureLoad`, and no binding is
//!   added: the environment's group 0 keeps its free texture slot. Per cascade, a column of squares of
//!   `BOUND_SQUARE` (8) texels across: its nearest depths in the top half and its farthest below, each
//!   square's taken over it and its next three, since a lookup's footprint (6 × 6 texels for the 5 × 5
//!   tent, 4 × 4 for the 3 × 3, read within 4 texels of its center with one to spare for the filter's
//!   rounding) lies within 2 × 2 squares by design. That is proven on Metal alone: a footprint gap is
//!   among the suspects for lavapipe's unexplained difference (above), so it is unproven there. 18 MiB on
//!   Desktop-High's 2048² cascades ([`ShadowSettings::bounds_bytes`]: the layer's 16 MiB and the squares'
//!   2 MiB scratch).
//! - **Reduced after the cascades a frame draws,** in two passes (`cascade squares`, each cascade drawn
//!   by squares into its column of an `Rg32Float` scratch target, then `cascade bounds`, each one's
//!   column of the bounds layer through `frag_depth`), so a cached or held cascade keeps the bounds it
//!   was drawn with, and a lost frame's cascades, drawn again with the next, are reduced again with them.
//!   Two passes whatever the cascades drawn, each one render pass, so Apple's GPUs time them; they're in
//!   [`PASSES`], the shadows' GPU time. [`ShadowStats::cascade_bounds`] counts the cascades reduced.
//! - **Off on every tier** until its probe (`shadow-receiving`, `bench/probes.ron`) reads: off, the
//!   lookup compiles as it was, the array has no bounds layer and nothing is built or drawn for it.
//!   The face pass keeps the tent; the character maps and spot tiles aren't classified.
//!
//! # Passes and bindings
//!
//! Side-effect passes before the main pass, since the maps are persistent textures outside the
//! frame graph (as the sky cube is): `shadow cascade 0`… for each cascade drawn this frame,
//! `character shadows` (the atlas, when a character draws a map) and `face shadows` (compute,
//! when a face or an eye draws) and `spot shadows` (the spot layer's tiles drawn this frame, M5
//! L16). Their GPU time is the shadow row of the stats overlay and of the bench ([`PASSES`]). Receivers read group 0: the
//! `ShadowUniforms` at binding 4 (light space, every cascade's and map's area and depth transform,
//! the capsules), the cascades at 5, the atlas at 6 and a comparison sampler at 7; no
//! storage buffer is added. The caster pipelines bind the view group (each map's view at its own
//! dynamic offset in the view buffer) and the anime character family's scene group (its
//! instances, as the prepasses do), and leave group 0 out, since it holds the maps they draw
//! into. Foliage's casters bind foliage's scene group instead (its instances, its material blocks
//! and the wind) and each draw's group 3, for the alpha test.
//!
//! With shadows off ([`RenderSettings::shadows`](crate::RenderSettings::shadows) `None`) the maps
//! are 1 × 1, no pass runs, and the shaders' `SHADOWS` constant is false, so they compile to what
//! they were without shadows.
//!
//! # Later milestones
//!
//! - **Alpha-tested casters cut out** for the environment family, as foliage's and the anime
//!   character family's do (W6, M5 L12).
//! - **Skinned environment instances culled per cascade** by their posed bounds (the `bounds`
//!   module's, which only the character maps, outlines and light lists read so far).
//! - **A static far term:** NTE's camera-anchored tiled cache or a baked shadow per time-of-day
//!   phase past the cascades (research notes, world lighting §4), and the cascades' distance and
//!   splits per zone.
//! - **Cheaper receivers:** receiving costs about 0.65 ms of the main pass in the courtyard at
//!   1080p on an M5 (spec §5.12's cost note), more than the passes. A smaller tent in the far
//!   cascades, whose texels are already wide, or a desktop shadow mask: a full-resolution pass
//!   with penumbra classification and screen-space contact shadows.
//! - **Clearing only the atlas tiles drawn:** the whole character atlas clears every frame a
//!   character draws a map (4096 × 2048 on Desktop-High, about 80 µs on an M5).
//! - **The card clouds' shadows** from their coverage (W2; the storm deck's cast since M6 V12), and point
//!   lights' shadows (spot lights cast since M5 L16).
//! - **GPU culling** of casters with the main view's (spec §5.12, "Culling"; the CPU's cull to the receivers in view
//!   since M6 S1g); then a cascade's casters can be drawn only where the camera's motion uncovered new ground (NTE's
//!   tiles). A held cascade culled to its receivers too, and a cascade's region cut by the earlier cascades' inner
//!   squares, which the receivers there never read past.
//! - **A shadows cvar** (`r.shadows`) for the overlay: a change makes a new renderer, as `r.tier`
//!   does.

pub(crate) mod clouds;
pub(crate) mod fit;
pub(crate) mod plan;
pub(crate) mod region;
pub(crate) mod spots;

use std::num::NonZeroU64;

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use sapphire_assets::mesh::PositionFormat;
use sapphire_rhi::wgpu;
use serde::{Deserialize, Serialize};

use crate::buffer;
use crate::characters::{CharacterTable, GpuCharacter, GpuReceived};
use crate::counts::{Counted, PassCounters};
use crate::draw::{CasterTests, DrawSet, MeshDraws, Walk};
use crate::foliage_field::{FieldView, FoliageField};
use crate::gpu_types::ViewUniforms;
use crate::graph::FrameGraph;
use crate::measure::ShadowSwitches;
use crate::mesh_pool::MeshRecord;
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::pipelines::{
    Coverage, DEPTH_FORMAT, Layouts, MeshPass, MeshPipelines, Part, Pipelines, Shading, SurfaceVariant,
    format_index,
};
use crate::renderer::pass_weight;
use crate::scene::{DrawList, InstanceSlots};
use crate::shader_builds::Step;
use crate::shaders::{self, Program, ShaderSources};
use crate::shadows::plan::{KeptCaster, SlotCaster};
use crate::{FramePacket, RenderError};
pub(crate) use plan::{BalancedHalves, TerrainHold};
use plan::{RefitHalf, ShadowPlan, WindMargin};

pub use clouds::DeckShadow;

/// The most cascades a tier may have (spec §5.12: 4 on desktop, 2 on phones).
pub const MAX_CASCADES: usize = 4;
/// The most characters that draw a shadow map of their own in a frame, nearest the camera
/// first: the tiles of the desktop's character atlas.
pub const MAX_CHARACTER_MAPS: usize = 8;
/// The most characters that cast a capsule shadow in a frame, nearest the camera first, with
/// capsule bins on (M5 L18); 16 with them off
/// ([`UNBINNED_CAPSULES`](crate::lights::capsule_bins::UNBINNED_CAPSULES)).
pub const MAX_CAPSULES: usize = crate::lights::capsule_bins::BINNED_CAPSULES;
/// The entries of `ShadowUniforms::capsules` (WGSL `SHADOW_CAPSULE_ENTRIES`): the [`MAX_CAPSULES`]
/// that cast, then a tail of one for each character map (M6 P1), which only a receiver's slots read,
/// for a map caster read past [`ShadowSettings::received_maps`].
pub const CAPSULE_ENTRIES: usize = MAX_CAPSULES + MAX_CHARACTER_MAPS;
/// The most other characters' shadows a character receives (M5 L12): the slots of its entry's
/// `received` ([`ShadowSettings::others`] per tier).
pub const MAX_OTHERS: usize = 4;
/// The most spot lights that cast shadows in a frame (M5 L16), nearest the camera first: the tiles
/// of the spot layer ([`ShadowSettings::spots`] per tier).
pub const MAX_SPOT_SHADOWS: usize = 4;

/// The spot layer's tiles across and down.
const SPOT_COLUMNS: u32 = 2;
/// The first spot tile's view among the shadow views: after every cascade's and character map's.
const SPOT_VIEW: usize = MAX_CASCADES + MAX_CHARACTER_MAPS;

/// The character atlas's tiles across and down.
const ATLAS_COLUMNS: u32 = 4;
const ATLAS_ROWS: u32 = MAX_CHARACTER_MAPS as u32 / ATLAS_COLUMNS;

/// The frame graph passes shadows add: what the overlay and the bench sum for their GPU time
/// against spec §3.3's budget (2 ms with 4 cascades on desktop, 3 ms with 2 on phones).
pub const PASSES: [&str; MAX_CASCADES + 5] = [
    CASCADE_PASSES[0],
    CASCADE_PASSES[1],
    CASCADE_PASSES[2],
    CASCADE_PASSES[3],
    CHARACTER_PASS,
    FACE_PASS,
    SPOT_PASS,
    SQUARES_PASS,
    BOUNDS_PASS,
];
const CASCADE_PASSES: [&str; MAX_CASCADES] =
    ["shadow cascade 0", "shadow cascade 1", "shadow cascade 2", "shadow cascade 3"];
const CHARACTER_PASS: &str = "character shadows";
const FACE_PASS: &str = "face shadows";
const SPOT_PASS: &str = "spot shadows";
/// The cascades' bounds (M6 S3), where receivers classify: each cascade drawn this frame by squares,
/// then into the bounds layer.
const SQUARES_PASS: &str = "cascade squares";
const BOUNDS_PASS: &str = "cascade bounds";

/// Texels a square of the cascades' bounds spans across (M6 S3; WGSL `SHADOW_BOUND_SQUARE`): a
/// lookup's footprint, 8 texels across on either filter with a texel to spare each side, lies within 2 × 2
/// of them by design, so the bounds hold per square the extremes over it and its next three. Proven on
/// Metal only: a footprint gap is among the suspects for lavapipe's unexplained difference.
pub(crate) const BOUND_SQUARE: u32 = 8;
/// The squares' scratch target's format: each square's nearest and farthest depth.
const SQUARES_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Float;
/// Bytes a texel of the maps' [`DEPTH_FORMAT`] and of [`SQUARES_FORMAT`], as the memory row counts them (M6 S1c).
const DEPTH_TEXEL: u64 = 4;
const SQUARE_TEXEL: u64 = 8;

/// Threads per workgroup of the face pass (`FACE_SHADOW_WORKGROUP` in `shadows.wgsl`).
pub(crate) const FACE_WORKGROUP: u32 = 64;

/// Every caster's raster bias. Reverse-Z: casters move away from the light, more on slopes.
pub(crate) const CASTER_BIAS: wgpu::DepthBiasState =
    wgpu::DepthBiasState { constant: -2, slope_scale: -1.5, clamp: 0.0 };

/// The receivers' pipeline constants ([`ShadowSettings::constants`]), which every surface, outline,
/// the water and terrain take.
pub(crate) type ReceiverConstants = Vec<(&'static str, f64)>;

/// The pipeline-overridable constants of the receivers (`frame.wgsl`).
pub(crate) mod override_constant {
    /// Shadows are on: receivers sample the maps.
    pub const SHADOWS: &str = "SHADOWS";
    /// The tent filter's width in texels, 3 or 5.
    pub const TENT: &str = "SHADOW_TENT";
    /// Characters may draw maps of their own ([`ShadowSettings::character_shadow`](super::ShadowSettings::character_shadow)):
    /// on unless given, and given off where they never do.
    pub const CHARACTER_MAPS: &str = "CHARACTER_SHADOW_MAPS";
    /// Spot lights may cast shadows (M5 L16): the local lights' loops read their tiles.
    pub const SPOTS: &str = "SPOT_SHADOWS";
    /// Every receiver takes the storm deck's shadow (M6 V12, the `clouds` module).
    pub const CLOUDS: &str = "CLOUD_SHADOWS";
    /// The receivers read the deck's body from the window baked about the camera (M6 Y4b,
    /// [`DeckShadow::Baked`](super::DeckShadow::Baked)).
    pub const DECK_MAP: &str = "CLOUD_DECK_MAP";
    /// The receivers read the deck's lattice values from their table (M6 Y4c,
    /// [`DeckShadow::Table`](super::DeckShadow::Table)).
    pub const DECK_TABLE: &str = "CLOUD_DECK_TABLE";
    /// Lookups classify against their cascade's bounds before filtering (M6 S3).
    pub const CLASSIFY: &str = "SHADOW_CLASSIFY";
}

/// The shadows of a quality tier (`tiers.ron`, [`QualityTier`](crate::quality::QualityTier)):
/// spec §5.12's "shadow cascades and resolution" and "character shadow on or off". All are
/// Proposals until M2 measures them (spec §3). The renderer is created with them
/// ([`RenderSettings::shadows`](crate::RenderSettings::shadows)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub struct ShadowSettings {
    /// Cascades, 1..=[`MAX_CASCADES`]: 4 on desktop, 2 on phones (spec §3.3).
    pub cascades: u32,
    /// Each cascade's map size in texels, a power of two in 256..=8192.
    pub resolution: u32,
    /// How far from the camera the cascades reach, in meters (1..=2000); shadows fade out over
    /// the last tenth. A table without it reads 120.
    #[serde(default = "ShadowSettings::default_distance")]
    pub distance: u32,
    /// The farthest cascades that are cached: drawn in turns, one a frame (every other frame
    /// when there is one), fewer than `cascades`. A table without it caches none.
    #[serde(default)]
    pub cached_cascades: u32,
    /// Characters near the camera draw shadow maps of their own (desktop); otherwise every
    /// character casts its capsule (phones).
    pub character_shadow: bool,
    /// Each character map's size in texels, a power of two in 128..=4096. A table without it
    /// reads 1024.
    #[serde(default = "ShadowSettings::default_character_resolution")]
    pub character_resolution: u32,
    /// How receivers filter the maps. A table without it reads the desktop's.
    #[serde(default)]
    pub filter: ShadowFilter,
    /// The most other characters' shadows a named character receives (M5 L12), 0..=[`MAX_OTHERS`]:
    /// their maps where they draw one, else their capsules, those that can fall on it nearest
    /// along the light first. 0 receives none: characters take the cascades alone, as before. A
    /// table without it receives none.
    #[serde(default)]
    pub others: u32,
    /// The most of those `others` slots that read a caster's map (M6 P1), 0..=[`MAX_OTHERS`]: the
    /// casters past them, nearest along the light first, are read by their capsules even where
    /// they draw a map (the module docs' "Maps, then capsules"). 2 on both desktop tiers; the
    /// phones draw no maps, so theirs is 0. A table without it reads [`MAX_OTHERS`]: every slot a
    /// map where the caster draws one, as before.
    #[serde(default = "ShadowSettings::default_received_maps")]
    pub received_maps: u32,
    /// The most spot lights that cast shadows (M5 L16), 0..=[`MAX_SPOT_SHADOWS`]: flagged spots
    /// nearest the view, each a cached tile of the spot layer, `resolution / 2` texels across. 0
    /// casts none and builds nothing for them. A table without it casts none.
    #[serde(default)]
    pub spots: u32,
    /// How the cascades are kept from frame to frame (M5 D8): drawn in turns as before, kept
    /// while nothing in them changed, or held under their fit as well. A table without it draws
    /// in turns.
    #[serde(default)]
    pub cache: CascadeCache,
    /// How long the shadows hold a step of the quantized key light before taking the next (M6 S1).
    /// A table without it latches nothing: every step is taken on its frame.
    #[serde(default)]
    pub light_latch: LightLatch,
    /// Every receiver takes the storm deck's shadow (M6 V12, the `clouds` module): Desktop-High,
    /// Desktop-Low and Mobile-High, from the first load that may storm (or the first frame with a deck).
    /// Off, the receivers compile as they were without it. A table without it casts none.
    #[serde(default)]
    pub clouds: bool,
    /// How the receivers read the deck's body under `clouds` (M6 Y4b, the `clouds` module's "Baked" and "Table"):
    /// hashed per pixel, from its lattice's table (M6 Y4c, every casting tier's: the hash bit for bit), or from its
    /// window baked about the camera. A table without it hashes.
    #[serde(default)]
    pub deck: DeckShadow,
    /// Receivers classify each cascade lookup before filtering it (M6 S3; the module docs' "Classified
    /// receiving"): its taps read the map only where the casters under its footprint part around
    /// it, and every pixel is the tent's. It costs a bounds layer in the cascades'
    /// array and two small passes after the cascades a frame draws. A table without it doesn't.
    #[serde(default)]
    pub classify: bool,
    /// How a held cascade takes a new fit (M6 S1b, [`CascadeRefit`]): drawn whole on its frame, or over two
    /// frames into a second map while receivers read the old one. Only where the cache holds
    /// ([`CascadeCache::Held`]). A table without it draws whole.
    #[serde(default)]
    pub refit: CascadeRefit,
    /// What the cascades drawn fresh cull their casters to (M6 S1g, [`CasterCulling`]): their fits alone, or the
    /// receivers the view can see. A table without it culls by the fits.
    #[serde(default)]
    pub caster_cull: CasterCulling,
}

/// What the cascades drawn fresh cull their casters to (M6 S1g; the module docs' "Casters culled to the receivers in
/// view"). Held cascades cull by their fits either way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum CasterCulling {
    /// A caster whose sphere meets the cascade's fit, the square around the sphere of its slice of the view, as
    /// before.
    #[default]
    Fit,
    /// Of those, a caster whose disc in light space, grown by how far a lookup reads past its receiver, meets what
    /// the frame's receivers see of the cascade: the main view's frustum to the shadows' reach, and the characters
    /// and their head probes. The field's cap ranks and counts as `Fit`'s, and a kept map is stale wherever `Fit`'s
    /// is and drawn again from its own eye where the region leaves it, so every texel a receiver reads is written as
    /// `Fit` writes it, but for the states the module docs name ("Left out of that claim"). Off for a frame with an
    /// inset, a scale view's cull pose, an off-axis or non-perspective camera or classified receivers.
    View,
}

/// How a held cascade takes a new fit (M6 S1b; the module docs' "Refits over two frames").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum CascadeRefit {
    /// Its whole map drawn again under the new fit on the frame it takes it, as before.
    #[default]
    Whole,
    /// Drawn over two frames into the refit map, a second map of the cascades' size, while receivers
    /// read the old fit and its map; the second frame copies it into the cascade and receivers take the
    /// new fit with it. It costs that map: `resolution`² of 4-byte depth. Desktop-High's until line 78,
    /// the arm `Balanced` is priced against.
    Split,
    /// As `Split`, the halves balanced (M6 S1f; the module docs' "Balanced halves"): the foliage field's casting
    /// chunks and terrain's cast patches split by half their triangles as the instances are, the second half's
    /// drawn as the first half's frame had them (its wind, its patches' levels), so the map is still a whole
    /// draw's, texel for texel, at the first half's frame, but for instances that sway. The same map, and a few
    /// hundred bytes more. Desktop-High's since its timed probes (line 78).
    Balanced,
}

/// How the shadows latch the quantized key light (M6 S1; the module docs' "And latched"): a step
/// taken is held until `frames` frames have passed and the light has stepped again, or at once
/// once the newest step lands `steps` slope steps (`fit::SLOPE_STEP`, 5 mm per meter of a caster's
/// height) from it. Counted in slope steps, not degrees, so a step means the same distance on the
/// ground at noon and at dusk. A cut, the first frame with a view and a frame after none take the
/// newest at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[serde(deny_unknown_fields)]
#[type_path = "sapphire::render"]
pub struct LightLatch {
    /// The fewest frames between two steps the shadows take, 0..=[`LightLatch::MAX_FRAMES`]: 0 or
    /// 1 takes every step on its frame, as before the latch ([`LightLatch::OFF`]). Frames, not
    /// time: at a rung's lower frame rate a step is held longer (a second at 30 frames a second).
    pub frames: u32,
    /// How far the newest step may land from the one held before it is taken at once, in slope
    /// steps, 1..=[`LightLatch::MAX_STEPS`] where `frames` latches: the largest step a shadow takes
    /// while the light moves less than a step a frame. 0 bounds nothing, so latches nothing.
    pub steps: u32,
}

impl LightLatch {
    /// Every step taken on its frame, as before M6 S1.
    pub const OFF: Self = Self { frames: 0, steps: 0 };
    /// The most frames a step is held: two seconds at 60 frames a second.
    pub const MAX_FRAMES: u32 = 120;
    /// The farthest the held step may fall behind, in slope steps: 20 cm per meter of height.
    pub const MAX_STEPS: u32 = 40;
    /// Every shipped tier's bound in slope steps: 40 mm per meter of height, 12 cm at a 3 m post's
    /// tip.
    pub const STEPS: u32 = 8;

    /// Holds a step for more than its own frame: more than one frame, and a bound of a step or more.
    pub fn latches(self) -> bool {
        self.frames > 1 && self.steps >= 1
    }

    /// Whether the shadows take the newest light, `newest`, in place of `held`, `since` frames
    /// after they took it: a step the latch no longer holds.
    pub(crate) fn takes(self, since: u32, held: fit::Slope, newest: fit::Slope) -> bool {
        held != newest && (!self.latches() || since >= self.frames || held.at_least_apart(newest, self.steps))
    }
}

/// How the cascades are kept from frame to frame (M5 D8; the module docs' "Keeping the cascades"):
/// each step keeps what the one before it keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum CascadeCache {
    /// Every fresh cascade every frame and the cached ones in turns, each with all of its casters
    /// (M1 R4).
    #[default]
    Turns,
    /// As in turns, but a cascade whose fit and casters are as it last drew them, nothing in it
    /// having moved, isn't drawn again: the depth it holds is what drawing would write.
    Kept,
    /// Kept, and a cached cascade keeps its fit until the view has moved [`HOLD_SHARE`] of its
    /// width, across the light or along it, rather than taking the view's on each turn.
    Held,
}

/// The share of its width a held cascade's fit may fall behind the view before it takes the
/// view's ([`CascadeCache::Held`]): 32 texels at 2048, a few metres on the farthest cascade, where
/// the shadows are already fading out.
pub const HOLD_SHARE: f32 = 1.0 / 64.0;

impl CascadeCache {
    /// A cascade whose casters are unchanged isn't drawn again.
    pub(crate) fn keeps(self) -> bool {
        self >= Self::Kept
    }

    /// A cached cascade holds its fit.
    pub(crate) fn holds(self) -> bool {
        self >= Self::Held
    }
}

/// How receivers filter a shadow map: a tent over `N × N` texels (Castaño 2013), smooth and
/// noise-free, which their light split thresholds into a clean edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum ShadowFilter {
    /// 3 × 3 texels in 4 bilinear compare taps: phones.
    Tent3,
    /// 5 × 5 texels in 9 taps: desktop.
    #[default]
    Tent5,
}

impl ShadowFilter {
    /// Texels across the tent.
    pub fn texels(self) -> u32 {
        match self {
            Self::Tent3 => 3,
            Self::Tent5 => 5,
        }
    }
}

impl Default for ShadowSettings {
    /// Desktop-High's.
    fn default() -> Self {
        Self {
            cascades: 4,
            resolution: 2048,
            distance: Self::default_distance(),
            cached_cascades: 2,
            character_shadow: true,
            character_resolution: Self::default_character_resolution(),
            filter: ShadowFilter::Tent5,
            others: MAX_OTHERS as u32,
            received_maps: Self::default_received_maps(),
            spots: MAX_SPOT_SHADOWS as u32,
            cache: CascadeCache::Turns,
            light_latch: LightLatch::OFF,
            clouds: false,
            deck: DeckShadow::Hashed,
            classify: false,
            refit: CascadeRefit::Whole,
            caster_cull: CasterCulling::Fit,
        }
    }
}

impl ShadowSettings {
    fn default_distance() -> u32 {
        120
    }

    fn default_character_resolution() -> u32 {
        1024
    }

    fn default_received_maps() -> u32 {
        MAX_OTHERS as u32
    }

    /// Checks every knob is in its range, returning the field and what is wrong.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        if !(1..=MAX_CASCADES as u32).contains(&self.cascades) {
            return Err(("shadows.cascades", "must be within 1..=4"));
        }
        if !(self.resolution.is_power_of_two() && (256..=8192).contains(&self.resolution)) {
            return Err(("shadows.resolution", "must be a power of two in 256..=8192"));
        }
        if !(1..=2000).contains(&self.distance) {
            return Err(("shadows.distance", "must be within 1..=2000 meters"));
        }
        if self.cached_cascades >= self.cascades {
            return Err(("shadows.cached_cascades", "must be fewer than the cascades"));
        }
        let texels = self.character_resolution;
        if !(texels.is_power_of_two() && (128..=4096).contains(&texels)) {
            return Err(("shadows.character_resolution", "must be a power of two in 128..=4096"));
        }
        if self.others > MAX_OTHERS as u32 {
            return Err(("shadows.others", "must be within 0..=4"));
        }
        if self.received_maps > MAX_OTHERS as u32 {
            return Err(("shadows.received_maps", "must be within 0..=4"));
        }
        if self.spots > MAX_SPOT_SHADOWS as u32 {
            return Err(("shadows.spots", "must be within 0..=4"));
        }
        let latch = self.light_latch;
        if latch.frames > LightLatch::MAX_FRAMES {
            return Err(("shadows.light_latch.frames", "must be within 0..=120"));
        }
        if latch.frames > 1 && !(1..=LightLatch::MAX_STEPS).contains(&latch.steps) {
            return Err(("shadows.light_latch.steps", "must be within 1..=40 where it latches"));
        }
        Ok(())
    }

    /// The receivers read the storm deck's body from its window baked about the camera (M6 Y4b): a tier that casts
    /// the deck's shadow and reads it [`DeckShadow::Baked`].
    pub(crate) fn bakes_deck(&self) -> bool {
        self.clouds && self.deck == DeckShadow::Baked
    }

    /// The receivers read the storm deck's lattice values from their table (M6 Y4c): a tier that casts the deck's
    /// shadow and reads it [`DeckShadow::Table`].
    pub(crate) fn reads_deck_table(&self) -> bool {
        self.clouds && self.deck == DeckShadow::Table
    }

    /// The spot lights that cast shadows (M5 L16): [`Self::spots`], at most [`MAX_SPOT_SHADOWS`].
    pub(crate) fn spot_count(&self) -> usize {
        (self.spots as usize).min(MAX_SPOT_SHADOWS)
    }

    /// Layers of the cascades' array: one per cascade, the spot layer where spots cast, and the bounds
    /// layer where receivers classify (M6 S3).
    fn layers(&self) -> u32 {
        self.cascades + u32::from(self.spot_count() > 0) + u32::from(self.classify)
    }

    /// The cascades' array's bounds layer (M6 S3), where receivers classify: its last.
    pub(crate) fn bounds_layer(&self) -> Option<u32> {
        self.classify.then(|| self.cascades + u32::from(self.spot_count() > 0))
    }

    /// Squares of the cascades' bounds across a cascade (M6 S3).
    fn bound_squares(&self) -> u32 {
        self.resolution / BOUND_SQUARE
    }

    /// The bytes the classified receiver adds (M6 S3): the bounds layer, a cascade's size of 4-byte
    /// depth, and the squares' scratch target, a column of squares for each cascade there can be, of
    /// 8-byte texels. 0 where receivers don't classify.
    pub fn bounds_bytes(&self) -> u64 {
        if !self.classify {
            return 0;
        }
        self.layer_bytes() + self.squares_bytes()
    }

    /// A layer of the cascades' array, or the refit map: `resolution`² texels of 4-byte depth.
    fn layer_bytes(&self) -> u64 {
        u64::from(self.resolution).pow(2) * DEPTH_TEXEL
    }

    /// The squares' scratch target (M6 S3): a column of squares for each cascade there can be, of 8-byte texels,
    /// where receivers classify, else 0.
    fn squares_bytes(&self) -> u64 {
        if !self.classify {
            return 0;
        }
        let squares = u64::from(self.bound_squares());
        MAX_CASCADES as u64 * squares * squares * SQUARE_TEXEL
    }

    /// Held cascades take a new fit over two frames (M6 S1b): [`CascadeRefit::Split`] or
    /// [`CascadeRefit::Balanced`] where the cache holds.
    pub(crate) fn splits_refits(&self) -> bool {
        matches!(self.refit, CascadeRefit::Split | CascadeRefit::Balanced)
            && self.cache.holds()
            && self.cached_cascades > 0
    }

    /// Held cascades split their refits with the halves balanced (M6 S1f, [`CascadeRefit::Balanced`]): the field's
    /// and terrain's casters split too.
    pub(crate) fn balances_refits(&self) -> bool {
        self.refit == CascadeRefit::Balanced && self.splits_refits()
    }

    /// The cascades drawn fresh cull their casters to the receivers in view (M6 S1g, [`CasterCulling::View`]), where
    /// receivers don't classify: the bounds' squares (M6 S3) reach past what a tent reads.
    pub(crate) fn culls_to_view(&self) -> bool {
        self.caster_cull == CasterCulling::View && !self.classify
    }

    /// The bytes the refit map adds (M6 S1b): a cascade's size of 4-byte depth where held cascades split their
    /// refits, else 0. 16 MiB at 2048², 4 MiB at 1024².
    pub fn refit_bytes(&self) -> u64 {
        if self.splits_refits() { self.layer_bytes() } else { 0 }
    }

    /// The bytes every shadow map these settings make holds on the GPU (M6 S1c, the memory ledger's
    /// `shadows_mib`), from the first frame to the renderer's last, as `ShadowTextures::new` makes them:
    /// - the cascades' array: a layer of `resolution`² 4-byte depth for each cascade, the spot layer where spots
    ///   cast (M5 L16) and the bounds layer where receivers classify (M6 S3);
    /// - the character atlas, [`MAX_CHARACTER_MAPS`] tiles of `character_resolution`², or its 1 × 1 stand-in where
    ///   characters cast capsules alone (the phones);
    /// - the bounds' squares' scratch target where receivers classify (with the bounds layer,
    ///   [`Self::bounds_bytes`]);
    /// - the refit map where held cascades split their refits (M6 S1b, [`Self::refit_bytes`]).
    ///
    /// Desktop-High's: 80 MiB of array (four cascades and the spot layer), the atlas's 32 and the refit map's 16,
    /// 128 MiB; Desktop-Low's 20 and 8, 28 MiB; each phone's two cascades' 8 MiB and the stand-in's 4 bytes.
    pub fn map_bytes(&self) -> u64 {
        let (width, height) = self.atlas_size().unwrap_or((1, 1));
        let atlas = u64::from(width) * u64::from(height) * DEPTH_TEXEL;
        self.layer_bytes() * u64::from(self.layers()) + atlas + self.squares_bytes() + self.refit_bytes()
    }

    /// A spot tile's texels across: a quarter of the spot layer, 2 × 2 tiles of a cascade's size.
    pub(crate) fn spot_resolution(&self) -> u32 {
        self.resolution / 2
    }

    /// The character atlas's size in texels, where these settings draw one.
    fn atlas_size(&self) -> Option<(u32, u32)> {
        self.character_shadow.then(|| {
            let tile = self.character_resolution;
            (ATLAS_COLUMNS.saturating_mul(tile), ATLAS_ROWS.saturating_mul(tile))
        })
    }

    /// Checks that the maps these settings make fit textures of at most `limit` texels a side, which
    /// is the device's to say: [`Self::validate`]'s ranges hold on any device, and a device may
    /// hold less. An atlas these settings don't draw asks for nothing.
    pub(crate) fn check_limit(&self, limit: u32) -> Result<(), RenderError> {
        let too_large = |map, width, height| RenderError::ShadowMapTooLarge { map, width, height, limit };
        if self.resolution > limit {
            return Err(too_large("cascades", self.resolution, self.resolution));
        }
        match self.atlas_size() {
            Some((width, height)) if width.max(height) > limit => {
                Err(too_large("character atlas", width, height))
            }
            _ => Ok(()),
        }
    }

    /// The receivers' pipeline constants for these settings (`SHADOWS`, `SHADOW_TENT`,
    /// `SPOT_SHADOWS`, `CLOUD_SHADOWS`, `CHARACTER_SHADOW_MAPS` off where characters draw no maps, and
    /// `SHADOW_CLASSIFY` where they classify), then those of `switches`
    /// that are on (M6 S3), before any load declares a storm deck: a tier that casts no spot's shadow compiles
    /// the local lights' loops as they were before them (M5 L16), one that doesn't classify the lookup as it
    /// was before M6 S3, and every receiver is built as it was before cloud shadows (M6 V12) until a load that
    /// may storm, on a tier that casts them, turns `CLOUD_SHADOWS` on for good ([`Self::casting_clouds`]).
    pub(crate) fn constants(&self, switches: &ShadowSwitches) -> ReceiverConstants {
        self.casting_clouds(false, switches)
    }

    /// [`Self::constants`], with `CLOUD_SHADOWS` on where `clouds` and the tier casts them, and `CLOUD_DECK_MAP` on
    /// where the tier reads the deck baked (M6 Y4b), `CLOUD_DECK_TABLE` where it reads the lattice's table (M6 Y4c;
    /// tier constants, which read nothing until `CLOUD_SHADOWS`).
    pub(crate) fn casting_clouds(&self, clouds: bool, switches: &ShadowSwitches) -> ReceiverConstants {
        let mut constants = vec![
            (override_constant::SHADOWS, 1.0),
            (override_constant::TENT, f64::from(self.filter.texels())),
            (override_constant::SPOTS, if self.spot_count() > 0 { 1.0 } else { 0.0 }),
            (override_constant::CLOUDS, if clouds && self.clouds { 1.0 } else { 0.0 }),
        ];
        if !self.character_shadow {
            constants.push((override_constant::CHARACTER_MAPS, 0.0));
        }
        if self.bakes_deck() {
            constants.push((override_constant::DECK_MAP, 1.0));
        }
        if self.reads_deck_table() {
            constants.push((override_constant::DECK_TABLE, 1.0));
        }
        if self.classify {
            constants.push((override_constant::CLASSIFY, 1.0));
        }
        constants.extend(switches.constants());
        constants
    }
}

/// Shadow counters for the stats overlay and Tracy (rule R9), from the last prepared frame with a
/// view. All zero while shadows are off, but [`Self::bytes`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShadowStats {
    /// The bytes the shadows hold on the GPU (M6 S1c, the memory ledger's `shadows_mib`), whether or not a frame
    /// has a view: every map ([`ShadowSettings::map_bytes`]: the cascades' array with its spot and bounds layers,
    /// the character atlas, the bounds' squares and the refit map) and the receivers' two uniform buffers, the
    /// world's and the insets'. While shadows are off, the 1 × 1 stand-ins and the uniforms.
    pub bytes: u64,
    pub enabled: bool,
    /// The tier's cascades and their resolution.
    pub cascades: u32,
    pub resolution: u32,
    /// Cascades drawn this frame, and those sampled as an earlier frame drew them (cached, or
    /// empty with nothing casting into them).
    pub cascades_drawn: u32,
    pub cascades_cached: u32,
    /// Cascades whose bounds were reduced this frame (M6 S3): each one drawn, where receivers classify.
    pub cascade_bounds: u32,
    /// Characters that drew a map of their own this frame, and those that cast a capsule.
    pub character_maps: u32,
    pub capsules: u32,
    /// Characters casting nothing of their own this frame: past the shadow distance, or past
    /// the maps and capsules there are.
    pub uncast_characters: u32,
    /// Other characters' shadows the characters receive this frame (M5 L12): receiver and caster
    /// pairs, at most [`ShadowSettings::others`] a receiver, those read from the caster's map and
    /// those read from its capsule (M6 P1), at most [`ShadowSettings::received_maps`] a receiver from
    /// maps.
    pub received_from_maps: u32,
    pub received_from_capsules: u32,
    /// Of those, the slots the form trade dims this frame (M6 P1): a map caster near the cap's edge,
    /// on either side of it.
    pub received_traded: u32,
    /// Mesh draws in this frame's shadow passes, every cascade drawn and every character map: the
    /// instances they draw, which runs (M5 D2) draw in fewer calls.
    pub caster_draws: u32,
    /// Environment draws culled from the cascades drawn, one for each cascade they missed.
    pub culled_draws: u32,
    /// Cached cascades drawn this frame under the fit they already had, since something in them
    /// changed after they drew: a caster moved, came, left or changed its level (M5 D8, a cache that
    /// keeps; drawing in turns, those drawn on their turn without a new fit).
    pub cached_redrawn: u32,
    /// Halves of held cascades' refits drawn this frame (M6 S1b, [`ShadowSettings::refit`]): a first into the
    /// refit map, a second into its cascade, at most one of each; a refit drawn whole counts none.
    pub refit_halves: u32,
    /// Refits drawn over two frames since the renderer was created (M6 S1b): each counted on its second.
    pub refits_split: u32,
    /// Bit `i`: cascade `i` draws its refit's first half this frame, and its second (M6 S1f): what the sandbox's
    /// `refit first half triangles` and `refit second half triangles` read the cascades' counts by.
    pub refit_masks: [u8; 2],
    /// Cascades the foliage field's chunks left stale this frame by changing their casting level (M6 W28c, a
    /// cache that keeps): with `FieldSettings::cast_masks` on, those whose kept maps the change reaches; off,
    /// every cascade on any frame a casting chunk changed. Each is drawn again on its turn, a fresh one at once.
    pub field_restaled: u32,
    /// Casters with a cascade to cast into this frame that change its depth without the plan
    /// seeing a new fit or caster list: skinned or morphed characters, instances moved this frame,
    /// and those reading a texture as they cast on a frame that texture changed (M5 D8). Foliage in
    /// the wind isn't one: its flutter is under the cached cascades' texels.
    pub moving_casters: u32,
    /// Times the shadows took a step of the quantized key light since the renderer was created; each
    /// draws every cascade again.
    pub light_steps: u32,
    /// Steps of the quantized key light the latch held back since the renderer was created (M6 S1,
    /// [`ShadowSettings::light_latch`]): each counted on the frame the light stepped, if the shadows
    /// kept another. One held and taken later counts in both; with the latch off this stays 0.
    pub light_steps_held: u32,
    /// This frame's share of the two: it took a step, or the light stepped and it held another.
    pub light_stepped: bool,
    pub light_step_held: bool,
    /// Spot lights casting this frame (M5 L16), each in a tile of the spot layer; of those, the
    /// tiles drawn this frame and those sampled as an earlier frame drew them.
    pub spot_tiles: u32,
    pub spot_tiles_drawn: u32,
    pub spot_tiles_cached: u32,
    /// Mesh draws in this frame's spot tiles, every tile drawn: the instances they draw.
    pub spot_draws: u32,
    /// The spot pass cleared the whole layer this frame, every tile a spot holds being drawn;
    /// otherwise it loaded the layer and cleared only the tiles it drew.
    pub spot_clear: bool,
    /// Bytes of the spot layer the spot pass loads this frame: the whole layer where it draws some
    /// tiles and keeps others, 0 where it draws none or clears the layer.
    pub spot_load_bytes: u64,
    /// Flagged spot lights too wide to cast (over 120° across), which cast nothing.
    pub spots_too_wide: u32,
    /// The storm deck cast its shadow on the world this frame (M6 V12, [`ShadowSettings::clouds`]):
    /// the tier takes it and the frame has a deck.
    pub clouds: bool,
    /// The deck's body's texels baked this frame as its window took them in (M6 Y4b, [`ShadowSettings::deck`]): the
    /// whole window, 4,096, on its first frame, then a row or a column of 64 as it steps.
    pub deck_texels_baked: u32,
}

/// One cascade as receivers read it (WGSL `ShadowCascade`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuCascade {
    /// xy: the square's center in light space; z: texture coordinates per meter, 1 / its width;
    /// w: one texel, in meters.
    pub area: [f32; 4],
    /// xy: reverse-Z depth of light-space z, `z × x + y`; z: texels across; w: the array's layer
    /// holding its bounds where receivers classify (M6 S3), else 0.
    pub depth: [f32; 4],
}

/// One character's map as receivers read it (WGSL `CharacterShadowMap`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuCharacterMap {
    /// As [`GpuCascade::area`].
    pub area: [f32; 4],
    /// xy: as [`GpuCascade::depth`]; z: the light-space z where its reach ends; w: 1 / the
    /// length it fades out over before that.
    pub depth: [f32; 4],
    /// xy: the tile's corner in the atlas's texture coordinates; zw: its size in them.
    pub tile: [f32; 4],
}

/// One spot light's tile as receivers read it (WGSL `SpotShadow`, M5 L16): in
/// [`ShadowUniforms::spots`] at its tile's index, which the light's record names.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuSpotShadow {
    /// World space to the tile's clip space: the light's perspective, reverse-Z.
    pub clip_from_world: [[f32; 4]; 4],
    /// xy: the tile's corner in the layer's texture coordinates; z: its size in them; w: its texels
    /// across.
    pub tile: [f32; 4],
    /// x: one texel's width per meter from the light; y: the layer it is in; z: its shadow's weight
    /// (it fades out before it gives its tile up); w: 0.
    pub lens: [f32; 4],
}

/// One character's capsule as receivers read it (WGSL `ShadowCapsule`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuCapsule {
    /// xyz: the body's base, world space; w: its radius.
    pub base: [f32; 4],
    /// xyz: its top; w: 0.
    pub top: [f32; 4],
}

/// Everything receivers read about the frame's shadows (WGSL `ShadowUniforms`, group 0 binding
/// 4).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct ShadowUniforms {
    /// Light space's axes in the world: x, y, and z toward the key light as shadows are cast
    /// (quantized). w: 0.
    pub light_x: [f32; 4],
    pub light_y: [f32; 4],
    pub light_z: [f32; 4],
    /// x: cascades; y: character maps; z: capsules; w: character entries the face pass writes.
    pub counts: [u32; 4],
    /// xyz: the main camera's position; w: how far the cascades reach from it, in meters.
    pub camera: [f32; 4],
    /// xy: one texel of the character atlas in its texture coordinates; z: a tile's texels
    /// across; w: 0.
    pub atlas: [f32; 4],
    pub cascades: [GpuCascade; MAX_CASCADES],
    pub characters: [GpuCharacterMap; MAX_CHARACTER_MAPS],
    /// The capsules that cast, `..counts.z` of the first [`MAX_CAPSULES`], then each map caster's
    /// own at `MAX_CAPSULES + map` (M6 P1), read only by received slots.
    pub capsules: [GpuCapsule; CAPSULE_ENTRIES],
    /// Each spot tile's (M5 L16), by tile.
    pub spots: [GpuSpotShadow; MAX_SPOT_SHADOWS],
    /// The storm deck's shadow (M6 V12, [`clouds::uniform`]): xy where its noise lies over the world's
    /// origin, in tiles; z its cover; w how much of the key light its thickest parts take, 0 with no
    /// deck. Set by [`Shadows::cover`].
    pub clouds: [f32; 4],
    /// The deck's body baked about the camera (M6 Y4b, [`clouds::DeckMap::follow`]), where the tier reads it so:
    /// xy the window's first texel on the lattice, z 1 where it holds the body, 0 where the receivers hash.
    pub deck_window: [u32; 4],
    /// The window's texels ([`clouds::DeckMap`]).
    pub deck_body: [[u32; 4]; clouds::MAP_WORDS],
    /// The deck's lattice values (M6 Y4c, [`clouds::lattice`]), read where the tier reads the deck from its table:
    /// written into the buffers once as they are made, on every tier, and never staged by a frame, so the plan's copy
    /// stays zero.
    pub deck_lattice: [[f32; 4]; clouds::LATTICE_WORDS],
}

impl Default for ShadowUniforms {
    fn default() -> Self {
        Self::zeroed()
    }
}

impl ShadowUniforms {
    /// Where [`Self::clouds`] starts, in bytes.
    const CLOUDS: usize = std::mem::offset_of!(Self, clouds);
    /// Where [`Self::deck_body`] starts, in bytes: the bytes before it are all a frame stages where the tier hashes
    /// the deck or reads its table.
    const DECK_BODY: usize = std::mem::offset_of!(Self, deck_body);
    /// Where [`Self::deck_lattice`] starts, in bytes: the table, which no frame stages.
    const DECK_LATTICE: usize = std::mem::offset_of!(Self, deck_lattice);

    /// The bytes a frame stages (M6 Y4b, a fix after its review): those before the lattice's table where the tier
    /// reads the deck `baked`, else only those before the window's texels, which nothing reads. The buffer keeps the
    /// whole size and layout, so the pipelines are the same either way, and its texels stay as the device zeroed
    /// them. The table (M6 Y4c) is the buffer's from its making ([`Self::buffer`]).
    fn staged(&self, baked: bool) -> &[u8] {
        let bytes = bytemuck::bytes_of(self);
        if baked { &bytes[..Self::DECK_LATTICE] } else { &bytes[..Self::DECK_BODY] }
    }

    /// A buffer of the receivers' uniforms: zero, but for the deck's lattice values (M6 Y4c, [`clouds::lattice`]),
    /// which stay as written here.
    fn buffer(device: &wgpu::Device, label: &str) -> wgpu::Buffer {
        let uniforms = Self { deck_lattice: clouds::lattice(), ..Self::default() };
        let usage = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
        buffer::filled(device, Some(label), bytemuck::bytes_of(&uniforms), usage)
    }
}

/// The shadow pipelines: the caster's per position format, the face pass's, the spot tiles' clear and
/// the cascades' bounds.
#[derive(Debug)]
pub(crate) struct ShadowPipelines {
    /// Per [`PositionFormat::ALL`] entry, built with the first mesh drawn in the format.
    casters: [Option<wgpu::RenderPipeline>; 2],
    /// The face pass's: where the tier casts the storm deck's shadow, built by the first warm-up, or the first
    /// upload or frame without one, since a load decides whether it casts it ([`Shadows::owes_start`], M6 Z1c).
    face: Option<wgpu::ComputePipeline>,
    /// Clears one spot tile to the farthest depth (M5 L16): built where spots cast.
    clear: Option<wgpu::RenderPipeline>,
    /// The cascades' squares and bounds (M6 S3): built where receivers classify.
    bounds: Option<[wgpu::RenderPipeline; 2]>,
}

impl ShadowPipelines {
    /// How many there are, for [`Renderer::set_shader_sources`](crate::Renderer::set_shader_sources)'s count.
    pub(crate) fn count(&self) -> u32 {
        u32::from(self.face.is_some())
            + self.casters.iter().flatten().count() as u32
            + u32::from(self.clear.is_some())
            + if self.bounds.is_some() { 2 } else { 0 }
    }
}

/// The textures shadows draw into and receivers sample.
#[derive(Debug)]
struct ShadowTextures {
    /// The cascades and the spot layer, which tests copy out of (M5 D8).
    texture: wgpu::Texture,
    /// The cascades' layers, each a view to draw into, then the spot layer where spots cast.
    layers: Vec<wgpu::TextureView>,
    /// Every cascade and the spot layer, as receivers sample them.
    cascades: wgpu::TextureView,
    /// The character atlas, drawn into and sampled whole.
    atlas: wgpu::TextureView,
    atlas_size: (u32, u32),
    /// The squares' scratch target (M6 S3), where receivers classify: each cascade's column of
    /// [`BOUND_SQUARE`]-texel squares across, each square's nearest and farthest depth.
    squares: Option<wgpu::TextureView>,
    /// The refit map (M6 S1b), where held cascades split their refits: a cascade's size, which a refit's first
    /// half draws into and its second copies into the cascade's layer.
    refit: Option<(wgpu::Texture, wgpu::TextureView)>,
    /// A cascade's texels across.
    side: u32,
    /// The bytes of every texture here, as made ([`held_bytes`] less the uniforms).
    bytes: u64,
}

/// What the cascades' bounds passes bind (M6 S3), where receivers classify: each cascade's layer, for
/// the squares, and the squares, for the bounds.
#[derive(Debug)]
struct BoundsGroups {
    cascades: Vec<wgpu::BindGroup>,
    squares: wgpu::BindGroup,
}

/// One texel, in meters, of each shadow view whose casters' textures a frame's estimate reads
/// ([`Shadows::texels`], the `coverage` module).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ShadowTexels {
    /// Each cascade's the frame draws or holds.
    pub cascades: [Option<f32>; MAX_CASCADES],
    /// Bit `i`: cascade `i` is held (M5 D8): drawn on an earlier frame, so what its map holds is
    /// [`Shadows::kept`], not its list.
    pub held: u8,
    /// Each character map's, the first `maps`.
    pub map_texels: [f32; MAX_CHARACTER_MAPS],
    pub maps: usize,
}

/// The renderer's shadows: settings, maps, pipelines and each frame's plan.
#[derive(Debug)]
pub(crate) struct Shadows {
    settings: Option<ShadowSettings>,
    textures: ShadowTextures,
    sampler: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    /// What insets' receivers read (M6 V12): the world's uniforms without the storm deck's shadow, whose stands
    /// lie where no weather of the world reaches. Its `clouds` is never anything but zero, so an inset drawn in a
    /// frame without a view reads no stale deck either.
    inset_uniforms: wgpu::Buffer,
    /// Built while shadows are on.
    pipelines: Option<ShadowPipelines>,
    builder: ShadowBuilder,
    /// The face pass's groups: 0 the maps and uniforms, 1 the character buffer, read-write.
    face_layouts: [wgpu::BindGroupLayout; 2],
    face_maps: wgpu::BindGroup,
    face_entries: Option<wgpu::BindGroup>,
    /// The cascades' bounds passes' groups (M6 S3), where receivers classify.
    bounds_groups: Option<BoundsGroups>,
    /// The deck's body baked about the camera (M6 Y4b), where the tier reads it so.
    deck_map: Option<clouds::DeckMap>,
    /// Character entries the face pass writes this frame; 0 skips it.
    entries: u32,
    /// A face or an eye draws this frame: only they read what the face pass writes.
    head_readers: bool,
    plan: ShadowPlan,
}

/// What a warm-up's shadow step built (`Shadows::warm`): casters by format, and the face pass's pipeline casting
/// the storm deck's shadow where the load turns it on (M6 V12).
pub(crate) struct WarmedShadows {
    casters: Vec<(PositionFormat, wgpu::RenderPipeline)>,
    /// And whether it casts the storm deck's shadow.
    face: Option<(wgpu::ComputePipeline, bool)>,
}

/// What the shadow pipelines are built with besides their module: the casters' layout, the face
/// pass's, the spot tiles' clear's (where spots cast), whether the face pass takes the storm deck's
/// shadow (M6 V12) and the pipeline cache.
#[derive(Clone, Debug)]
struct ShadowBuilder {
    caster_layout: wgpu::PipelineLayout,
    face_layout: wgpu::PipelineLayout,
    clear_layout: Option<wgpu::PipelineLayout>,
    clouds: bool,
    /// The face pass reads the deck's body baked, as the receivers do (M6 Y4b, `CLOUD_DECK_MAP`).
    deck_map: bool,
    /// And its lattice values from their table (M6 Y4c, `CLOUD_DECK_TABLE`).
    deck_table: bool,
    /// The cascades' squares' and bounds' (M6 S3), where receivers classify.
    bounds_layouts: Option<[wgpu::PipelineLayout; 2]>,
    builds: PipelineBuilds,
}

impl ShadowBuilder {
    /// The face pass's pipeline, the caster pipelines for `formats` and the spot tiles' clear,
    /// from `sources`.
    fn build_pipelines(
        &self,
        device: &wgpu::Device,
        sources: &ShaderSources,
        formats: &[PositionFormat],
        face: bool,
    ) -> ShadowPipelines {
        let module = shaders::module(device, Program::Shadows, sources);
        let mut casters = [None, None];
        for &format in formats {
            casters[format_index(format)] = Some(self.build_caster(device, &module, format));
        }
        let face = face.then(|| self.build_face(device, &module));
        let clear = self.clear_layout.as_ref().map(|layout| self.build_clear(device, &module, layout));
        let bounds = self.bounds_layouts.as_ref().map(|layouts| self.build_bounds(device, &module, layouts));
        ShadowPipelines { casters, face, clear, bounds }
    }

    /// The face pass's pipeline from `module`: a head under a cloud's shadow takes it as its body does, once the
    /// receivers cast it.
    fn build_face(&self, device: &wgpu::Device, module: &wgpu::ShaderModule) -> wgpu::ComputePipeline {
        let constants = [
            (override_constant::SHADOWS, 1.0),
            (override_constant::CLOUDS, if self.clouds { 1.0 } else { 0.0 }),
            (override_constant::DECK_MAP, if self.deck_map { 1.0 } else { 0.0 }),
            (override_constant::DECK_TABLE, if self.deck_table { 1.0 } else { 0.0 }),
        ];
        self.builds.compute(
            device,
            PipelineFamily::Shadow,
            &wgpu::ComputePipelineDescriptor {
                label: Some(FACE_PASS),
                layout: Some(&self.face_layout),
                module,
                entry_point: Some("cs_face_shadow"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants,
                    ..Default::default()
                },
                cache: self.builds.cache(),
            },
        )
    }

    /// The cascades' bounds (M6 S3), from `module` on `layouts`: the squares', into the scratch target,
    /// and the bounds', writing the bounds layer's depth whatever it held.
    fn build_bounds(
        &self,
        device: &wgpu::Device,
        module: &wgpu::ShaderModule,
        [squares_layout, bounds_layout]: &[wgpu::PipelineLayout; 2],
    ) -> [wgpu::RenderPipeline; 2] {
        let vertex = wgpu::VertexState {
            module,
            entry_point: Some("vs_clear_tile"),
            compilation_options: Default::default(),
            buffers: &[],
        };
        let fragment = |entry_point, targets| wgpu::FragmentState {
            module,
            entry_point: Some(entry_point),
            compilation_options: Default::default(),
            targets,
        };
        let squares_target = [Some(SQUARES_FORMAT.into())];
        let squares = self.builds.render(
            device,
            PipelineFamily::Shadow,
            &wgpu::RenderPipelineDescriptor {
                label: Some(SQUARES_PASS),
                layout: Some(squares_layout),
                vertex: vertex.clone(),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(fragment("fs_cascade_squares", &squares_target)),
                multiview_mask: None,
                cache: self.builds.cache(),
            },
        );
        let bounds = self.builds.render(
            device,
            PipelineFamily::Shadow,
            &wgpu::RenderPipelineDescriptor {
                label: Some(BOUNDS_PASS),
                layout: Some(bounds_layout),
                vertex,
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(fragment("fs_cascade_bounds", &[])),
                multiview_mask: None,
                cache: self.builds.cache(),
            },
        );
        [squares, bounds]
    }

    /// The spot tiles' clear (M5 L16): a triangle over the viewport at the farthest depth, written
    /// whatever the tile held, from `module`.
    fn build_clear(
        &self,
        device: &wgpu::Device,
        module: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
    ) -> wgpu::RenderPipeline {
        self.builds.render(
            device,
            PipelineFamily::Shadow,
            &wgpu::RenderPipelineDescriptor {
                label: Some("spot tile clear"),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_clear_tile"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: None,
                multiview_mask: None,
                cache: self.builds.cache(),
            },
        )
    }

    /// The caster pipeline for meshes in `format`, from `module`.
    fn build_caster(
        &self,
        device: &wgpu::Device,
        module: &wgpu::ShaderModule,
        format: PositionFormat,
    ) -> wgpu::RenderPipeline {
        self.builds.render(
            device,
            PipelineFamily::Shadow,
            &wgpu::RenderPipelineDescriptor {
                label: Some("shadow caster"),
                layout: Some(&self.caster_layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_shadow_caster"),
                    compilation_options: Default::default(),
                    buffers: &MeshPass::Shadow.buffers(format),
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Ccw,
                    // Two-sided: single-sided walls and cards cast too.
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: Default::default(),
                    bias: CASTER_BIAS,
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: None,
                multiview_mask: None,
                cache: self.builds.cache(),
            },
        )
    }
}

impl Shadows {
    /// Shadows with `settings` (`None`: off, with 1 × 1 maps and no pipelines), built from
    /// `sources`.
    pub(crate) fn new(
        device: &wgpu::Device,
        layouts: &Layouts,
        settings: Option<ShadowSettings>,
        clouds: bool,
        builds: &PipelineBuilds,
        sources: &ShaderSources,
    ) -> Self {
        let textures = ShadowTextures::new(device, settings.as_ref());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow comparison"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            // Reverse-Z: a receiver at or nearer the light than the nearest caster is lit.
            compare: Some(wgpu::CompareFunction::GreaterEqual),
            ..Default::default()
        });
        // Zeroed at creation, but for the deck's lattice values: no cascades, maps or capsules until a frame says
        // otherwise.
        let uniforms = ShadowUniforms::buffer(device, "shadow uniforms");
        let inset_uniforms = ShadowUniforms::buffer(device, "inset shadow uniforms");
        let caster_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow caster"),
            // Group 0 holds the maps the casters draw into, so they leave it out. Group 2 is the
            // anime character family's scene group, which the prepasses bind for every family's
            // draws too: casters read only its instances.
            bind_group_layouts: &[None, Some(&layouts.view), Some(&layouts.scene[0])],
            immediate_size: 0,
        });
        let clear_layout = settings.filter(|settings| settings.spot_count() > 0).map(|_| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("spot tile clear"),
                bind_group_layouts: &[],
                immediate_size: 0,
            })
        });
        let bounds = settings
            .filter(|settings| settings.classify)
            .map(|settings| bounds_layouts(device, &textures, settings.cascades as usize));
        let face_layouts = face_layouts(device);
        let face_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(FACE_PASS),
            bind_group_layouts: &[Some(&face_layouts[0]), Some(&face_layouts[1])],
            immediate_size: 0,
        });
        let face_maps = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(FACE_PASS),
            layout: &face_layouts[0],
            entries: &[
                wgpu::BindGroupEntry { binding: 4, resource: uniforms.as_entire_binding() },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&textures.cascades),
                },
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::Sampler(&sampler) },
            ],
        });
        let (bounds_layouts, bounds_groups) = bounds.unzip();
        let mut shadows = Self {
            settings,
            textures,
            sampler,
            uniforms,
            inset_uniforms,
            pipelines: None,
            builder: ShadowBuilder {
                caster_layout,
                face_layout,
                clear_layout,
                bounds_layouts,
                // Until a load declares a deck (M6 V12, `Self::cast_clouds`), but for a tier change's renderer for
                // one that cast it.
                clouds: clouds && settings.as_ref().is_some_and(|settings| settings.clouds),
                deck_map: settings.is_some_and(|settings| settings.bakes_deck()),
                deck_table: settings.is_some_and(|settings| settings.reads_deck_table()),
                builds: builds.clone(),
            },
            deck_map: settings.filter(ShadowSettings::bakes_deck).map(|_| clouds::DeckMap::new()),
            face_layouts,
            face_maps,
            face_entries: None,
            bounds_groups,
            entries: 0,
            head_readers: false,
            plan: ShadowPlan::default(),
        };
        if settings.is_some() {
            let decided = shadows.builder.clouds || !settings.is_some_and(|settings| settings.clouds);
            let formats = [PositionFormat::Unorm16];
            let pipelines = shadows.builder.build_pipelines(device, sources, &formats, decided);
            shadows.pipelines = Some(pipelines);
        }
        shadows
    }

    /// Views the shadow passes draw through, after the renderer's own in the view buffer: one per
    /// cascade, per character map and per spot tile.
    pub(crate) fn views(&self) -> u32 {
        self.settings.map_or(0, |settings| {
            let maps = if settings.character_shadow { MAX_CHARACTER_MAPS as u32 } else { 0 };
            settings.cascades + maps + settings.spot_count() as u32
        })
    }

    /// Whether the face pass's pipeline is still to be built (M6 Z1c): a load decides whether it casts the storm
    /// deck's shadow, so a renderer's making leaves it to the first warm-up ([`Self::warm`]), else [`Self::start`].
    pub(crate) fn owes_start(&self) -> bool {
        self.pipelines.as_ref().is_some_and(|pipelines| pipelines.face.is_none())
    }

    /// Builds what [`Self::owes_start`] says is still to be built.
    pub(crate) fn start(&mut self, device: &wgpu::Device, sources: &ShaderSources) {
        if let Some(pipelines) = self.pipelines.as_mut().filter(|pipelines| pipelines.face.is_none()) {
            let module = shaders::module(device, Program::Shadows, sources);
            pipelines.face = Some(self.builder.build_face(device, &module));
        }
    }

    /// Builds the caster pipeline for meshes in `format` unless it exists (shadows on only).
    pub(crate) fn prepare_format(
        &mut self,
        device: &wgpu::Device,
        format: PositionFormat,
        sources: &ShaderSources,
    ) {
        let built =
            self.pipelines.as_ref().is_none_or(|pipelines| pipelines.casters[format_index(format)].is_some());
        if built {
            return;
        }
        let module = shaders::module(device, Program::Shadows, sources);
        let caster = self.builder.build_caster(device, &module, format);
        if let Some(pipelines) = &mut self.pipelines {
            pipelines.casters[format_index(format)] = Some(caster);
        }
    }

    /// A warm-up's step (`warm_up`): the casters of `formats` that aren't built and, where `clouds` turns the
    /// storm deck's shadow on (M6 V12) on a tier that casts it, the face pass's pipeline casting it, for
    /// [`Self::adopt`]. `None` while shadows are off or when there are none to build.
    pub(crate) fn warm(
        &self,
        device: &wgpu::Device,
        formats: &[PositionFormat],
        clouds: bool,
    ) -> Option<Step<WarmedShadows>> {
        let pipelines = self.pipelines.as_ref()?;
        let missing: Vec<PositionFormat> = PositionFormat::ALL
            .into_iter()
            .filter(|format| formats.contains(format) && pipelines.casters[format_index(*format)].is_none())
            .collect();
        let casts = clouds && !self.builder.clouds && self.settings.is_some_and(|settings| settings.clouds);
        let face = casts || pipelines.face.is_none();
        if missing.is_empty() && !face {
            return None;
        }
        let (mut builder, device) = (self.builder.clone(), device.clone());
        builder.clouds |= casts;
        Some(Box::new(move |sources, _| {
            let module = shaders::module(&device, Program::Shadows, sources);
            let casters = missing
                .into_iter()
                .map(|format| (format, builder.build_caster(&device, &module, format)))
                .collect();
            let face = face.then(|| (builder.build_face(&device, &module), builder.clouds));
            WarmedShadows { casters, face }
        }))
    }

    /// Takes in what a warm-up built: casters where none is built yet, and a face pass casting the storm deck's
    /// shadow, which it casts from then on ([`Self::cast_clouds`] then builds nothing).
    pub(crate) fn adopt(&mut self, warmed: WarmedShadows) {
        if let Some(pipelines) = &mut self.pipelines {
            for (format, caster) in warmed.casters {
                pipelines.casters[format_index(format)].get_or_insert(caster);
            }
            // One that casts in place of one that doesn't, and one as these are only where there's none.
            if let Some((face, clouds)) = warmed.face
                && ((clouds && !self.builder.clouds)
                    || (clouds == self.builder.clouds && pipelines.face.is_none()))
            {
                pipelines.face = Some(face);
                self.builder.clouds = clouds;
            }
        }
    }

    /// Its pipelines, to build again from new sources (hot reload, off the frame thread:
    /// `shader_builds`) on the layouts they had: the face pass's, if it's built, and every caster built so far.
    /// `None` while shadows are off.
    pub(crate) fn rebuild(&self, device: &wgpu::Device) -> Option<Step<ShadowPipelines>> {
        let pipelines = self.pipelines.as_ref()?;
        let formats: Vec<PositionFormat> = PositionFormat::ALL
            .into_iter()
            .filter(|&format| pipelines.casters[format_index(format)].is_some())
            .collect();
        let (builder, device, face) = (self.builder.clone(), device.clone(), pipelines.face.is_some());
        Some(Box::new(move |sources, _| builder.build_pipelines(&device, sources, &formats, face)))
    }

    /// The pipelines built so far, which a build off the frame thread checks it rebuilt all of
    /// (`shader_builds`).
    pub(crate) fn pipelines_built(&self) -> u32 {
        self.pipelines.as_ref().map_or(0, ShadowPipelines::count)
    }

    pub(crate) fn set_pipelines(&mut self, pipelines: ShadowPipelines) {
        self.pipelines = Some(pipelines);
    }

    /// Group 0's shadow bindings for the scene passes: the uniforms, the cascades, the atlas and
    /// the comparison sampler (bindings 4 to 7). An inset's (`inset`) bind the uniforms without the storm
    /// deck's shadow (M6 V12), on a tier that casts it; on one that doesn't, the frame's, which never hold it.
    pub(crate) fn frame_entries(&self, inset: bool) -> [wgpu::BindGroupEntry<'_>; 4] {
        let uniforms = if inset && self.casts_on_tier() { &self.inset_uniforms } else { &self.uniforms };
        [
            wgpu::BindGroupEntry { binding: 4, resource: uniforms.as_entire_binding() },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::TextureView(&self.textures.cascades),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::TextureView(&self.textures.atlas),
            },
            wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::Sampler(&self.sampler) },
        ]
    }

    /// Points the face pass at the character buffer: when shadows start and whenever the buffer
    /// is replaced.
    pub(crate) fn set_character_buffer(&mut self, device: &wgpu::Device, buffer: &wgpu::Buffer) {
        if self.settings.is_none() {
            return;
        }
        self.face_entries = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(FACE_PASS),
            layout: &self.face_layouts[1],
            entries: &[wgpu::BindGroupEntry { binding: 1, resource: buffer.as_entire_binding() }],
        }));
    }

    /// Chooses the frame's spot lights from `packet` and gives each a tile (M5 L16; see
    /// [`ShadowPlan::choose_spots`]), before the local lights are packed: none while shadows are
    /// off or the tier casts no spot's shadow.
    pub(crate) fn choose_spots(&mut self, packet: &FramePacket) {
        match self.settings.filter(|settings| settings.spot_count() > 0) {
            Some(settings) => self.plan.choose_spots(&settings, packet),
            None => self.plan.spots.clear(),
        }
    }

    /// This frame's spots' tiles, as [`Self::choose_spots`] gave them: each light's index in the
    /// packet and its tile.
    pub(crate) fn spot_tiles(&self) -> impl Iterator<Item = (u32, u8)> + '_ {
        self.plan.spot_tiles()
    }

    /// This frame's spots, as [`Self::choose_spots`] chose them: each one's tile and fit, what the
    /// foliage field signs its casters into each tile by before the plan (M6 G2d).
    pub(crate) fn chosen_spots(&self) -> impl Iterator<Item = (u8, spots::SpotFit)> + '_ {
        let casts = self.pipelines.is_some();
        self.plan.spots.iter().filter(move |_| casts).map(|spot| (spot.tile, spot.fit))
    }

    /// The fits of the spot tiles drawn this frame, by tile (none while the plan draws nothing): what
    /// the foliage field lists its casters for (M6 G2d).
    pub(crate) fn drawn_spot_fits(&self) -> [Option<spots::SpotFit>; MAX_SPOT_SHADOWS] {
        let mut fits = [None; MAX_SPOT_SHADOWS];
        if self.pipelines.is_some() && self.plan.active {
            for spot in self.plan.spots.iter().filter(|spot| spot.redraw) {
                fits[usize::from(spot.tile)] = Some(spot.fit);
            }
        }
        fits
    }

    /// Forgets what the spot tiles and the cascades' maps hold, so each is drawn again on its next
    /// turn: a mesh or material was replaced in place, or the shaders rebuilt (M5 L16, D8).
    pub(crate) fn forget_maps(&mut self) {
        self.plan.forget_spots();
        self.plan.forget_kept();
    }

    /// A texture material `material` (its index) binds was raised, lowered or rewritten (M5 D8): the
    /// casters that read it as they cast may cast other depth, so the cascades they're in are drawn
    /// again on their turns, and the spot tiles they're in. Nothing while shadows are off, which
    /// draw every cascade when they're turned on.
    pub(crate) fn texture_changed(&mut self, material: u32) {
        if self.settings.is_some() {
            self.plan.texture_changed(material);
        }
    }

    /// Plans the frame's shadows from `packet` (CPU only; see [`ShadowPlan::update`]): `slots`
    /// has the packet's instance deltas applied, `meshes` are the pool's records, `wind_margin`
    /// how far the frame's wind carries each one's vertices past its bounds, `list` the draw list,
    /// `characters` the frame's characters as the character buffer resolved them, `cull` what view
    /// culling leaves out of every cascade (M5 D3), `capsules` the most that cast capsules (M5 L18).
    /// `list` is the scene's `list_build`th build of it (M5 D8: a new one leaves the cascades' maps
    /// to be drawn again).
    #[expect(clippy::too_many_arguments, reason = "the frame's inputs, each read once")]
    pub(crate) fn prepare(
        &mut self,
        packet: &FramePacket,
        slots: &InstanceSlots,
        meshes: &[MeshRecord],
        wind_margin: &WindMargin<'_>,
        (list, list_build): (&DrawList, u32),
        characters: CharacterTable<'_>,
        cull: plan::CasterCull<'_>,
        capsules: usize,
    ) {
        let Some(settings) = self.settings else { return };
        self.plan.follow_list(list_build, list);
        self.entries = characters.count;
        self.head_readers = SurfaceVariant::ALL.iter().any(|&variant| {
            matches!(variant.shading, Shading::Character(Part::Face | Part::Eye)) && list.len(variant) > 0
        });
        self.plan.update(
            &settings,
            packet,
            slots,
            meshes,
            wind_margin,
            list,
            characters,
            self.textures.atlas_size,
            cull,
            capsules,
        );
    }

    /// The last frame planned never ran (`Renderer::settle_last_frame`), which covers its cascade
    /// passes (M1 review RA-001): what the plan kept of the cascades it drew doesn't hold.
    pub(crate) fn frame_lost(&mut self) {
        self.plan.not_drawn();
    }

    /// Each cascade as the last frame planned left it: its receivers' fit and its map's depth,
    /// `resolution`² texels row by row, read back from the GPU once the work submitted is done.
    /// For tests that compare what kept cascades hold with what drawing in turns holds (M5 D8).
    pub(crate) fn read_cascades(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Vec<(GpuCascade, Vec<f32>)> {
        let Some(settings) = self.settings else { return Vec::new() };
        let side = settings.resolution;
        let cascades = settings.cascades;
        let depths = self.read_layers(device, queue, 0..cascades);
        let texels = (side * side) as usize;
        let fits = &self.plan.uniforms.cascades;
        (0..cascades as usize)
            .map(|index| (fits[index], depths[index * texels..][..texels].to_vec()))
            .collect()
    }

    /// Each cascade's bounds as the last frame planned left them (M6 S3), where receivers classify: the
    /// nearest and the farthest caster's depth per square of [`BOUND_SQUARE`] texels, over it and its
    /// next across, down and both, `(resolution / 8)²` squares row by row, read back from the bounds
    /// layer once the work submitted is done. None where receivers don't classify. For tests.
    pub(crate) fn read_bounds(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Vec<(Vec<f32>, Vec<f32>)> {
        let Some(settings) = self.settings else { return Vec::new() };
        let Some(layer) = settings.bounds_layer() else { return Vec::new() };
        let (side, squares) = (settings.resolution as usize, settings.bound_squares() as usize);
        let depths = self.read_layers(device, queue, layer..layer + 1);
        let region = |index: usize, row: usize| -> Vec<f32> {
            (0..squares)
                .flat_map(|y| {
                    let start = (row * squares + y) * side + index * squares;
                    depths[start..start + squares].iter().copied()
                })
                .collect()
        };
        (0..settings.cascades as usize).map(|index| (region(index, 0), region(index, 1))).collect()
    }

    /// The depth of the cascades' array's `layers`, each `resolution`² texels row by row, read back once
    /// the work submitted is done.
    fn read_layers(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layers: std::ops::Range<u32>,
    ) -> Vec<f32> {
        let Some(settings) = self.settings else { return Vec::new() };
        let side = settings.resolution;
        let row = side * 4;
        let layer_bytes = u64::from(row) * u64::from(side);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shadow cascades read back"),
            size: layer_bytes * u64::from(layers.len() as u32),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.textures.texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: 0, y: 0, z: layers.start },
                aspect: wgpu::TextureAspect::DepthOnly,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(side),
                },
            },
            wgpu::Extent3d { width: side, height: side, depth_or_array_layers: layers.len() as u32 },
        );
        queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |result| result.expect("the read back maps"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("the read back completes");
        let bytes = buffer.slice(..).get_mapped_range().expect("the read back is mapped");
        bytemuck::cast_slice(&bytes).to_vec()
    }

    /// Per body group of the last frame with a view ([`CharacterTable::bodies`]), the other
    /// characters' shadows it receives (M5 L12), for the character entries; none while shadows are
    /// off.
    pub(crate) fn received(&self) -> &[GpuReceived] {
        &self.plan.received
    }

    /// Whether the tier casts the storm deck's shadow (M6 V12, [`ShadowSettings::clouds`]): only then do the
    /// insets bind uniforms of their own, without it.
    fn casts_on_tier(&self) -> bool {
        self.settings.is_some_and(|settings| settings.clouds)
    }

    /// Whether the face pass casts the storm deck's shadow (M6 V12): from the first load that declared a deck, or
    /// the first frame with one, on a tier that casts it (`Pipelines::casts_clouds`).
    pub(crate) fn casts_clouds(&self) -> bool {
        self.builder.clouds
    }

    /// The face pass casts the storm deck's shadow from now on, where the tier casts it: its pipeline is built
    /// again with `CLOUD_SHADOWS` on. Returns the pipelines built: none on a tier without it, or once it casts.
    pub(crate) fn cast_clouds(&mut self, device: &wgpu::Device, sources: &ShaderSources) -> u32 {
        if self.builder.clouds || !self.settings.is_some_and(|settings| settings.clouds) {
            return 0;
        }
        self.builder.clouds = true;
        let Some(pipelines) = &mut self.pipelines else { return 0 };
        let module = shaders::module(device, Program::Shadows, sources);
        pipelines.face = Some(self.builder.build_face(device, &module));
        1
    }

    /// Lays the storm deck's shadow over the frame planned (M6 V12, the [`clouds`] module): `storm`'s deck,
    /// its noise drifted `drift` tiles as the sky draws it ([`Sky::deck_drift`](crate::sky::Sky::deck_drift)),
    /// along the frame's exact sun `toward` (else the plan's key light).
    /// Nothing while shadows are off; none on a tier without cloud shadows, before the receivers cast them
    /// ([`Self::cast_clouds`]) or in a frame without a deck, and counted only in a frame with a view.
    pub(crate) fn cover(&mut self, storm: &crate::StormSky, drift: [f32; 2], toward: Vec3) {
        let Some(settings) = self.settings else { return };
        let latched = Vec3::from_slice(&self.plan.uniforms.light_z[..3]);
        let light = toward.try_normalize().unwrap_or(latched);
        let clouds = clouds::uniform(storm, drift, light, settings.clouds && self.builder.clouds);
        self.plan.uniforms.clouds = clouds;
        self.plan.stats.clouds = self.plan.active && clouds[3] > 0.0;
        // The deck's body baked about the deck's place under the camera, as the receivers find it along the
        // latched light (M6 Y4b).
        self.plan.stats.deck_texels_baked = 0;
        if let Some(map) = &mut self.deck_map
            && self.plan.stats.clouds
        {
            let camera = Vec3::from_slice(&self.plan.uniforms.camera[..3]);
            let (window, baked) = map.follow(clouds::place(camera, latched, clouds));
            self.plan.uniforms.deck_window = window;
            self.plan.uniforms.deck_body = *map.words();
            self.plan.stats.deck_texels_baked = baked;
        }
    }

    /// Counters from the last frame with a view, and the bytes the shadows hold.
    pub(crate) fn stats(&self) -> ShadowStats {
        ShadowStats { bytes: self.textures.bytes + 2 * UNIFORM_BYTES, ..self.plan.stats }
    }

    /// The capsules receivers read this frame, in their order, `(base, top, radius)`, and the
    /// direction toward the key light they cast along (M5 L18's binning): none while shadows are
    /// off or the frame has no view.
    pub(crate) fn capsules(&self) -> (impl Iterator<Item = (Vec3, Vec3, f32)> + '_, Vec3) {
        let active = self.settings.is_some() && self.plan.active;
        let uniforms = &self.plan.uniforms;
        let count = if active { (uniforms.counts[2] as usize).min(MAX_CAPSULES) } else { 0 };
        let capsules = uniforms.capsules[..count].iter().map(|capsule| {
            (Vec3::from_slice(&capsule.base[..3]), Vec3::from_slice(&capsule.top[..3]), capsule.base[3])
        });
        (capsules, Vec3::from_slice(&uniforms.light_z[..3]))
    }

    /// The shadows' share of a frame's uploads pass: the receivers' uniforms, and the view of
    /// every map drawn this frame at its place in `views` (`first` views from the start, one
    /// every `stride` bytes).
    pub(crate) fn upload(
        &self,
        belt: &mut wgpu::util::StagingBelt,
        encoder: &mut wgpu::CommandEncoder,
        views: &wgpu::Buffer,
        first: u32,
        stride: u32,
    ) {
        if self.settings.is_none() || !self.plan.active {
            return;
        }
        let bakes = self.settings.is_some_and(|settings| settings.bakes_deck());
        buffer::stage(belt, encoder, &self.uniforms, 0, self.plan.uniforms.staged(bakes));
        if self.casts_on_tier() {
            // The insets cast no deck (`clouds` zero), so they never read its window: the bytes before the deck's
            // term, then the term zeroed; the window stays as the device zeroed it.
            let before = &bytemuck::bytes_of(&self.plan.uniforms)[..ShadowUniforms::CLOUDS];
            buffer::stage(belt, encoder, &self.inset_uniforms, 0, before);
            let clouds = ShadowUniforms::CLOUDS as u64;
            buffer::stage(belt, encoder, &self.inset_uniforms, clouds, bytemuck::bytes_of(&[0.0_f32; 4]));
        }
        let cascades = self.plan.drawn.iter().enumerate().filter_map(|(index, fit)| Some((index, (*fit)?)));
        let maps = self.plan.maps.iter().enumerate().map(|(index, fit)| (MAX_CASCADES + index, *fit));
        for spot in self.plan.spots.iter().filter(|spot| spot.redraw) {
            let camera = spot.fit.camera();
            let resolution = spot.fit.resolution;
            let view =
                ViewUniforms::new(&camera, (resolution, resolution), camera.proj * camera.view, [0.0; 2]);
            let offset =
                u64::from(stride) * u64::from(first + self.view_index(SPOT_VIEW + usize::from(spot.tile)));
            buffer::stage(belt, encoder, views, offset, bytemuck::bytes_of(&view));
        }
        for (index, fit) in cascades.chain(maps) {
            let camera = fit.camera();
            // Never jittered; and nothing reads a shadow view's velocity.
            let view = ViewUniforms::new(
                &camera,
                (fit.resolution, fit.resolution),
                camera.proj * camera.view,
                [0.0; 2],
            );
            // Past the first cascade the foliage field casts without leaf flutter (M6 G3).
            let view = if (1..MAX_CASCADES).contains(&index) { view.without_flutter() } else { view };
            let offset = u64::from(stride) * u64::from(first + self.view_index(index));
            buffer::stage(belt, encoder, views, offset, bytemuck::bytes_of(&view));
        }
    }

    /// What every shadow view's draw list (M5 D1) is compacted by: each cascade the frame draws
    /// lists the world's casters its test keeps, each character map its character's, each spot tile
    /// drawn what casts into it. `stands` says which view each instance slot stands in.
    pub(crate) fn caster_tests<'a>(
        &'a self,
        stands: &'a [u16],
    ) -> CasterTests<'a, impl Fn(u32) -> SlotCaster + Sync + 'a> {
        let active = self.pipelines.is_some() && self.plan.active;
        let maps = match self.settings {
            Some(_) if active => self.plan.maps.len(),
            _ => 0,
        };
        let plan = &self.plan.casters;
        CasterTests {
            stands,
            cascades: std::array::from_fn(|index| {
                active && self.plan.drawn.get(index).is_some_and(Option::is_some)
            }),
            maps,
            spots: std::array::from_fn(|tile| active && self.plan.spots_drawn() & (1 << tile) != 0),
            plan: |slot: u32| plan.get(slot as usize).copied().unwrap_or_default(),
        }
    }

    /// Whether a caster can draw: shadows are on (M6 W13a: terrain's caster is built only then).
    pub(crate) fn casts(&self) -> bool {
        self.pipelines.is_some()
    }

    /// Each cascade this frame draws, by its index, with its view-projection and its texel in metres: what terrain
    /// chooses each cascade's patches by (M6 W13a). A refit's first half (M6 S1b) isn't one: terrain casts in its
    /// second.
    pub(crate) fn drawn_cascades(&self) -> impl Iterator<Item = (usize, Mat4, f32)> + '_ {
        let fits = self.drawn_fits();
        fits.into_iter().enumerate().filter_map(|(index, fit)| {
            let fit = fit?;
            let camera = fit.camera();
            Some((index, camera.proj * camera.view, fit.texel()))
        })
    }

    /// The light space the plan last fitted the cascades in, x, y and z (M6 S1g, `Renderer::shadow_light_space`).
    pub(crate) fn light_axes(&self) -> [[f32; 3]; 3] {
        let uniforms = &self.plan.uniforms;
        [uniforms.light_x, uniforms.light_y, uniforms.light_z].map(|axis| [axis[0], axis[1], axis[2]])
    }

    /// Each cascade's test of its casters by the receivers in view this frame (M6 S1g, [`CasterCulling::View`]): the
    /// fresh cascades drawn, where the frame culls to them. The foliage field and terrain cull their casters into
    /// those cascades by it, as the plan culls the instances.
    pub(crate) fn caster_regions(&self) -> region::CasterRegions<'_> {
        std::array::from_fn(|index| self.plan.caster_region(index).filter(|_| self.pipelines.is_some()))
    }

    /// Per cascade drawn again this frame only because the receivers in view left the region its map was culled to
    /// (M6 S1g): the eye its map's casters were chosen from, which the foliage field ranks its chunks by under the
    /// cap ([`plan::ShadowPlan::replay_eye`]).
    pub(crate) fn replay_eyes(&self) -> [Option<Vec3>; MAX_CASCADES] {
        std::array::from_fn(|index| self.plan.replay_eye(index).filter(|_| self.pipelines.is_some()))
    }

    /// As [`Self::replay_eyes`], for terrain's patches, which cast from it only while its pages and tiles stand
    /// ([`plan::ShadowPlan::terrain_replay_eye`]).
    pub(crate) fn terrain_replay_eyes(&self) -> [Option<Vec3>; MAX_CASCADES] {
        std::array::from_fn(|index| self.plan.terrain_replay_eye(index).filter(|_| self.pipelines.is_some()))
    }

    /// The finest level of detail the instance in `slot` casts at into a cascade, a character map or
    /// a spot tile this frame draws (M5 D4; a map's by its texel since M5 D5), or `None` if it casts
    /// into none: what skinning poses besides what the views draw (M5 D3).
    pub(crate) fn cast_level(&self, slot: u32) -> Option<u8> {
        if self.pipelines.is_none() || !self.plan.active {
            return None;
        }
        let maps = self.settings.is_some() && !self.plan.maps.is_empty();
        let caster = self.plan.casters.get(slot as usize)?;
        let cascades = (0..MAX_CASCADES)
            .filter(|&index| caster.cascades & (1 << index) != 0 && self.plan.drawn[index].is_some())
            .map(|index| caster.levels[index]);
        let map = (maps && caster.map.is_some()).then_some(caster.map_level);
        let spots = caster.spots & self.plan.spots_drawn();
        let spot_levels = (0..MAX_SPOT_SHADOWS)
            .filter(|&tile| spots & (1 << tile) != 0)
            .map(|tile| caster.spot_levels[tile]);
        cascades.chain(map).chain(spot_levels).min()
    }

    /// Whether a cascade the frame holds, drawn on an earlier frame and not this one (M5 D8), holds
    /// the instance in `slot` in its map: what the culling view tags a shadow by besides
    /// [`Self::cast_level`], which is this frame's draws alone (what skinning poses).
    pub(crate) fn holds(&self, slot: u32) -> bool {
        let held = if self.pipelines.is_some() && self.plan.active { self.plan.held_mask() } else { 0 };
        held != 0 && self.plan.kept().get(slot as usize).is_some_and(|kept| kept.maps & held != 0)
    }

    /// One texel, in meters, of each cascade the frame draws or holds (M5 D8) and of each character
    /// map, as [`Self::caster_tests`] lists them: what a masked caster's or a foliage card's texture
    /// is read by in a shadow view (the `coverage` module, M5 M5). With them, bit `i` set where
    /// cascade `i` is held: its map was drawn on an earlier frame, so its list isn't this frame's,
    /// and what it holds is the plan's [`Self::kept`].
    pub(crate) fn texels(&self) -> ShadowTexels {
        let active = self.pipelines.is_some() && self.plan.active;
        let held = if active { self.plan.held_mask() } else { 0 };
        let cascades = std::array::from_fn(|index| {
            let drawn = self.plan.drawn.get(index).copied().flatten().filter(|_| active);
            let fit = drawn.or_else(|| self.plan.fit(index).filter(|_| held & (1 << index) != 0));
            fit.map(|fit| fit.texel())
        });
        let maps = match self.settings {
            Some(_) if active => self.plan.maps.len().min(MAX_CHARACTER_MAPS),
            _ => 0,
        };
        let map_texels =
            std::array::from_fn(|index| self.plan.maps.get(index).map_or(0.0, |fit| fit.texel()));
        ShadowTexels { cascades, held, map_texels, maps }
    }

    /// Per instance slot: what the cascades' maps hold of it (M5 D8, a cache that keeps), which a
    /// held cascade's texture reads are taken from.
    pub(crate) fn kept(&self) -> &[KeptCaster] {
        self.plan.kept()
    }

    /// The fits of the cascades drawn this frame (none while the plan draws nothing): what the
    /// foliage field (M6 G2a) tests its chunks against, a held cascade keeping the field's casters it
    /// was drawn with. A refit's first half (M6 S1b) isn't one: what has no slot casts in its second.
    pub(crate) fn drawn_fits(&self) -> [Option<fit::CascadeFit>; MAX_CASCADES] {
        if self.pipelines.is_none() || !self.plan.active {
            return [None; MAX_CASCADES];
        }
        let first = self.plan.first_half_mask();
        std::array::from_fn(|index| self.plan.drawn[index].filter(|_| first & (1 << index) == 0))
    }

    /// The halves of a balanced refit this frame draws (M6 S1f, [`CascadeRefit::Balanced`]; none while the plan draws
    /// nothing): the foliage field and terrain list a first half's share of their casters, keep the rest and draw it
    /// in the second half as listed.
    pub(crate) fn balanced_halves(&self) -> BalancedHalves {
        if self.pipelines.is_none() || !self.plan.active {
            return BalancedHalves::default();
        }
        self.plan.balanced_halves()
    }

    /// Every cascade's fit this frame, drawn or held (none while the plan draws nothing; drawing in turns, only those
    /// drawn have one): what the foliage field tests a chunk whose casting level changed against, to leave stale only
    /// the kept maps it reaches (M6 W28c).
    pub(crate) fn kept_fits(&self) -> [Option<fit::CascadeFit>; MAX_CASCADES] {
        if self.pipelines.is_none() || !self.plan.active {
            [None; MAX_CASCADES]
        } else {
            std::array::from_fn(|index| self.plan.kept_fit(index))
        }
    }

    /// Where each cascade's slice of the main view begins this frame, in metres from the eye along it (M6 line
    /// 51): the foliage field casts a canopy proxy only into a cascade whose receivers begin far enough off for its
    /// hull's facets not to read (`FieldSettings::proxy_distance`). Meaningful for the cascades
    /// [`Self::drawn_fits`] gives.
    pub(crate) fn slice_starts(&self) -> [f32; MAX_CASCADES] {
        self.plan.starts
    }

    /// The view of cascade `index` (below [`MAX_CASCADES`]), of character map `index −
    /// MAX_CASCADES` (below [`SPOT_VIEW`]), or of spot tile `index − SPOT_VIEW`, among the shadows'
    /// views.
    fn view_index(&self, index: usize) -> u32 {
        let Some(settings) = self.settings else { return 0 };
        let maps = if settings.character_shadow { MAX_CHARACTER_MAPS as u32 } else { 0 };
        match index {
            index if index < MAX_CASCADES => index as u32,
            index if index < SPOT_VIEW => settings.cascades + (index - MAX_CASCADES) as u32,
            index => settings.cascades + maps + (index - SPOT_VIEW) as u32,
        }
    }

    /// Adds the frame's shadow passes to `graph`, side effects to run before the main pass: each
    /// cascade drawn, the character maps and the face pass. `draws` are the frame's mesh draws;
    /// the shadows' views are `first` views into the view buffer (`stride` bytes apart), bound
    /// through `view_group`; `casters` holds the scene groups that bind the instances and
    /// foliage's casters. Each cascade's draws count in its own of `counts`, and every character
    /// map's together.
    #[expect(clippy::too_many_arguments, reason = "the frame's shared bindings, all borrowed for the graph")]
    pub(crate) fn record<'f>(
        &'f self,
        graph: &mut FrameGraph<'f>,
        draws: MeshDraws<'f>,
        counts: &'f PassCounters,
        view_group: &'f wgpu::BindGroup,
        casters: CasterBindings<'f>,
        first: u32,
        stride: u32,
        labels: bool,
    ) {
        let Some(pipelines) = &self.pipelines else { return };
        if !self.plan.active {
            return;
        }
        let offset = move |index: usize| stride * (first + self.view_index(index));
        // A refit's second half first (M6 S1b): it copies the refit map into its cascade, so a first half this
        // frame may clear it after.
        let second = (0..MAX_CASCADES).filter(|&index| self.plan.refits[index] == Some(RefitHalf::Second));
        let rest = (0..MAX_CASCADES).filter(|&index| self.plan.refits[index] != Some(RefitHalf::Second));
        for index in second.chain(rest) {
            if self.plan.drawn[index].is_none() {
                continue;
            }
            let half = self.plan.refits[index];
            let (layer, load) = match (half, &self.textures.refit) {
                (Some(RefitHalf::First), Some((_, refit))) => (refit, wgpu::LoadOp::Clear(0.0)),
                (Some(RefitHalf::Second), Some(_)) => (&self.textures.layers[index], wgpu::LoadOp::Load),
                _ => (&self.textures.layers[index], wgpu::LoadOp::Clear(0.0)),
            };
            let (refit, cascades, side) = (&self.textures.refit, &self.textures.texture, self.textures.side);
            let balanced = self.plan.balanced_halves() != BalancedHalves::default();
            let counter = counts.get(Counted::Cascade(index));
            let draws = MeshDraws { counter, walk: Walk::Cascade(index), ..draws };
            graph.add_pass(CASCADE_PASSES[index]).side_effect().weight(pass_weight::MAP).record(move |ctx| {
                if let (Some(RefitHalf::Second), Some((refit, _))) = (half, refit) {
                    // Copy the first half into the layer; receivers read the layer from this frame on.
                    ctx.encoder.copy_texture_to_texture(
                        refit.as_image_copy(),
                        wgpu::TexelCopyTextureInfo {
                            texture: cascades,
                            mip_level: 0,
                            origin: wgpu::Origin3d { x: 0, y: 0, z: index as u32 },
                            aspect: wgpu::TextureAspect::All,
                        },
                        wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
                    );
                }
                let timestamps = ctx.timestamp_writes();
                let mut pass = begin_depth_pass_with(
                    ctx.encoder,
                    CASCADE_PASSES[index],
                    layer,
                    timestamps,
                    labels,
                    load,
                );
                pass.set_bind_group(1, view_group, &[offset(index)]);
                pass.set_index_buffer(draws.meshes.index_buffer().slice(..), wgpu::IndexFormat::Uint32);
                draws.count_left_out();
                // The cascade's list holds its casters alone (a refit's half its share of them).
                draw_casters(&mut pass, pipelines, casters, &draws);
                // Balanced (M6 S1f), a first half draws its share of the field's and terrain's too.
                if half == Some(RefitHalf::First) && !balanced {
                    return;
                }
                // Then the foliage field's (M6 G2a), which it culled for this cascade.
                casters.field.view(FieldView::Cascade(index)).record(&mut pass, None, &draws);
                // Then terrain's patches for this cascade (M6 W13a), binding its own group 2 and index buffer.
                if let Some(terrain) = casters.terrain {
                    draws.counter.add(&terrain.draw_cast(&mut pass, index));
                }
            });
        }
        self.record_bounds(graph, labels);
        if let Some(settings) = self.settings.filter(|_| !self.plan.maps.is_empty()) {
            let (tile, maps) = (settings.character_resolution, self.plan.maps.len());
            let draws =
                MeshDraws { counter: counts.get(Counted::CharacterMaps), walk: Walk::CharacterMaps, ..draws };
            graph.add_pass(CHARACTER_PASS).side_effect().weight(pass_weight::CHARACTERS).record(move |ctx| {
                let timestamps = ctx.timestamp_writes();
                let atlas = &self.textures.atlas;
                let mut pass = begin_depth_pass(ctx.encoder, CHARACTER_PASS, atlas, timestamps, labels);
                pass.set_index_buffer(draws.meshes.index_buffer().slice(..), wgpu::IndexFormat::Uint32);
                draws.count_left_out();
                for map in 0..maps {
                    let (x, y) = ((map as u32 % ATLAS_COLUMNS) * tile, (map as u32 / ATLAS_COLUMNS) * tile);
                    pass.set_viewport(x as f32, y as f32, tile as f32, tile as f32, 0.0, 1.0);
                    pass.set_scissor_rect(x, y, tile, tile);
                    pass.set_bind_group(1, view_group, &[offset(MAX_CASCADES + map)]);
                    let draws = MeshDraws { walk: Walk::CharacterMap(map), ..draws };
                    draw_casters(&mut pass, pipelines, casters, &draws);
                }
            });
        }
        self.record_spots(graph, draws, counts, view_group, casters, offset, labels);
        if let Some(entries) = self.face_entries.as_ref().filter(|_| self.entries > 0 && self.head_readers) {
            let workgroups = self.entries.div_ceil(FACE_WORKGROUP);
            let face = pipelines.face.as_ref().expect("the first frame builds what a load left");
            let maps = &self.face_maps;
            graph.add_pass(FACE_PASS).side_effect().record(move |ctx| {
                let timestamp_writes = ctx.compute_timestamp_writes();
                let mut pass = ctx.encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: labels.then_some(FACE_PASS),
                    timestamp_writes,
                });
                pass.set_pipeline(face);
                pass.set_bind_group(0, maps, &[]);
                pass.set_bind_group(1, entries, &[]);
                pass.dispatch_workgroups(workgroups, 1, 1);
            });
        }
    }
}

impl Shadows {
    /// Adds the cascades' bounds passes to `graph` (M6 S3) where receivers classify and the frame draws a
    /// cascade, after the cascades' passes: each cascade drawn by squares into its column of the scratch
    /// target, then each one's column of the bounds layer, the others' kept as earlier frames drew them.
    /// Two passes whatever the cascades drawn, so each is one render pass, which Apple's GPUs time.
    fn record_bounds<'f>(&'f self, graph: &mut FrameGraph<'f>, labels: bool) {
        let Some(pipelines) = &self.pipelines else { return };
        let (Some([squares, bounds]), Some(groups)) = (&pipelines.bounds, &self.bounds_groups) else {
            return;
        };
        let (Some(settings), Some(target)) = (self.settings, &self.textures.squares) else { return };
        let Some(layer) = settings.bounds_layer().and_then(|layer| self.textures.layers.get(layer as usize))
        else {
            return;
        };
        // A refit's first half (M6 S1b) leaves its cascade's layer as it was.
        let first = self.plan.first_half_mask();
        let drawn = move || {
            let drawn = self.plan.drawn.iter().enumerate().filter(|(_, fit)| fit.is_some());
            drawn.map(|(index, _)| index).filter(move |&index| first & (1 << index) == 0)
        };
        if drawn().next().is_none() {
            return;
        }
        let side = settings.bound_squares();
        graph.add_pass(SQUARES_PASS).side_effect().record(move |ctx| {
            let mut pass = ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: labels.then_some(SQUARES_PASS),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: ctx.timestamp_writes(),
                ..Default::default()
            });
            pass.set_pipeline(squares);
            for index in drawn() {
                let x = index as u32 * side;
                pass.set_viewport(x as f32, 0.0, side as f32, side as f32, 0.0, 1.0);
                pass.set_scissor_rect(x, 0, side, side);
                pass.set_bind_group(1, &groups.cascades[index], &[]);
                pass.draw(0..3, 0..1);
            }
        });
        graph.add_pass(BOUNDS_PASS).side_effect().record(move |ctx| {
            let timestamps = ctx.timestamp_writes();
            let mut pass = begin_depth_pass_with(
                ctx.encoder,
                BOUNDS_PASS,
                layer,
                timestamps,
                labels,
                wgpu::LoadOp::Load,
            );
            pass.set_pipeline(bounds);
            pass.set_bind_group(1, &groups.squares, &[]);
            for index in drawn() {
                let x = index as u32 * side;
                pass.set_viewport(x as f32, 0.0, side as f32, 2.0 * side as f32, 0.0, 1.0);
                pass.set_scissor_rect(x, 0, side, 2 * side);
                pass.draw(0..3, 0..1);
            }
        });
    }

    /// Adds the spot pass to `graph` (M5 L16) where the frame draws a spot tile: one pass into the
    /// spot layer, cleared whole when every tile a spot holds is drawn, else loaded with each tile
    /// drawn cleared first by the clear pipeline. Each tile draws its casters through its own view
    /// (`offset`, by its index among the shadow views), all counted in the pass's counter.
    #[expect(clippy::too_many_arguments, reason = "the frame's shared bindings, all borrowed for the graph")]
    fn record_spots<'f>(
        &'f self,
        graph: &mut FrameGraph<'f>,
        draws: MeshDraws<'f>,
        counts: &'f PassCounters,
        view_group: &'f wgpu::BindGroup,
        casters: CasterBindings<'f>,
        offset: impl Fn(usize) -> u32 + Send + Sync + 'f,
        labels: bool,
    ) {
        let Some(pipelines) = &self.pipelines else { return };
        let Some(settings) = self.settings.filter(|_| self.plan.spots_drawn() != 0) else { return };
        let Some(clear_tile) = pipelines.clear.as_ref() else { return };
        let Some(layer) = self.textures.layers.get(settings.cascades as usize) else { return };
        let tile = settings.spot_resolution();
        let clear = self.plan.spot_clear;
        let draws = MeshDraws { counter: counts.get(Counted::Spots), walk: Walk::Spots, ..draws };
        graph.add_pass(SPOT_PASS).side_effect().weight(pass_weight::MAP).record(move |ctx| {
            let timestamps = ctx.timestamp_writes();
            let load = if clear { wgpu::LoadOp::Clear(0.0) } else { wgpu::LoadOp::Load };
            let mut pass = begin_depth_pass_with(ctx.encoder, SPOT_PASS, layer, timestamps, labels, load);
            pass.set_index_buffer(draws.meshes.index_buffer().slice(..), wgpu::IndexFormat::Uint32);
            draws.count_left_out();
            for spot in self.plan.spots.iter().filter(|spot| spot.redraw) {
                let index = u32::from(spot.tile);
                let (x, y) = ((index % SPOT_COLUMNS) * tile, (index / SPOT_COLUMNS) * tile);
                pass.set_viewport(x as f32, y as f32, tile as f32, tile as f32, 0.0, 1.0);
                pass.set_scissor_rect(x, y, tile, tile);
                if !clear {
                    draws.set_pipeline(&mut pass, clear_tile);
                    pass.draw(0..3, 0..1);
                }
                pass.set_bind_group(1, view_group, &[offset(SPOT_VIEW + usize::from(spot.tile))]);
                let draws = MeshDraws { walk: Walk::Spot(usize::from(spot.tile)), ..draws };
                draw_casters(&mut pass, pipelines, casters, &draws);
                // Then the foliage field's (M6 G2d), which it culled for this tile.
                casters.field.view(FieldView::Spot(usize::from(spot.tile))).record(&mut pass, None, &draws);
            }
        });
    }
}

/// Begins a depth-only render pass into `view`, cleared to 0 (reverse-Z's farthest) and stored.
fn begin_depth_pass<'p>(
    encoder: &'p mut wgpu::CommandEncoder,
    label: &'static str,
    view: &'p wgpu::TextureView,
    timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'p>>,
    labels: bool,
) -> wgpu::RenderPass<'p> {
    begin_depth_pass_with(encoder, label, view, timestamp_writes, labels, wgpu::LoadOp::Clear(0.0))
}

/// Begins a depth-only render pass into `view`, loaded by `load` and stored.
fn begin_depth_pass_with<'p>(
    encoder: &'p mut wgpu::CommandEncoder,
    label: &'static str,
    view: &'p wgpu::TextureView,
    timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'p>>,
    labels: bool,
    load: wgpu::LoadOp<f32>,
) -> wgpu::RenderPass<'p> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: labels.then_some(label),
        color_attachments: &[],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view,
            depth_ops: Some(wgpu::Operations { load, store: wgpu::StoreOp::Store }),
            stencil_ops: None,
        }),
        timestamp_writes,
        ..Default::default()
    })
}

/// What the caster pipelines bind beyond the view: the scene groups and foliage's pipelines.
#[derive(Clone, Copy)]
pub(crate) struct CasterBindings<'f> {
    /// The anime character family's scene group: the shared casters read its instances.
    pub scene_group: &'f wgpu::BindGroup,
    /// Foliage's scene group: its instances, material blocks and the wind.
    pub foliage_group: &'f wgpu::BindGroup,
    /// The mesh pipelines, which hold foliage's casters.
    pub mesh: &'f Pipelines,
    /// The foliage field (M6 G2a), whose casters each cascade draws after the meshes'.
    pub field: &'f FoliageField,
    /// A zone's terrain, which casts its own patches into each cascade (M6 W13a), if the frame draws one.
    pub terrain: Option<&'f crate::terrain::TerrainDraw>,
}

/// Draws the depth-writing surfaces of the casters the pass's list holds: static meshes per
/// format, then skinned and morphed ones, through the shared caster pipelines, the alpha-tested
/// anime character variants through the masked caster where it's built (M5 L12), then foliage
/// through its own.
fn draw_casters(
    pass: &mut wgpu::RenderPass<'_>,
    pipelines: &ShadowPipelines,
    bindings: CasterBindings<'_>,
    draws: &MeshDraws<'_>,
) {
    pass.set_bind_group(2, bindings.scene_group, &[]);
    let masked_caster = |format| bindings.mesh.mesh(format).and_then(MeshPipelines::masked_caster);
    // The variants the shared casters draw in `format`: all but those the masked caster cuts.
    let shared = |format, variant: &SurfaceVariant| {
        masked_caster(format).is_none() || !SurfaceVariant::CHARACTER_ALPHA_TEST.contains(variant)
    };
    for format in PositionFormat::ALL {
        let Some(pipeline) = &pipelines.casters[format_index(format)] else { continue };
        let variants = SurfaceVariant::SHARED_DEPTH.iter().filter(|variant| shared(format, variant));
        if variants.clone().any(|&variant| draws.has_static(format, variant)) {
            draws.set_pipeline(pass, pipeline);
            for &variant in variants {
                draws.draw_static(pass, MeshPass::Shadow, format, variant, DrawSet::Surfaces);
            }
        }
        let Some(masked) = masked_caster(format) else { continue };
        if SurfaceVariant::CHARACTER_ALPHA_TEST.iter().any(|&variant| draws.has_static(format, variant)) {
            draws.set_pipeline(pass, masked);
            for variant in SurfaceVariant::CHARACTER_ALPHA_TEST {
                draws.draw_static(pass, MeshPass::MaskedShadow, format, variant, DrawSet::Surfaces);
            }
        }
    }
    let float = PositionFormat::Float32;
    let variants = SurfaceVariant::SHARED_DEPTH.iter().filter(|variant| shared(float, variant));
    if let Some(pipeline) = &pipelines.casters[format_index(float)]
        && variants.clone().any(|&variant| draws.has_deformed(variant))
    {
        draws.set_pipeline(pass, pipeline);
        for &variant in variants {
            draws.draw_deformed(pass, MeshPass::Shadow, variant, DrawSet::Surfaces);
        }
    }
    if let Some(masked) = masked_caster(float)
        && SurfaceVariant::CHARACTER_ALPHA_TEST.iter().any(|&variant| draws.has_deformed(variant))
    {
        draws.set_pipeline(pass, masked);
        for variant in SurfaceVariant::CHARACTER_ALPHA_TEST {
            draws.draw_deformed(pass, MeshPass::MaskedShadow, variant, DrawSet::Surfaces);
        }
    }
    // Foliage, static meshes only, through its casters per coverage.
    let mut foliage_bound = false;
    for format in PositionFormat::ALL {
        let Some(mesh) = bindings.mesh.mesh(format) else { continue };
        for coverage in Coverage::DEPTH_WRITING {
            let variant = SurfaceVariant::foliage(coverage);
            let Some(pipeline) = mesh.foliage_caster(coverage) else { continue };
            if !draws.has_static(format, variant) {
                continue;
            }
            if !foliage_bound {
                pass.set_bind_group(2, bindings.foliage_group, &[]);
                foliage_bound = true;
            }
            draws.set_pipeline(pass, pipeline);
            draws.draw_static(pass, MeshPass::FoliageShadow, format, variant, DrawSet::Surfaces);
        }
    }
}

impl ShadowTextures {
    /// The maps for `settings`: `cascades` layers of `resolution`² (and the spot layer where spots
    /// cast, M5 L16) and, on desktop, an atlas of [`MAX_CHARACTER_MAPS`] tiles of
    /// `character_resolution`²; 1 × 1 where there is nothing to draw, so the frame's bind group is
    /// complete with shadows off.
    fn new(device: &wgpu::Device, settings: Option<&ShadowSettings>) -> Self {
        let depth = |label, width, height, layers, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: layers },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | usage,
                view_formats: &[],
            })
        };
        let (resolution, layers) =
            settings.map_or((1, 1), |settings| (settings.resolution, settings.layers()));
        // Copied out of only by tests that compare what kept cascades hold (M5 D8), and into from the refit map
        // where held cascades split their refits (M6 S1b), which is built only there.
        let splits = settings.is_some_and(ShadowSettings::splits_refits);
        let copies = if splits {
            wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST
        } else {
            wgpu::TextureUsages::COPY_SRC
        };
        let cascades = depth("shadow cascades", resolution, resolution, layers, copies);
        let refit = splits.then(|| {
            let texture = depth("shadow refit", resolution, resolution, 1, wgpu::TextureUsages::COPY_SRC);
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            (texture, view)
        });
        let layer_views = (0..layers)
            .map(|layer| {
                cascades.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("shadow cascade"),
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: layer,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let sampled = cascades.create_view(&wgpu::TextureViewDescriptor {
            label: Some("shadow cascades"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let atlas_size = settings.and_then(ShadowSettings::atlas_size).unwrap_or((1, 1));
        let atlas = depth("character shadows", atlas_size.0, atlas_size.1, 1, wgpu::TextureUsages::empty());
        let squares = settings.filter(|settings| settings.classify).map(|settings| {
            let side = settings.bound_squares();
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(SQUARES_PASS),
                size: wgpu::Extent3d {
                    width: MAX_CASCADES as u32 * side,
                    height: side,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: SQUARES_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            (texture, view)
        });
        let made = |map: &Option<(wgpu::Texture, wgpu::TextureView)>| {
            map.as_ref().map_or(0, |(texture, _)| texture_bytes(texture))
        };
        let bytes = texture_bytes(&cascades) + texture_bytes(&atlas) + made(&squares) + made(&refit);
        debug_assert_eq!(
            bytes + 2 * UNIFORM_BYTES,
            held_bytes(settings),
            "the memory row counts what's made"
        );
        Self {
            texture: cascades,
            layers: layer_views,
            cascades: sampled,
            atlas: atlas.create_view(&wgpu::TextureViewDescriptor::default()),
            atlas_size,
            squares: squares.map(|(_, view)| view),
            refit,
            side: resolution,
            bytes,
        }
    }
}

/// A receivers' uniform buffer's bytes: the world's and the insets' are each one.
const UNIFORM_BYTES: u64 = size_of::<ShadowUniforms>() as u64;

/// What the shadows hold on the GPU for `settings` (`None`: off), [`ShadowStats::bytes`]: the maps
/// ([`ShadowSettings::map_bytes`], or the two 1 × 1 stand-ins while off) and the two uniform buffers.
fn held_bytes(settings: Option<&ShadowSettings>) -> u64 {
    settings.map_or(2 * DEPTH_TEXEL, ShadowSettings::map_bytes) + 2 * UNIFORM_BYTES
}

/// A single-level texture's bytes, as made: its texels across, down and through its layers, at its format's
/// size.
fn texture_bytes(texture: &wgpu::Texture) -> u64 {
    let size = texture.size();
    let texel = texture.format().block_copy_size(None).expect("an uncompressed format of one aspect");
    u64::from(size.width) * u64::from(size.height) * u64::from(size.depth_or_array_layers) * u64::from(texel)
}

/// The cascades' bounds passes' pipeline layouts (M6 S3), the squares' then the bounds', and their groups
/// over `textures`' first `cascades` layers: group 1 holds a cascade's layer at binding 2 for the squares, the squares at binding 3
/// for the bounds (`shadows.wgsl`). Group 0 is left out: it holds the array they read and draw into.
fn bounds_layouts(
    device: &wgpu::Device,
    textures: &ShadowTextures,
    cascades: usize,
) -> ([wgpu::PipelineLayout; 2], BoundsGroups) {
    let texture = |label, binding, sample_type| {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(label),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        })
    };
    let cascade = texture(SQUARES_PASS, 2, wgpu::TextureSampleType::Depth);
    let squares = texture(BOUNDS_PASS, 3, wgpu::TextureSampleType::Float { filterable: false });
    let layouts = [(SQUARES_PASS, &cascade), (BOUNDS_PASS, &squares)].map(|(label, layout)| {
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label),
            bind_group_layouts: &[None, Some(layout)],
            immediate_size: 0,
        })
    });
    let group = |label, layout, binding, view| {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout,
            entries: &[wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(view) }],
        })
    };
    let cascades =
        textures.layers[..cascades].iter().map(|layer| group(SQUARES_PASS, &cascade, 2, layer)).collect();
    let target = textures.squares.as_ref().expect("built where receivers classify");
    let groups = BoundsGroups { cascades, squares: group(BOUNDS_PASS, &squares, 3, target) };
    (layouts, groups)
}

/// The face pass's bind group layouts: group 0 the shadow uniforms, the cascades and the
/// comparison sampler (at `frame.wgsl`'s bindings 4, 5 and 7), group 1 the character buffer,
/// read-write, at binding 1 (`shadows.wgsl`).
fn face_layouts(device: &wgpu::Device) -> [wgpu::BindGroupLayout; 2] {
    let compute = wgpu::ShaderStages::COMPUTE;
    let maps = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("face shadow maps"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: compute,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: NonZeroU64::new(size_of::<ShadowUniforms>() as u64),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: compute,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 7,
                visibility: compute,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                count: None,
            },
        ],
    });
    let entries = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("face shadow entries"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: compute,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: false },
                has_dynamic_offset: false,
                min_binding_size: NonZeroU64::new(size_of::<GpuCharacter>() as u64),
            },
            count: None,
        }],
    });
    [maps, entries]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quality::{TierId, TierTable};

    /// The receivers' constants hold `CLOUD_SHADOWS` off until a load may storm (M6 V12 r4), and turn it on then
    /// only on a tier that casts it: a load that can't storm builds every receiver as before cloud shadows.
    #[test]
    fn cloud_shadows_wait_for_a_load_that_may_storm() {
        let casting = ShadowSettings { clouds: true, ..ShadowSettings::default() };
        let off = (override_constant::CLOUDS, 0.0);
        assert_eq!(casting.constants(&ShadowSwitches::SHIPPING)[3], off, "before a load declares a deck");
        assert_eq!(
            casting.casting_clouds(true, &ShadowSwitches::SHIPPING)[3],
            (override_constant::CLOUDS, 1.0)
        );
        assert_eq!(
            ShadowSettings::default().casting_clouds(true, &ShadowSwitches::SHIPPING)[3],
            off,
            "a tier without them"
        );
        assert_eq!(
            casting.casting_clouds(true, &ShadowSwitches::SHIPPING)[..3],
            casting.constants(&ShadowSwitches::SHIPPING)[..3],
            "the rest as they were"
        );
    }

    /// The phones, whose characters draw no maps, build their receivers without the maps' lookups; the desktop
    /// tiers' are built as before the constant.
    #[test]
    fn a_tier_without_character_maps_leaves_their_lookups_out() {
        for tier in TierTable::shipped().tiers() {
            let settings = tier.render_settings().shadows.expect("every tier casts");
            let constants = settings.constants(&ShadowSwitches::SHIPPING);
            let named: Vec<f64> = constants
                .iter()
                .filter(|(name, _)| *name == override_constant::CHARACTER_MAPS)
                .map(|&(_, value)| value)
                .collect();
            let phone = matches!(tier.id, TierId::MobileHigh | TierId::MobileLow);
            assert_eq!(settings.character_shadow, !phone, "{}", tier.id);
            assert_eq!(named, if phone { vec![0.0] } else { vec![] }, "{}", tier.id);
        }
    }

    /// A tier that reads the deck baked (M6 Y4b) builds its receivers with `CLOUD_DECK_MAP` from the start, a tier's
    /// constant beside `CLOUD_SHADOWS`; a tier that hashes, or casts no cloud shadows, builds them as before it.
    #[test]
    fn a_baked_deck_is_a_tiers_constant() {
        let deck_map = (override_constant::DECK_MAP, 1.0);
        let baked = ShadowSettings { clouds: true, deck: DeckShadow::Baked, ..ShadowSettings::default() };
        assert!(baked.bakes_deck());
        for clouds in [false, true] {
            assert!(baked.casting_clouds(clouds, &ShadowSwitches::SHIPPING).contains(&deck_map), "{clouds}");
        }
        let hashed = ShadowSettings { deck: DeckShadow::Hashed, ..baked };
        let without = ShadowSettings { clouds: false, ..baked };
        for settings in [hashed, without] {
            assert!(!settings.bakes_deck());
            let constants = settings.casting_clouds(true, &ShadowSwitches::SHIPPING);
            assert!(constants.iter().all(|(name, _)| *name != override_constant::DECK_MAP), "{settings:?}");
        }
        assert_eq!(ShadowSettings::default().deck, DeckShadow::Hashed, "a table without it hashes");
    }

    /// A tier that reads the lattice's table (M6 Y4c) builds its receivers with `CLOUD_DECK_TABLE` from the start, a
    /// tier's constant as Y4b's `CLOUD_DECK_MAP` is; a tier that hashes or bakes, or casts no cloud shadows, builds
    /// them without it.
    #[test]
    fn a_deck_read_from_its_table_is_a_tiers_constant() {
        let deck_table = (override_constant::DECK_TABLE, 1.0);
        let table = ShadowSettings { clouds: true, deck: DeckShadow::Table, ..ShadowSettings::default() };
        assert!(table.reads_deck_table() && !table.bakes_deck());
        for clouds in [false, true] {
            let constants = table.casting_clouds(clouds, &ShadowSwitches::SHIPPING);
            assert!(constants.contains(&deck_table), "{clouds}");
            assert!(constants.iter().all(|(name, _)| *name != override_constant::DECK_MAP), "{clouds}");
        }
        for settings in [
            ShadowSettings { deck: DeckShadow::Hashed, ..table },
            ShadowSettings { deck: DeckShadow::Baked, ..table },
            ShadowSettings { clouds: false, ..table },
        ] {
            assert!(!settings.reads_deck_table());
            let constants = settings.casting_clouds(true, &ShadowSwitches::SHIPPING);
            assert!(constants.iter().all(|(name, _)| *name != override_constant::DECK_TABLE), "{settings:?}");
        }
    }

    /// The table holds the value the hash gives each lattice corner, exactly, in the shader's order (M6 Y4c): the
    /// lattice of 4's corner `(x, y)` at `y × 4 + x`, the lattice of 8's at `16 + y × 8 + x`. So `storm`'s value noise
    /// read through it is the hashed noise bit for bit, here as on the GPU
    /// (`the_shaders_table_reads_the_hashed_body_bit_for_bit`).
    #[test]
    fn the_lattice_table_holds_the_hashs_values() {
        let table: Vec<f32> = clouds::lattice().into_iter().flatten().collect();
        assert_eq!(table.len(), 80);
        for (period, first, seed) in [(4u32, 0, clouds::SEED), (8, 16, clouds::SEED + 1)] {
            for y in 0..period {
                for x in 0..period {
                    let value = table[(first + y * period + x) as usize];
                    let hashed = (crate::sky::storm::hash(x, y, seed) >> 8) as f32 / (1u32 << 24) as f32;
                    assert_eq!(value.to_bits(), hashed.to_bits());
                    assert_eq!(
                        f64::from(value) * f64::from(1u32 << 24),
                        f64::from(value * (1u32 << 24) as f32)
                    );
                    assert!((0.0..1.0).contains(&value));
                }
            }
        }
    }

    /// A frame stages the window's texels only where the tier reads the deck baked (M6 Y4b, a fix after its review):
    /// a tier that hashes or reads the table stages the 3,328 bytes before them (3,312 before Y4b) of the buffer's
    /// 11,840, and a baking tier the 11,520 before the lattice's table, which no frame stages (M6 Y4c).
    #[test]
    fn only_a_baking_tier_stages_the_decks_texels() {
        let uniforms = ShadowUniforms::default();
        assert_eq!(uniforms.staged(true).len(), 11_520);
        assert_eq!(uniforms.staged(false).len(), 3_328);
        assert_eq!(
            ShadowUniforms::CLOUDS + 32,
            ShadowUniforms::DECK_BODY,
            "the deck's term, then its window"
        );
        assert_eq!(ShadowUniforms::DECK_LATTICE + 320, size_of::<ShadowUniforms>(), "the table last");
    }

    /// What each size of map asks of each device's limit, at the sizes on either side of it.
    #[test]
    fn maps_fit_a_device_by_their_whole_size() {
        let check = |resolution, character_resolution, character_shadow, limit| {
            let settings =
                ShadowSettings { resolution, character_resolution, character_shadow, ..Default::default() };
            assert_eq!(settings.validate(), Ok(()), "every case is in range");
            match settings.check_limit(limit) {
                Ok(()) => None,
                Err(RenderError::ShadowMapTooLarge { map, width, height, limit: reported }) => {
                    assert_eq!(reported, limit);
                    Some((map, width, height))
                }
                Err(other) => panic!("{other}"),
            }
        };
        let atlas = "character atlas";
        for (tile, limit, expected) in [
            (1024, 4096, None),
            (2048, 4096, Some((atlas, 8192, 4096))),
            (2048, 8192, None),
            (4096, 8192, Some((atlas, 16384, 8192))),
            (4096, 16384, None),
            // Four tiles across and two down: its width is what a limit stops.
            (128, 512, None),
            (256, 512, Some((atlas, 1024, 512))),
        ] {
            assert_eq!(check(256, tile, true, limit), expected, "tiles of {tile} on {limit}");
        }
        // An atlas that isn't drawn asks for nothing.
        assert_eq!(check(1024, 4096, false, 4096), None);
        // The cascades, a side each, with or without one.
        for character_shadow in [true, false] {
            assert_eq!(check(4096, 128, character_shadow, 4096), None);
            let too_large = Some(("cascades", 8192, 8192));
            assert_eq!(check(8192, 128, character_shadow, 4096), too_large);
        }
    }

    /// The memory row (M6 S1c) is every texture `ShadowTextures::new` makes for a tier, summed by hand here, and
    /// the two uniform buffers: the cascades' array (four cascades and the spot layer on the desktops, two
    /// cascades on the phones), the character atlas (its 1 × 1 stand-in on the phones) and, on the desktops, the
    /// refit map, which drawing refits whole (M6 S1b's `Whole`) leaves out.
    #[test]
    fn the_memory_row_sums_every_map_a_tier_makes() {
        const MIB: u64 = 1 << 20;
        let uniforms = 2 * size_of::<ShadowUniforms>() as u64;
        let layer = |side: u64| side * side * 4;
        let table = TierTable::shipped();
        let expected = [
            // (tier, the array, the atlas, the refit map)
            (TierId::DesktopHigh, 5 * layer(2048), 4096 * 2048 * 4, layer(2048)),
            // Desktop-Low draws its refits whole since the batch's top read the split there (M6 S1b).
            (TierId::DesktopLow, 5 * layer(1024), 2048 * 1024 * 4, 0),
            (TierId::MobileHigh, 2 * layer(1024), 4, 0),
            (TierId::MobileLow, 2 * layer(1024), 4, 0),
        ];
        assert_eq!(table.tiers().len(), expected.len());
        for (tier, (id, array, atlas, refit)) in table.tiers().iter().zip(expected) {
            assert_eq!(tier.id, id);
            let settings = tier.shadows;
            assert_eq!(settings.refit_bytes(), refit, "{id:?}");
            assert_eq!(settings.bounds_bytes(), 0, "{id:?}: no tier classifies yet");
            assert_eq!(settings.map_bytes(), array + atlas + refit, "{id:?}");
            assert_eq!(held_bytes(Some(&settings)), array + atlas + refit + uniforms, "{id:?}");
            // Whole refits build no map; the phones draw whole already.
            let whole = ShadowSettings { refit: CascadeRefit::Whole, ..settings };
            assert_eq!(whole.map_bytes(), array + atlas, "{id:?}");
        }
        let desktop = |id| table.tiers().iter().find(|tier| tier.id == id).expect("shipped").shadows;
        let (high, low) = (desktop(TierId::DesktopHigh), desktop(TierId::DesktopLow));
        assert_eq!((high.map_bytes(), low.map_bytes()), (128 * MIB, 28 * MIB));
        let whole = |settings| ShadowSettings { refit: CascadeRefit::Whole, ..settings }.map_bytes();
        assert_eq!((whole(high), whole(low)), (112 * MIB, 28 * MIB));
        // Classifying adds the bounds layer and the squares, which `bounds_bytes` counts.
        let classified = ShadowSettings { classify: true, ..high };
        assert_eq!(classified.map_bytes() - high.map_bytes(), classified.bounds_bytes());
        assert_eq!(classified.bounds_bytes(), 18 * MIB);
        // Off, the two 1 × 1 stand-ins.
        assert_eq!(held_bytes(None), 8 + uniforms);
    }

    /// Past any limit the atlas's size can't wrap around to one that fits, however it was asked for.
    #[test]
    fn an_atlas_past_every_range_stays_too_large() {
        let settings = ShadowSettings { character_resolution: u32::MAX / 2, ..Default::default() };
        assert!(matches!(settings.check_limit(16384), Err(RenderError::ShadowMapTooLarge { .. })));
    }
}
