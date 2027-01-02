//! Sapphire Sandbox, the engine test bed (milestone M0, spec §10).
//!
//! It runs the whole engine path on every platform: the SDL3 platform layer, the fixed 60 Hz
//! simulation on the engine clocks and ECS, time of day (`sapphire_world::tod`) resolving the
//! frame's look and the character's light rig, plain-data
//! [`FramePacket`](sapphire_render::FramePacket)s filled by
//! change-detecting extract systems, and the wgpu anime renderer's persistent scene, drawing the
//! cooked sample mannequin.
//!
//! What it draws is [`sapphire_stage`]'s, and its fights and their HUD `game_combat`'s and `game_ui`'s: a file
//! this page names that this crate doesn't have is one of theirs. This one is the bench and the goldens' host:
//! its command line (`options.rs`), its window loop (`app.rs`), captures, benches and dev panels, and what
//! mobile links.
//!
//! # Controls
//!
//! The default bindings are a `sapphire_input` document, `default_bindings.ron`, compiled into
//! the app (see `input.rs`), over `sapphire_controls`' combat bindings.
//!
//! | Input | Action |
//! |---|---|
//! | Left-drag, one-finger drag, right stick, arrow keys | Orbit |
//! | Wheel, pinch, triggers | Zoom |
//! | `Space`, gamepad South, double tap | Toggle world slow motion (perfect-dodge style, 0.2×) |
//! | `H`, gamepad East, long press (0.5 s) | 8-tick hitstop on the turntable |
//! | `P`, gamepad Start | Pause: the fixed steps stop, and the frame goes on |
//! | Android's Back, gamepad Back, `Backspace` | Pause, and while paused, leave |
//! | `P`, `Esc`, gamepad Start or East, a tap (while paused) | Resume |
//! | `Esc` | Quit (desktop) |
//! | `` ` ``, a still two-finger hold (1 s) | Show or hide the debug overlay (`dev` builds) |
//!
//! Combat's verbs (`sapphire_controls`' `combat_bindings.ron`) sit under these, so a source only
//! they bind reaches a tick: `J`, or gamepad West, is the light attack. A tick plays in the fight or the
//! recording a run stands (`--fight`, `--record`), and `dev` builds log each as it changes, as
//! `tick actions`. `--combat-input` takes the table's other rows away, leaving combat's bindings alone.
//!
//! # Development builds
//!
//! The `dev` feature links `sapphire_debug`, `sapphire_hot_reload` and `sapphire_livelink` (rule
//! R8), all of it behind `dev.rs`: the debug overlay, which sees platform events before the
//! game's input, applies its time and time-of-day controls before each fixed step and draws after
//! post; the cvar registry it edits, holding the sandbox's cvars (`cvars.rs`, compiled in every
//! build so they read their defaults), the renderer's quality cvars (`r.tier`,
//! `r.render_scale`, `r.dynamic_resolution`, `r.outline_distance`) and its debug view
//! (`r.debug_view`, M1 F5); hot reload (`reload.rs`, M1
//! A8), on by default on desktop: rewritten packs in the content root are remounted and their
//! changed assets replaced in place, edited WGSL rebuilds the renderer's pipelines, an edited
//! `default_day.ron` replaces time of day's timeline and an edited `default_light_rigs.ron` the
//! character light rig presets, all without a restart; and live link (`link.rs`, M1 A9), on by default on every
//! platform in the window and `--offscreen`, listening on the loopback interface (127.0.0.1:7811): `cargo xtask link`
//! pushes the same edits from the desktop (packs, sending only the assets that changed; the two
//! documents; WGSL sources), sets cvars and captures the next frame drawn, on a phone as on the
//! desktop. A capture, a bench or a contact sheet listens only where `--live-link` says (M6 line 51).
//! Without the feature none of it is compiled.
//!
//! # Arguments
//!
//! - `--version`: prints `Sapphire Sandbox 0.3.0` and exits before platform initialization, as `--help` does
//!   (0.1.0). The sandbox is never packaged, so it has no build number.
//! - `--frames N`: exit after N presented frames, for unattended runs; fails if they can't be
//!   presented in time.
//! - `--platform-smoke` with `--frames N`: check the visible window. Press on blue for white,
//!   background and resume (minimize and restore on desktop), then press on red for green.
//! - `--tier desktop-high|desktop-low|mobile-high|mobile-low`: the player's quality tier
//!   (`sapphire_render::quality`) instead of the one selected for the device. The `r.tier` cvar
//!   overrides it in `dev` builds, and a change makes a new renderer.
//! - `--render-scale <0.25..1>`: the player's base render scale instead of the tier's.
//! - `--upscaler bilinear|edge|metal-fx`: how a phone tier takes a frame below scale 1 to the output (M5 L14):
//!   `edge`, the tier's own, upscales along edges and sharpens after post's fused pass; `bilinear` reads it
//!   bilinearly in the fused pass, as the goldens from before the upscaler pin; `metal-fx` (`dev` builds) puts
//!   MetalFX's spatial scaler in the edge upscale's place, where the device has it. Changes nothing on a desktop
//!   tier, whose temporal AA upsamples.
//! - `--dynamic-resolution`: let dynamic resolution lower the render scale to hold the tier's
//!   GPU budget (off by default; `r.dynamic_resolution` overrides it).
//! - `--aa off|msaa|taa`: the antialiasing technique instead of the tier's (temporal AA on the
//!   desktop tiers, 4× MSAA on mobile ones; M1 R7): `msaa` is the tier's sample count or 4×,
//!   `taa` turns MSAA off. For comparisons and golden images.
//! - `--msaa off|2|4|8`: override the sample count the tier or `--aa` gives.
//! - `--shadows on|off`: the player's shadow setting (M1 R4); the tier's shadows without it. Off
//!   draws no shadow maps and compiles the shaders as they were before shadows, which the golden
//!   scenes from before them pin.
//! - `--character-shadows own|others`: whether characters receive the other characters' shadows
//!   (M5 L12, `ShadowSettings::others`), as the tier says by default (`others`). `own` keeps each
//!   character's shadow on the world alone, as before, for comparisons and the golden scenes from
//!   before it.
//! - `--received-maps <0..4>`: the most of those shadows a character reads from the casters' maps
//!   (M6 P1, `ShadowSettings::received_maps`), the rest from their capsules, as the tier says by
//!   default (2 on both desktop tiers, 0 on the phones, which draw no maps). `4` on Desktop-High is
//!   the frame before the cap, for the `received-slots` probe's before.
//! - `--spot-shadows on|off`: whether flagged spot lights cast shadows (M5 L16,
//!   `ShadowSettings::spots`), as the tier says by default (`on`: 4 on Desktop-High, 2 on
//!   Desktop-Low, none on phones). `off` compiles the local lights' loops as before them, for
//!   comparisons and the golden scenes from before them that move.
//! - `--shadow-cache turns|kept|held`: how the cascades are kept from frame to frame (M5 D8,
//!   `ShadowSettings::cache`), as the tier says by default. `kept` draws a cascade again only once
//!   its fit or something in it changed, the same depth as drawing it; `held` holds a cached
//!   cascade's fit too until the view has moved a 64th of its width. `turns` draws each on its turn
//!   whatever it holds, as before, for the bench's before and the golden scenes from before that move.
//! - `--shadow-refit whole|split|balanced`: how a held cascade takes a new fit (M6 S1b, `ShadowSettings::refit`),
//!   as the tier says by default (`balanced` on Desktop-High since M6 S1f's probes, line 78; `whole` on the other
//!   tiers). `whole` draws its map again on the frame it takes the fit, as before; `split` draws it over two frames
//!   into a second map while receivers read the old one; `balanced` splits the foliage field's and terrain's casters
//!   between the halves too. The `cascade-refit` and `cascade-refit-balanced` probes' arms.
//! - `--caster-cull fit|view`: what the cascades drawn fresh cull their casters to (M6 S1g,
//!   `ShadowSettings::caster_cull`), as the tier says by default (`view` on every tier). `fit` culls by their fits
//!   alone, as before; `view` to the receivers the view can see, every texel a receiver reads written alike. The
//!   `caster-cull` probes' arms.
//! - `--deck-shadow hashed|baked|table`: how the receivers read the storm deck's body under its shadow (M6 Y4b,
//!   `ShadowSettings::deck`), as the tier says by default (`table` on every tier that casts it, since M6 Y4c):
//!   `hashed` hashes its eight lattice points a pixel, `table` reads their values from a table in the shadow uniforms
//!   into the same arithmetic (the hashed body bit for bit), and `baked` reads the body from a window kept about the
//!   camera there, within a few thousandths of the key light of the hash. The `deck-shadow` probe's arms; nothing on a
//!   tier that casts no cloud shadows.
//! - `--sky-interval <frames>`: the sky cube's face drawn every so many frames, 1 to 60 (M6 W4b,
//!   `SkySettings::cube_interval`), as the tier says by default: the `sky-rate` probes' arms.
//! - `--sky-deck-skip on|off`: whether the sky skips its layers in a 2 × 2 quad a storm deck covers whole (M6 W4c,
//!   `SkySettings::deck_skip`), as the tier says by default (on on every tier): the same frame to the byte either
//!   way, the `sky-deck-skip` probe's arms.
//! - `--light-latch off|<frames>`: the fewest frames between two steps of the quantized key light
//!   the shadows take (M6 S1, `ShadowSettings::light_latch`), instead of the tier's, the tier's bound
//!   in slope steps kept. `off` takes every step on its frame, as before the latch, for the
//!   `light-latch` probe's before.
//! - `--ao off|capsule|full`: the player's ambient occlusion setting (M1 W5); the tier's without
//!   it. `capsule` is capsule AO from the characters' bodies alone, `full` adds GTAO (the
//!   tier's, or the desktop tiers' on Mobile-Low), and `off`, which the golden scenes from before
//!   W5 pin, compiles the environment shader as it was before ambient occlusion.
//! - `--shed gtao|cirrus|wind-level|sky-face-rate|bloom-level`, repeatable: an optional pass the
//!   tier goes without (`sapphire_render::quality::OptionalPass`), after `--ao`, built so from
//!   the start: one step of what the tier draws, and nothing where it draws none.
//! - `--rung <0..8>`: hold the tier's thermal ladder this many rungs down (`r.rung`, M4 T2;
//!   `tiers.ron` lists each tier's rungs): its scale, its passes shed in place and its frame-rate
//!   cap, whatever the heat. The golden scenes `tier-*-rung-*` draw each rung.
//! - `--spin <radians per second>`: the turntable's speed (default 0.35), for edges in motion.
//! - `--vfx arc|hit|dust|duel|mesh-*|decal-*|distort-*|forces|events`: plays `sapphire_vfx`'s shipped effects at fixed ticks around the
//!   character (M2 E2; the `vfx` module): a sword arc each second, one that strikes with a spark
//!   and a hitstop, dust on the ground, or a duel's worst moment held still, as the bench's load.
//!   They play around the world's origin, where every stage but `--look-dev street` stands its
//!   character. `mesh-scroll`, `mesh-erosion` and `mesh-flipbook` play an effect mesh each second (M5 L5): a
//!   scrolling slash arc, an eroding dome and a flipbook card; `mesh-one` and `mesh-eight` keep one or four
//!   slash arcs of two meshes each playing, as the bench's load. `decal-slope` lays a telegraph filling
//!   toward its strike and a scorch on the slope of `--ik-ground slope` (M5 L7); `decal-one` and
//!   `decal-full` keep one telegraph, or as many telegraphs and scorches as the tier's cap, on the ground, as
//!   the bench's load.
//!   `distort-shockwave` lands a heavy's scorch behind the character each second, its shockwave bending the
//!   paving (M5 L6), and `distort-haze` one at the start, its haze shimmering over the burn; `distort-one` and
//!   `distort-full` keep one landing, or the tier's cap of bends, playing, as the bench's load.
//!   `forces` plays the particles' forces and ground (M6 N2) in a breeze: embers drifting through a noise,
//!   sparks bouncing on the floor and a charge's motes spiralling in. `events` plays the particles' events (M6 N3):
//!   sparks bursting into embers as they die, and debris that flashes as it leaves and puffs dust where it lands.
//! - `--lights`: place three colored local lights around the character.
//! - `--street-lamp`: place a warm street lamp high in front of the character, a spot light
//!   flagged to cast a shadow (M5 L16), as the spot shadows' golden scenes do at night.
//! - `--skinned`: place a procedural skinned and morphed stalk, swaying, beside the character
//!   (compute skinning, M1 R2).
//! - `--swatches`: place three spheres on the character's other side that show the anime
//!   character shader's diffuse modes over cooked maps (ramp mode, ramp mode with a subsurface
//!   mix, three bands; M1 C1).
//! - `--materials`: place the material layer samples on the character's right (M1 C7): spheres
//!   of lacquer (a crisp highlight), gold (a tinted matcap and the reflection add), leather (a
//!   multiplied matcap, a GGX highlight) and a suit with breathing light lines, and a leg in a
//!   thigh-high stocking.
//! - `--camera-rim <share>`: give every light rig preset a camera rim taking this share of the
//!   rim's gating, from behind the character on the camera's right and above (M1 C8), so the rim
//!   stays on the silhouette however the rig folds the key; `--rim-rig folded` shows it. The share holds under
//!   every weather, so 0 draws none in a storm, where the shipped presets would (M6 W24).
//! - `--shade-hue <r>,<g>,<b>,<share>`: key characters' shadow sides to keep this linear RGB hue
//!   by this share of their light, all day (M1 C8), into the day the scene runs on.
//! - `--two-sided`: place the two-sided garment samples on the character's left (M1 C8): a
//!   collar, a skirt and a twisted ribbon, each one-sided (the insides culled) beside two-sided
//!   (the insides shaded as the side the camera sees). Exclusive with `--swatches`.
//! - `--fade <0..1>`: draw the characters at this opacity through the proximity fade's dither
//!   (M1 C7), which temporal AA resolves into a blend and MSAA covers as a share of samples.
//! - `--proximity-fade`: fade the characters as the camera comes within half a meter of their
//!   bodies (M1 C7; `sapphire_world::fade::ProximityFade`'s defaults).
//! - `--dissolve <0..1>`, `--emission-scale <scale>`, `--flash <r>,<g>,<b>`: drive the
//!   characters' materials (M5 L11, `sapphire_render::MaterialDrive`): dissolved this far, their
//!   emission scaled, a linear flash added over them.
//! - `--glass`: place the see-through and glass samples on the character's left (M5 L11): a
//!   glass lens and a tinted veil, each a band of a sphere between opaque caps. Exclusive with
//!   `--two-sided` and `--swatches`.
//! - `--faces`: show the face look-dev rig instead of the character: rows of the face test head,
//!   each a character lit by a key light of its own from an angle in its head space (a yaw sweep
//!   across both sides, top light), and two with blush and gloom (M1 C3).
//! - `--face-layout lights|hair|highlights|turn|gi|gi-clamped|eyes|eyes-turned|gaze|blink|backlit|edges` (with
//!   `--faces`): the face rig's heads (M1 C5): the lights above (the default); keys around the
//!   front and above, for the bangs' shadow on the face; heads nodding under one key, for the
//!   hair's highlights; heads turning and nodding from the camera, for the eyes and brows through
//!   the bangs. Then the GI layouts (M1 C2): heads turned and nodding every way, two in gloom, lit
//!   by the default light rig preset's stylized GI alone, the key light off and the GI raised
//!   four-fold (`gi`), or the same with its HSV clamp's ceilings pulled down into the GI's range
//!   (`gi-clamped`). Then the eyes' layouts (M1 C6), framed close on the eyes: one head facing the
//!   camera, one turned to three-quarter, heads looking around, and lids half closed and closed.
//!   Then keys from behind the heads (`backlit`, M1 C8), for light through thin hair. Then the
//!   anti-aliased face (`edges`, M6 C6): the head whose face map reads 512² masks with
//!   anti-aliased edges, under keys from three angles on its right.
//! - `--hair-shadow-softness <meters>`: soften every face material's bangs' shadow to an edge
//!   this wide (M1 C8), as it loads: the face rig's heads (`--face-layout hair` shows it) and the
//!   look-dev character.
//! - `--hair-transmission <strength>`: light every hair material through by this strength
//!   against a back light (M1 C8), as it loads: the face rig's heads (`--face-layout backlit`
//!   shows it) and the look-dev character.
//! - `--rim-rig angles|backlit|folded`: show the rim look-dev rig instead of the character: a row
//!   of it before dark and bright panels, each figure lit from its own angle around it, from the
//!   front round to behind (`angles`) or from behind at several heights (`backlit`; M1 C5), or
//!   from behind through the gameplay rig's limits, which fold the keys round toward the camera
//!   (`folded`; M1 C8).
//! - `--environment`: place the character in the courtyard, the environment shader's test scene
//!   (rolling ground, boulders, a colonnade, a wall and paper lanterns in environment materials;
//!   M1 W4), seen from farther back, with fog cards (mist across the valley, haze among the
//!   pillars; M1 W3) unless `--fog off`.
//! - `--foliage grove|backlit|ground|field|proxies`: plant two trees, three bushes and patches of grass in the
//!   courtyard (implying `--environment`), drawn by the foliage shader in a breeze (M1 W6), and
//!   show the grove whole, the big tree against the key light (light through its leaves), or the
//!   grass and a bush up close; `field` adds a bed of grass and places them all in the foliage field
//!   (M6 G2a), seen as the grove is; `proxies` stands the same with its trees cooked with levels and a canopy
//!   proxy (M6 G3), seen from 30 m off, their shadows as the cascades draw them.
//! - `--wind <0..4>`: the wind's strength instead of `--foliage`'s breeze of 1; 0 is calm.
//! - `--wind-volumes <0..8>`: that many of the wind field's local volumes (draughts, vortices and
//!   bursts over the grove, M6 Y1), as many as the tier's CPU takes; the GPU loops over as many
//!   as its tier's `wind.volumes`. A bench's switch between none and the field's most.
//! - `--wind-volumes-follow`: those volumes ride on the camera, about the ground under it, so the
//!   walk's nearest plants stand in them (M6 Y1c, the `wind-volumes` probe's worst arm).
//! - `--local-air off|vertex|root`: whether and where foliage sways in the wind field's local air
//!   (M6 Y1), instead of the tier's (at each vertex where the GPU takes volumes, off on
//!   Mobile-Low). Golden scenes made before the field pin it off; `root` is the Y1 row's
//!   kill-line fallback.
//! - `--grass-trail on|off`: whether grass reacts to bodies and blasts (M6 W15b, grass's
//!   interaction buffer; the tier's, on, by default). Golden scenes made before it whose
//!   characters walk in grass pin it off; the `grass-trail` probe's two arms.
//! - `--snow-press on|off`: whether bodies press deep snow (M6 V8a, a channel of that buffer,
//!   made only where the load may lay a cover; the tier's, on but on Mobile-Low, by default).
//!   Snow on the ground draws the trenches it holds (M6 V8b), and `off` draws none; the
//!   `snow-press` probe's two arms.
//! - `--cover-lattice window|hash`: where the snow and sand patches take their lattice's values (M6 V5e,
//!   `CoverSurfaceSettings::lattice`), as the tier says by default (`window` on Mobile-High, `hash` on the other
//!   tiers since the window's kill line at line 78): `window` reads them from a window about the camera in deep
//!   snow's buffer, made where the load may lay a cover, and `hash` hashes four corners a covered pixel, the same
//!   pixels to the bit. The arms that price the window on the `weather-cover` and `day-snowy-night` probes.
//! - `--press-refill rect|whole`: what the press's refill takes each frame (M6 V8d,
//!   `SnowPressSettings::refill`; the tier's, `whole` since the rectangle's kill line at line 78, by default): the
//!   texels that can change (`rect`), or the whole square as before V8d, the press the same bit for bit. The
//!   `snow-press-lean` and `day-snowy-night` probes' arms.
//! - `--probes`: the courtyard with its arcade (a gateway through the wall and a roofed loggia
//!   along it), lit by the ambient probe grid the cooker baked for both (M1 W5) in place of the
//!   ambient hemisphere, seen through a longer lens turned to the arcade. Implies
//!   `--environment`.
//! - `--look-dev wide|hero|sky|street|face|enemy|body|full|down`: the look-dev town (M1 X1, `lookdev.rs`): pixiv's
//!   VRM sample in place of the mannequin, held standing in a Jinzhou-style town square of the
//!   assembly's parametric buildings in the environment family, with its fog cards and lamps,
//!   every landed feature on, seen from an authored shot: `wide` across the square, `hero` a
//!   three-quarter shot of the character, `sky` low and looking up past the character, `street`
//!   the character standing in the street out of the square, `face` a close-up of the face and
//!   shoulders, `body`
//!   the whole character for reading a move (M2 O3, the `lookdev-move-*` golden scenes). A
//!   scene of its own, not a `--stage` layout: it replaces the character and the ground under
//!   it, so `--stage`, `--environment`, `--probes`, `--foliage`, `--outline-row`, `--faces`,
//!   `--rim-rig` and `--hard-edges` can't join it. `--time-of-day` and `--day-length` run its
//!   day; `--view`, `--fov` and `--zoom` adjust the shot. The golden scenes
//!   `lookdev-town-day`, `-hero`, `-golden`, `-blue` and `-night`, `lookdev-street-night` and
//!   `lookdev-face` show it. `--day <file>` and `--light-rigs <file>` run its town on those documents in place of
//!   its own day and light rigs (M6 T15a): an edited day, as the editor's look pane shows it. The stage stands by
//!   its one path, `sapphire_stage::lookdev::stand_with`, which the pane stands too, and the other flags apply where
//!   it leaves them (`offscreen::Flags`).
//! - `--model <mesh>[:<clip>[@<tick>]][+<preset>]` requires `--look-dev`. Use the `enemy` shot to inspect
//!   a skinned mesh at scale 1. Supply asset IDs for the mesh and optional clip. Without a clip it stands
//!   in its rest pose. A VRM can add an expression preset, for example `+aa`.
//! - `--shafts-look <strength>,<length>[,<r>,<g>,<b>]` overrides the scene's light shafts. Strength and
//!   length must be positive. Length is at most one frame height. The optional linear tint uses
//!   nonnegative components and defaults to white. The tier must support shafts.
//! - `--ui-game <stem>`: one of the game's screens (M3 U7, `content/ui/<stem>.ui.ron`: `title`, `pause`,
//!   `settings`, `character`, `dialogue` or `hud`, `boot`, the boot screen, M4 H2, and `boot-update`, it
//!   downloading an update, M4 P4) on its sample model over
//!   whatever the scene draws, as the `game-*` goldens show them. Hot reload and live link's `push_document` take edits of its document.
//!   `--ui-locale <tag>` picks its language (`en`, by default, or `ja`), `--ui-scale <scale>` its pixels per
//!   point, and `--ui-pseudo` turns on pseudo-localization. It opens at the clock's start: `--ui-time
//!   <seconds>` is the one time it's shown at, a capture's being byte-stable, and `--ui-walk
//!   up,down,left,right,confirm` the focus steps taken as it opens. Input is `game_app`'s, so none reaches it
//!   here. With `--hud` both draw from one atlas, the HUD over the screen. `--ui-plain` stands a flat color
//!   behind it, so a capture doesn't move with the scene. `character` holds the 3D inset (M3 U6), which the
//!   sandbox stands a showcase of the character for: `--ui-turn <across>` turns it as a drag across that
//!   share of its width would, and `--ui-spin <across>` turns it that much more each frame of a bench, so it
//!   draws every frame. `--ui-dialogue [<name>:]<lines>`, with `--ui-game dialogue`, puts the panel on
//!   `content/dialogue/<name>.dialogue.ron`'s cooked conversation that many lines in, in place of its
//!   sample (M3 Q2b, Z5e); with no name, the Lantern Ward guide's. `--ui-text normal|large|larger` sets the
//!   player's text size, and `--ui-subtitle <size>:<background>` (`small` to `larger`, `off` to `solid`),
//!   with `--ui-game hud`, has the sample say a cutscene's line in subtitles of that look (M4 A2), or with
//!   `:fight` after it two of a fight's voice lines at once, stacked (M4 A8). `--ui-under <screen>[,<screen>...]`
//!   opens those screens under it, the bottom first, each on its sample, as the game stacks settings over the
//!   pause (M6 F7's probe, three deep).
//! - `--hud fixed|live`: the combat HUD (`hud.rs`, M2 I2) over whatever the scene draws. `fixed` is
//!   one frozen frame on a made-up clock, a hit landing with both thumbs down, as the `hud-*` golden
//!   scenes capture it; `live` runs the touch zones on real touches, with a stand-in for gameplay,
//!   and logs what they do.
//! - `--hud-insets <left>,<top>,<right>,<bottom>`: what the device covers, in points, in place of
//!   the window's safe area: to try a notch on a frame that has none.
//! - `--hud-scale <scale>`: pixels per point in an offscreen frame (3 for a phone's capture), the
//!   player's UI scale on top of the display's in a window. 1 without it.
//! - `--display-scale <scale>` and `--no-touch-controls` (with `--game` or `--hud`): the screen an offscreen
//!   frame stands for (M4 S5, `game_ui::hud::OffscreenDisplay`): its pixels per point, under the player's
//!   and `--hud-scale`'s, for the game's menus and HUD alike, and a desktop's or a pad's HUD, which shows no
//!   on-screen controls. `cargo xtask store-shots` draws each store's screenshots so.
//! - `--hud-paused`: draws the pause's veil and mark, to look at them in a capture, which has no input
//!   to pause it.
//! - `--hud-energy <share>` (with `--hud fixed`): the fixed frame's player has an ultimate (M3 Q3c), its
//!   energy meter this full, 0 to 1, and ready at 1: the meter and the ultimate's button draw.
//! - `--display-text latin|japanese`: a title in the display chain's face at 12, 24, 48 and 96 points
//!   over the frame, 360 points tall (`display_text.rs`, M3 U8): the smaller two from the glyph pages,
//!   the larger two from the face's cooked field. The golden scenes `display-text-latin` and
//!   `display-text-japanese` show it, at one and three pixels to the point. Not with `--ui-game`, since the
//!   two would write their glyphs over each other's.
//! - `--game title|new-game|continue` (with `--capture`): the game's own show, as `game_app` stands it, on the
//!   flow the content names (M3 G1, `game_flow::capture`): its title, or past it as that row would, with no
//!   save kept. `--capture-ticks` frames, a tick each, and `--size`. It takes the quality settings (`--tier`,
//!   `--render-scale`, `--shadows` and the like), `--shadow-cache`, `--local-air` and `--spring-wind`. Any
//!   other flag about the scene or the frame is refused, `--aa` and `--msaa` too: the tier owns antialiasing.
//!   `--game-photo` opens photo mode over the paused fight before the last frame (M6 W18), as the pause's row
//!   does. The fight must be open 20 frames before capture, as in the `game-photo-mode-*` goldens.
//! - `--progress <file.ron>` starts `--game` with a Progress document in a scratch save directory.
//!   Required for `--game continue`. For example, `--game continue --progress saved.ron --capture gate.png`.
//! - `--game-forward` holds forward once the run stands until a timeline plays. `--game-language en|ja`
//!   sets the player's language for the capture. Both require `--game` with `--capture` and work without `dev`.
//! - `--ui-version <label>` (with `--ui-game` or `--game`): the title's version label, in place of this build's
//!   (`v0.1.0`), so a golden of the title stays still when the version moves (0.1.0). Empty shows none.
//! - `--clip <name>` (with `--look-dev` or `--arena`): plays that clip on the character instead of holding it,
//!   looping (M2 N2, `animate.rs`). A name is what a clip's source calls it among those the packs hold for the character (M3 S3), or any clip's
//!   asset ID. Each `--capture-ticks` is a fixed point of it, and `--bench` measures it.
//!   `--clip-in-place` leaves its root motion out, for a shot that frames the character close. The
//!   golden scenes `lookdev-strike-*` and `lookdev-clip-*` show it.
//! - `--face <preset>[:<weight>]` and `--face-mouth <openness>` (with `--look-dev`, and no `--clip` or
//!   `--graph`): the held character's face through its face layer (M5 C5, `sapphire_anim::face`), a VRM
//!   expression preset at a weight (1 if it doesn't say) and a mouth open from 0 to 1, settled. The golden
//!   scenes `face-*` show it. `--face-said <sound>@<ms>` (M6 A24), in place of `--face-mouth`, gives the mouth
//!   a voice sound's cooked curve says that far into it, a line's take by its asset ID, read from the voice
//!   packs with no device: the golden scenes `lookdev-face-said-*` show one line in each language.
//!   `--face-curve <preset>[:<weight>]` (M6 A23) shows a preset as a timeline's face curve drives it, which
//!   leaves the mouth to the line where `--face`'s VRM override turns it down: `lookdev-face-curve-said` smiles
//!   through the English line. `--face-custom <name>[:<weight>]` (M6 A21) shows one of the rig's custom
//!   expressions so, by its VRM name: the look-dev character's `starEyes` and `blush` bind materials rather
//!   than morphs, which the golden scenes `face-eyes-swap-*` and `face-blush-*` show on each tier.
//! - `--blade on|off` (with `--look-dev` or `--arena`): the player's sword in the character's right
//!   hand (M2 O3, `blade.rs`), placed by the hand's joint each frame at the `blade` socket its hit
//!   volumes bake from. On for `--look-dev body` and `--fight`, off otherwise, so no older scene draws
//!   one.
//! - `--springs on|off` (with `--clip` or `--graph`): runs the character's spring bones or not, on by default
//!   (M2 N5). Scenes that don't show them pin them off; `lookdev-strike-springs-*` and
//!   `lookdev-clip-run-springs` do.
//! - `--spring-floor on|off` (with `--clip`, `--graph` or `--arena`): lays springs and cloth on the ground
//!   the feet's IK probes find, on by default (M5 C2). Scenes from before it whose springs touch the
//!   ground pin it off; `lookdev-death-back-springs` shows it.
//! - `--spring-wind on|off` (with `--clip`, `--graph`, `--arena`, `--zone` or `--game`): leans hair and cloth
//!   into the frame's wind field by each chain's wind response, on by default (M6 Y3). Off is the path from
//!   before the wind, to the bit: scenes from before it whose springs stand in a breeze pin it off;
//!   `lookdev-idle-gust` shows it, and `fight-springs-wind`'s calm arm prices it.
//! - `--spring-interval <ticks>` (with `--arena`): solves a fight's characters' clothes' clearance every `ticks`
//!   ticks near the camera, close-ups too, in place of the tier's (M6 B9, `ClearanceQuality::interval`:
//!   Desktop-High's 2 past its close-ups since M6 J1b, Desktop-Low's 4 and the phones' 8 since M6 J1), for
//!   J1's probe of a coarser interval: `--spring-interval 1` is `ClearanceQuality::FULL`, Desktop-High's
//!   before J1b. Presentation only, as the springs are.
//! - `--spring-close <meters>` (with `--arena`): out to where that clearance solves every frame, after
//!   `--spring-interval` (M6 J1, `ClearanceQuality::close`): `--spring-interval 2 --spring-close 4` is
//!   `ClearanceQuality::DESKTOP_HIGH`, the band J1's probe priced against every tick and Desktop-High's
//!   own since M6 J1b.
//! - `--spring-entry seed|chain|settle` (with `--arena`): how a fight's characters' springs enter (M6 J1,
//!   `SpringEntry`): seeded, as the desktops do; seeded but solving the garment, its axes and the strands on
//!   a reset's frame, as the phones do; or settled by solving the clothes' clearance whole on the entry's
//!   frame and again on the first tick of its interval, as before J1. A cut-in's stand always settles.
//! - `--spring-schedule shipped|j1|chain|split` (with `--arena`, `dev` builds): how a fight's clothes'
//!   clearance spreads a solve over its interval (M6 J1b, J1c, `ClearanceSchedule`): as the tier ships, by
//!   measured costs with a cut's interval spread at a cut's costs; as J1 did, to the bit, for
//!   `fight-springs-worst`'s control; with the phones' chain whole on the entry's tick, as Mobile-High ships;
//!   or over the entry's tick and the next with the shirt's strands first, as Mobile-Low ships, for
//!   `fight-springs-chain`.
//! - `--spring-search shipped|full|check` (with `--arena`, `dev` builds): how a fight's clothes' clearance
//!   searches a strand's turns (M6 J1d, `ClearanceSearch`): as every tier ships, measuring once and only what
//!   can win; every turn measured whole, as J1c searched, for `fight-springs-search`'s control; or both on
//!   every update, an untimed check that counts any update whose two differ in a bit (`clearance search
//!   misses`). Every arm draws the same frames.
//! - `--anim-levels on|off` and `--anim-jobs on|off` (with `--arena`): whether a fight's crowd is posed less
//!   often far off and not at all out of sight, and whether it's posed in jobs, both on by default (M5 C1).
//!   Neither moves anything the simulation reads; the fight bench's animation rows compare them.
//! - `--ambient on|off`: whether a zone's ambient characters stand about its posts and walk its walks, on by
//!   default (M5 C10). Presentation alone: nothing the simulation reads moves. Scenes from before them in a
//!   zone that has them pin it off; `zone-hub-people-*` show them. `--mount <pack>` (repeatable) mounts a pack
//!   beside the scene's own: the bench district's crowd is the proving hub's cast, in `zone_proving_hub`.
//! - `--world-effects on|off`: whether the world's own effects, a zone's placed ones among them, step and draw,
//!   on by default (M6 N9). Off, neither: `nature-storm-effects`' arm that prices them.
//! - `--wading on|off` (`dev` builds): whether a character on its feet in water rings it about its legs, leaves a
//!   wake behind it and splashes stepping or landing in, on by default (M6 H6b). Off, the frame before it exactly:
//!   the `water-interaction` probes' arm, for their measure only.
//! - `--shedding on|off`: whether the zone's trees shed their leaves and petals near the camera, in the wind and at a
//!   blow, on by default (M6 G5). Off, the frame before them: the older scenes of the nature zone pin it, and it's
//!   the `falling-leaves` probe's arm.
//! - `--caustics on|off`: the sun's caustics on the bed through the water and, with the camera under it, on
//!   everything there, and the picture's wobble there: the tier's by default (M6 H4). Off, the frame before them:
//!   older scenes that show water pin it, and it's the `water-caustics` probes' arm.
//! - `--precipitation on|off`: whether the weather's precipitation (every kind) falls, on by default (M6 W6).
//!   Off takes what falls (the drops, the characters' share and the prints' fill) and keeps the shelter: older
//!   scenes whose weather rains pin it, and the `precipitation` probe's arm.
//! - `--precipitation-kinds all|rain-snow`: which kinds fall and how (M6 Y5). `all`, the default, draws hail and
//!   dust, the tier's far sheets and its curl; `rain-snow` is W6's draw to the instruction: older scenes that rain
//!   or snow pin it, and the `storm-precipitation` probe's arm. `--far-sheets off` (`dev` builds) draws no sheet.
//! - `--sheet-streaks table|hash`: where the far sheets' streaks take their columns' draws (M6 Y5e,
//!   `PrecipitationSettings::sheet_streaks`), as the tier says by default (`hash` on every tier, since the table's
//!   kill line at line 78): `table` reads them from the kind's table, `hash` hashes them at every pixel as before Y5e,
//!   the same frame to the byte either way. The `precip-sheets-storm` and `day-storm` probes' arms.
//! - `--wet-characters on|off`: whether the weather wets the characters, dusts them with snow and soaks them below
//!   a waterline, on by default (M6 W9). Off, every character dry, the frame before it exactly: older scenes whose
//!   weather falls on a character pin it. The branch stays compiled in; `--measure-no-wet-characters` compiles it
//!   out.
//! - `--cold-characters on|off`: whether the cold shows on the characters, on by default (M6 Y7): in `Cold` and
//!   `Freezing` air the nearest within 12 m breathe among the world's effects, and frost gathers on their dusting
//!   under the open sky. Off, neither, the frame before it exactly: older scenes whose cold air holds a character
//!   pin it, and the `cold-characters` probe's arm.
//! - `--froxels on|off`: froxel fog in every zone (on) or in none (off), on a tier with it, the desktops' (M6 V14a,
//!   `sapphire_render::froxels`); unsaid, as each zone's presentation says. On lights the goldens' `froxel-*`
//!   scenes in zones that don't opt in, and both are the `froxel-fog` probe's arms.
//! - `--froxel-sun-share <0..1>`: froxel fog's sun share, the share of the fog's in-scatter its grid lights by the
//!   sun through the shadow cascades (so a caster's shadow darkens the air from every angle), in place of the
//!   zone's (M6 V14a, `ZoneFroxels::sun_share`); unsaid, the zone's, 0 where it doesn't opt in. The
//!   `froxel-shafts-*` goldens give it.
//! - `--froxel-lookups on|off`: whether the effects and the rain drawn over froxel fog's grid look it up, adding back
//!   the light in front of them for the share they cover (on, unsaid), or not (off, as before M6 V14b): the
//!   `froxel-lookups` probe's `lookups-off` arm.
//! - `--spring-turns <n>` (with `--clip` or `--graph`): the character takes its springs' turns among `n`, as a
//!   party member off the field does (M5 C2), so a capture shows a waiting character's chains.
//! - `--playable <name>` (with `--look-dev`): the character draws as the playable kind this build holds as
//!   `<name>.playable.ron` rather than the heroine (M5 C4): `hero` is Aster, whose skirt the golden scenes
//!   `lookdev-cloth-*` show. `--graph turn` runs and turns sharply round at tick 40.
//! - `--look <n>` (with `--capture`, `--bench` or `--contact-sheet`): the character's playable kind wears its `n`th
//!   look, counting from 1 in the order its document lists them (M6 W19): the heroine's first is `dusk`, which the
//!   golden scene `lookdev-look-dusk` shows beside `lookdev-look-own`, and her second `hip_blade`, the sword worn at her
//!   hip on her hips' joint (M6 W19b, `lookdev-look-hip-blade`). 0 is its own.
//! - `--contact-sheet <clip> <png>`: the clip at evenly spaced ticks, from the front and the side, as
//!   one image (M2 O2, `contact_sheet.rs`). A mode of its own, like `--capture`. `--sheet-cells <n>`
//!   and `--size <cell>` set the grid, `--sheet-ticks <a,b,..>` and `--sheet-views <yaw,yaw,..>` name
//!   what it draws, and `--zoom <factor>` pulls back for a clip that travels.
//! - `--party` (with `--arena` and a fight of the `party` scenario, or `--fight`): the player is whoever of
//!   the party is on the field, in that member's recolor (M2 G7, `party_looks.rs`). The golden scenes
//!   `arena-party-second` and `arena-party-third` show it.
//! - `--arena`: the combat stage (M2 O5, `arena.rs`): the look-dev town's square on its own day,
//!   as a place to fight: the character at the player's spawn point and the enemy at the enemy's,
//!   on the cooked colliders of `content/arena/square.colliders.ron`, seen by `sapphire_camera`'s
//!   director. `--arena-shot follow` is a plain fixed follow instead, which the golden scenes pin,
//!   and `over` looks straight down on the square. `--debug-draw colliders` draws the colliders over
//!   it all. With `--replay <arena replay>` the actors follow the replay, and `--record <file>
//!   --scenario arena` plays one by the bindings, in a window. It's a scene of its own: it can't join
//!   `--look-dev` or anything that can't. The golden scenes `arena-day`, `arena-golden` and
//!   `arena-replay` show it, and `arena-fight-telegraph`, `arena-fight-hit`, `arena-fight-cut` and
//!   `arena-fight-slash` a fight with the enemy.
//! - `--fight` (with `--arena`): player against brain with no file (M2 G6, `combat.rs`), each on its
//!   graph and its IK, the player with its sword. Add `--cues` and `--hud live` for the rest. In a window
//!   whoever's there plays it on combat's bindings alone, as with `--combat-input`, and it starts over
//!   4 s after someone falls, or on `R` or the d-pad's down. With `--script <name>` and `--capture`,
//!   `--bench` or `--offscreen` a script plays it, down the same path, for agents; each fight's log line
//!   says how it went.
//! - `--timeline <uuid>` (with `--arena`, on the director's shot): plays this timeline's presentation from the
//!   first frame, its shots in the arena's own space (M3 Q1).
//! - `--zone-blocks` (with `--arena` and `--replay`): stands the replay's zone in the square as stone
//!   blocks, its box colliders, for look-dev (M6 A16b). The traversal course is a zone code builds, so
//!   its replays (`tests/replays/course-*.sreplay`) set up only in a `dev` build. The golden scenes
//!   `traverse-climb`, `traverse-mantle` and `traverse-glide` show it, in the development sandbox.
//! - `--zone-open` (with `--zone-blocks`): opens the zone itself about its blocks in place of the square, its
//!   water, sky, light and probes as any zone's (M6 W5), so the course's pool draws its water; its pack is the
//!   benchmark cook's `zone_course.spack`. The golden scenes `swim-pool-surface` and `water-wake*` show it, and
//!   the `swim-wakes` probe plays it.
//! - `--graph <script>` (with `--look-dev`, without `--clip`): plays the animation graph on the
//!   character from a scripted input (M2 N3, `anim_graph.rs`): `stand`, `walk`, `run`, `strafe`, `back`,
//!   `jump`, `cancel`, `hitstop`, `flinch` or `cut`, at fixed ticks, with a controller and a simulation
//!   beside it. The golden scenes `lookdev-graph-*` show it.
//! - `--ik on|off` (with `--clip` or `--graph`; off by default): solves IK over what plays (M2 N4,
//!   `ik.rs`): feet on the ground under them, by casts through `sapphire_physics`, and a look.
//!   `--ik-ground flat|step|slope` stands the character on a test bed of stone blocks, where the
//!   controller's capsule would rest; `--arena --clip <name> --ik on` stands it on the arena's own
//!   colliders. `--ik-look <x>,<y>,<z>|orbit` is where it looks: a place in the world, up from where it
//!   stands, or something circling it, crossing behind. The golden scenes `lookdev-ik-*` show them.
//! - `--outline-row`: place more of the character behind it, from 4 m to 90 m further back, past
//!   the outline cutoff, showing the outline width's distance curve (M1 C4).
//! - `--shadow-party <1..3>`: make the character one of a party of that many, the others toward
//!   the sun from it, one behind the other, seen from the sun's side, so each shadows the next
//!   (M5 L12, with the tier's `--character-shadows`; 1 frames the character alone the same way,
//!   for timings). They stand where the sun is at `--time-of-day`'s hour.
//! - `--hard-edges`: show the hard-edged outline sample instead of the character: flat-shaded
//!   shapes whose cooked outline normals keep every corner's hull closed (M1 C4).
//! - `--outline-distance <0..4>`: the scale on every material's outline LOD cutoff
//!   (`r.outline_distance`, 1 by default); 0 draws no outlines, for profiling.
//! - `--debug-view off|wireframe|overdraw|lights|material-ids|ramp-rows|outline-widths`: draw
//!   the frame as one of the renderer's debug views (`r.debug_view`, M1 F5): its triangles'
//!   edges, the fragments it shades per pixel, the local lights each pixel walks, or the anime
//!   characters' regions, ramp rows or outline widths, over the frame after post. In every
//!   build, so captures and golden scenes show them; the overlay's cvar panel switches them in
//!   `dev` builds. The scale views (`levels`, `textures`, `culling`, `runs`, M5 X1) and the water
//!   views (`water-depth`, `water-shore`, `water-flow`, M6 H7: each body's bed depth, shore distance
//!   and current, with arrows, from its info texture) take the same flag.
//! - `--debug-cull-from <x>,<y>,<z>,<yaw>,<pitch>` culls from a second pose, in meters and degrees.
//!   Requires `--debug-view levels|textures|culling|runs` and `--capture`, `--bench` or `--offscreen`.
//!   Like model previews and shaft overrides, this works without `dev`.
//! - `--color-vision off|protanopia|deuteranopia|tritanopia`: show the finished frame, the HUD
//!   included, as a dichromat sees it (`r.color_vision`, M4 A5, Machado et al. 2009), for checking
//!   that a fight's cues stay apart by shape. With any debug view, in every build.
//! - `--debug-draw shapes|lines:<count>|volumes|colliders|combat|traversal|holds`: turn debug draw on and draw a
//!   fixed set of shapes around the character, one of each kind and each way of lasting and facing
//!   a surface (the golden scene `debugdraw-shapes`), or that many lines a frame, for benches; or,
//!   with `--replay` or `--record`, the views of that fight (`combat_views.rs`): its hit and hurt
//!   volumes (the golden scene `debugdraw-volumes`), its colliders, or both. `--arena` draws its
//!   colliders and spawn points with no fight too. `dev` builds have debug draw on anyway
//!   (`debug.draw`), and the overlay's combat panel switches the views; other builds only with this
//!   flag. `traversal` (`dev` builds alone, M6 A20) draws that fight's traversal probes, ledge
//!   candidates and climbing holds (`game_combat::traversal_views`); a shipping build refuses it.
//!   `holds` (`dev` builds alone, M7 I7) draws who holds whom, with a fight or without one: how far
//!   apart two places that touch are drawn, what people in a hold keep out of, and the holds that
//!   somebody wants ([`sapphire_stage::hold_views`]).
//! - `--fov <degrees>`: the camera's vertical field of view (default 43°), keeping the framing:
//!   a narrow lens from farther away.
//! - `--zoom <factor>`: start the orbit camera this factor of the framing's distance away.
//! - `--stage floor|pillar|plinth`: stand the character on a floor, with its pedestal split off
//!   as environment, and with `pillar` a stone pillar toward the key light whose shadow crosses the
//!   character, or the face rig with `--faces` (M1 R4's shadow scenes); with `plinth` the pedestal
//!   is stone, an environment material, so capsule AO gathers around the feet (M1 W5).
//! - `--light-path clustered|per-object`: override how the tier lists local lights (clustered
//!   on desktop tiers, per-object on mobile ones).
//! - `--time-of-day <hours>`: start the day at this hour, `0 ≤ hours < 24` (default 10, the
//!   default day's key that is exactly the look from before time of day). Time stands still
//!   unless `--day-length` runs it.
//! - `--day-length <seconds>`: run the day, one every this many seconds of world time (so
//!   pause and slow motion reach it).
//! - `--character-rig <preset>`: light the character with this character light rig preset
//!   (`sapphire_world::light_rig`; `gameplay`, the default, or `portrait`).
//! - `--cloud-cover <0..1>`: hold both cloud layers at this coverage instead of time of day's;
//!   `0` is a clear sky.
//! - `--plain-sky`: draw the sky's gradient alone (no discs, glows, stars or clouds), a backdrop
//!   the same at any hour, which the golden scenes from before the sky's layers pin.
//! - `--weather <wetness>,<puddles>[,<snow>,<sand>,<ice>]` (each 0 to 1) or `--weather dry`: draw this weather in
//!   place of the zone's and its day's (M5 L4), the last of the three places the frame's weather comes from; all
//!   five of the accumulated shares (M6 Y8), as the editor's weather pane re-warms them at a scrub point.
//! - `--weather-state <state>` or `--weather-state <from>:<to>@<weight>`: show this weather state, or a
//!   transition `weight` (0 to 1) of the way between two, by name (`sapphire_world::weather`'s shipped ones
//!   unless a zone's plan names others), in place of the plan's, a story flag's and a cutscene's (M6 W8a).
//! - `--weather-plan <file>`: lay this weather plan (a `*.weather_plan.ron`, a zone's `weather_plan` as a document of
//!   its own, its `states` beside it) over the zone's and the stage's own (M6 Y9, `Scene::set_tool_weather_plan`):
//!   its schedule, regions and story beats choose the weather, and a zone that arrives keeps it. The exit run's day,
//!   `bench/nature/day.weather_plan.ron`, over the nature zone's plan, which its units and goldens stand on.
//! - `--strike <seconds>,<bearing>,<metres>`: a lightning strike falling when the world's clock reaches `seconds`
//!   (M6 W8b, `Scene::strike`), at `bearing` (-1 to 1, a share of the strike's spread either side of where the
//!   camera looks, +1 to its right) and `metres` from the camera, whatever the weather's rate: its flash, bolt and
//!   thunder as the weather's own. How a capture shows a strike at a frame it knows.
//! - `--sea calm|storm|<share>`: draw every water body's waves at this share of a storm's (M6 H1a), 0 (`calm`: flat)
//!   to 1 (`storm`), in place of the weather's `sea`; the swim's bob follows (the stage's water twin). The water's
//!   goldens and the arms of the waves' timed probe (`bench/probes.ron`).
//! - `--no-reflection-probes`: load no zone's reflection probes (M5 L3), so glossy surfaces reflect the
//!   sky alone, which the golden scenes from before probes pin.
//! - `--water off|on` (a development build's): load and draw no zone's water surface, or every one, the default
//!   (M6 W3b): the arms of the water's timed probe (`bench/probes.ron`).
//! - `--ocean grid|plane|off` (a development build's): draw zones' seas through the ring grid that follows the
//!   camera, the default, as one flat plane of two triangles, or not at all (M6 H1b): the arms of the grid's timed
//!   probe (`ocean-grid`).
//! - `--shore-waves on|off` (a development build's): draw the sea's coast, its shore waves and swash (M6 H2, on
//!   every tier as they ship), or draw the sea as open water to its shore: the arms of the shore waves' timed probe
//!   (`shore-waves`).
//! - `--no-probe-grid`: load no zone's probe grid (M6 B4), so the environment and characters take the
//!   hemisphere's ambient, as in a zone without one: what the benchmark district's runs and scenes from before
//!   it had a grid pin, and its day runs' grid-off arm.
//! - `--no-fog-volumes`: draw no zone's fog volumes (M6 V2), so its fog is the height fog's alone, as in a zone
//!   without them, and no pipeline takes their constants: what the nature zone's scenes from before them pin.
//! - `--zone <stem>[:<spawner>]`: the zone stage (M3 C1): the look-dev character held at a spawner of the zone
//!   cooked from `<stem>.zone.ron` (`player_start` unless named), or at `x,y,z,yaw` in the zone's space for a
//!   shot no spawner stands at (M5 L3), under the zone's day, light rigs, probe grid and reflection probes, the
//!   camera behind it. A game mounts a zone like this, by its pack: no code names one. Not with
//!   `--look-dev` or `--arena`, whose town is a stage of its own; `--stream` says how it streams.
//! - `--zone-walk <spline>[:<metres a second>]`: the zone stage's character walks that spline of the zone, the
//!   camera behind it, each fixed step, at a run's speed unless told. A finite, nonnegative speed is required.
//!   Zero holds the start. Moves only what's drawn. A bench of it is
//!   a fight's bench with no fight (M5 B4, `fight_bench.rs`): three phases, each walking the rail from its start
//!   for at least `<frames>`, every row and count with its worst frame's metres along the rail, the frames split
//!   by the kind of core they ran on, and `--bench-trace` takes every frame. Under `--day-length` each phase
//!   starts its tour at the hour the first did, so each walks the same stretch of the day (M5 Z1). With `--draw-every` it is a plain
//!   bench, which adds a `zone walk` row (streaming's and the uploads' times, what uploaded, the pools' peaks),
//!   and `--bench-pace <frames a second>` paces its frames at a tier's frame time, so the streamer's waits are
//!   read in frames that last one (M5 Z2).
//!   Either fails if any frame built a pipeline; `--inventory-without ambient` shows that failing, by leaving its
//!   grid undeclared.
//! - `--trip-from <stem>@<frame>` (`dev` builds, M6 W1b): a counting walk (`--bench` with `--draw-every`) stands
//!   first in zone `<stem>` at its `player_start`, and at its frame `<frame>` (a step a frame from the load, the
//!   warm-up's frames among them) travels by the stage's own trip path into `--zone`'s zone, arriving at its spawner,
//!   and walks `--zone-walk`'s rail there; it logs `zone trip step` with the frames it took, and fails if the trip
//!   didn't arrive. A trip into a zone counted with no zone gaining an exit: `replays.rs`'s every-feature walk
//!   takes it from the district into the nature zone.
//! - `--stream off|<entities>:<metres>`: how the town's zone streams (M3 W2): not at all, so the town has
//!   no cells, or with that many entities a frame and that activation radius, instead of the tier's.
//! - `--fog on|off`: draw time of day's fog (M1 W3), on by default. Off leaves it out of every
//!   frame and places no fog cards in the courtyard, so frames draw exactly as before fog, which
//!   the golden scenes from before it pin.
//! - `--plain-post`: draw post as it was before its compositing layers (`PostParams::plain`: no
//!   diffusion glow, character bloom, gradient layers, lens flare, vignette tint or sharpening),
//!   which the golden scenes from before them pin (M1 P2). Post then builds none of the layers'
//!   pipeline variants (`RenderSettings::post_variants`).
//! - `--view-culling on|frustum|off`: how the views cull (review RA-O01, M5 D3,
//!   `RenderSettings::view_culling`), on by default. `frustum` drops the tier's distance and
//!   size tests; off draws them all, the same pixels as `frustum`, for
//!   benches that compare the two.
//! - `--lods on|off|<level>`: how static draws and the characters that may draw coarser choose their
//!   levels of detail (M5 D4, D5, `RenderSettings::levels`), on by default at the tier's bias. `off`
//!   draws every one at level 0, the pictures from before levels were chosen, which older golden scenes
//!   pin; a level holds every one that may change level there (or at its mesh's coarsest), the two
//!   sides of a switch for comparing.
//! - `--character-lods on|off|hero`: who may draw coarser (M5 D5, `CharacterLods`): as the stage
//!   marks them (the default), no character (what characters' levels save, static draws keeping
//!   theirs), or the scene's own character too, to see the hero's model as a crowd would draw it.
//! - `--capsule-bins on|off`: the characters' capsules by cluster (M5 L18, `RenderSettings::capsule_bins`),
//!   on by default: each pixel walks only the shadow and AO capsules that reach its cluster, 64 a list. Off
//!   walks the plain loops with 16 a list, as before; with 16 capsules or fewer the two draw the same bytes.
//! - `--cull-thresholds <distance>,<pixels>,<texels>`: distance and size culling's thresholds instead of the
//!   tier's (M5 D3, `RenderSettings::culling`), for the walks that choose them: meters past which nothing is
//!   drawn (0 for none), the least output pixels and the least cascade texels an instance's bounds must span.
//! - `--draw-runs off|shadows|every|every-opaque`: which views draw equal neighbours in their draw list as one
//!   instanced call (M5 D2, `RenderSettings::draw_runs`): `every`, the tiers', runs the shadow views, the
//!   world's surfaces in the scene prepass and their cut-out ones in the main view and the insets, and draws what
//!   `off` draws a call a draw, byte for byte; `shadows` runs the shadow views alone, for benches that compare
//!   them; `every-opaque` runs the main view's buildings too, which moves a few pixels on Metal, to count them.
//! - `--texture-streaming on|off`: stream textures by what the views draw, inside the tier's pool (M5 M5,
//!   `Content::set_texture_streaming`), or want every texture a material binds whole, as before. A window and
//!   `--bench` stream unless told off; a capture doesn't unless told on, and then draws a frame at its tick
//!   and captures the next once every texture is at the streamer's plan, unbudgeted
//!   (`sapphire_stage::CaptureTextures::Settled`): what a player sees once streaming settles, the pool
//!   binding where it does. `--texture-pool <MiB>` sets the pool instead of the tier's `texture_pool_mib`.
//! - `--raise-staging frame|worker` (`dev` builds alone, M6 J4): a texture raise's new levels written into
//!   staging on the frame's thread (`frame`, the path before J4, for its probe's old arm) or on an IO worker,
//!   landing a frame or more later (`worker`, the default; `Content::set_raise_staging`). J4's skip of idle
//!   textures in the streamer's walk, and its `--streamer-walk`, were removed at M6 J4b.
//! - `--texture-lowers lazy|pool` (`dev` builds alone, M6 J4c): whether the streamer lowers a texture the views read
//!   more coarsely on M5's schedule, 90 estimates later whatever the pool holds (`lazy`, the path before J4c, for its
//!   probe's arm), or only for the pool, keeping its levels while the pool has room (`pool`, the default;
//!   `Content::set_texture_lowers`).
//! - `--main-depth own|prepass`: where the main pass takes its depth from (M5 D10,
//!   `RenderSettings::main_depth`): `own`, the tiers', draws its own depth, as before; `prepass` loads the
//!   scene prepass's and tests `Equal`, so it shades each opaque pixel once, for benches that compare them
//!   (it moves a few pixels where triangles of one draw tie exactly). It holds only with temporal AA and one
//!   sample: elsewhere `prepass` is `own`, and the log says so once.
//! - `--sharpening <0..1>`: the player's sharpening (RCAS in post's fused pass) instead of the
//!   `post.sharpening` cvar's, 0 by default (M1 P2).
//! - `--focus <distance>,<sharp>,<near>,<far>,<blur>`: depth of field held at a fixed focus for look-dev (M5
//!   L8), as a timeline's focus key says it: the sharp plane's distance, how far either side stays sharp and
//!   the growths in front and behind, in metres, and the largest blur as a fraction of the picture's height
//!   (at most 0.02). The desktop tiers draw it (`--tier desktop-high`); a tier without depth of field
//!   ignores it.
//! - `--soft-backdrop <blur>`: every 3D inset's backdrop (what isn't a character) softened by `blur`, as a
//!   fraction of the picture's height (above 0, at most 0.02), on the tiers with soft backdrops: both desktop
//!   tiers and Mobile-High (M5 L8).
//! - `--post-effect <preset>[@<seconds>]`, repeatable: push a screen effect preset (M1 P3:
//!   `radial_blur`, `chromatic_aberration`, `inversion`, `duotone`, `speed_lines`,
//!   `impact_frame`, and M5 L9's `desaturation`, `halftone`, `flash`, `glitch` and `crt`) at the
//!   start, playing, or held that many seconds into it for captures and
//!   benches. An unknown name fails with the presets' names. The renderer prewarms the post
//!   variants of the presets pushed (`Renderer::prewarm_post`), or in `dev` builds of every
//!   preset, which the overlay fires, so a scene without effects builds none of theirs.
//! - `--effect-scale <flashes>:<motion>`: the player's flashes, `normal` or `reduced`, and camera motion,
//!   0 to 1 (M4 A2, A3), on every screen effect: reduced flashes hold every effect's swing in relative
//!   luminance under WCAG 2.3.1's flash threshold and let three full-screen flashes a second through, and
//!   camera motion scales the radial blur and chromatic aberration (`PostEffects::scaled`).
//!   `effects-impact-frame-calmer` shows it.
//! - `--view <yaw>,<pitch>`: start the orbit camera at these angles in degrees (yaw orbits right
//!   from in front of the character; a negative pitch looks up at the sky).
//! - `--no-hot-reload` (`dev` builds): watch nothing, so files edited during the run don't
//!   change it.
//! - `--seconds <n>`: the window exits successfully once n seconds have passed on the real clock (M6 X3).
//! - `--no-audio`: the window opens no audio device, so nothing it plays is heard (M6 X3: the phone
//!   session's windowed sittings on the iOS Simulator, which plays through the Mac's speakers).
//! - `--combat-input`: the windowed app's input is combat's bindings alone: every verb on the pad
//!   and the keyboard, its camera on `look`, and `Esc` pausing rather than quitting.
//! - `--watch-document <file>` (`dev` builds, repeatable): hot reload watches this file too, as the document its
//!   name says it is: a copy of a fight's moves to tune, say (M2 T2).
//! - `--live-link off|<addr>|listen=<addr>|connect=<addr>` (`dev` builds): how live link takes
//!   connections instead of the run's own way: listening at another address (one
//!   beyond loopback, such as `0.0.0.0:7811`, takes pushes from the network: an opt-in, logged as
//!   a warning), dialing a tool listening at `<addr>` (behind `adb reverse`), or not at all. Unsaid,
//!   the window and `--offscreen`, which a person drives, listen on 127.0.0.1:7811, and a capture, a
//!   bench or a contact sheet doesn't listen at all (M6 line 51): a golden scene or a bench that
//!   listened there took whatever any tool on the machine pushed, an editor's test or another
//!   checkout's run, into what it drew or timed. Its log and overlay say why its link is off.
//! - `--live-link-address <file>` (`dev` builds): once live link listens, write its address, with
//!   the port it bound, to `<file>`: with `--live-link listen=127.0.0.1:0` the OS picks a free port,
//!   and whoever started the app reads which (the editor's Play in game, M6 T19, and every test that
//!   talks to a sandbox it starts). If the link can't start there or the file can't be written, the
//!   app doesn't start. A capture, a bench or a contact sheet refuses it without `--live-link`.
//! - `--quit-on-stdin-eof` (`dev` builds): `--offscreen` quits, as Ctrl-C quits it, once its standard
//!   input ends, so a child goes when its parent does, however the parent goes (M6 T19).
//! - `--offline-audio` (`dev` builds, with `--offscreen`): plays `--cue`'s cue through the real mixer into
//!   kira's offline output, no device opened and nothing heard (M6 U12b), so live link reports the run's
//!   audio and a pushed audio pack's changed cues reach it.
//! - `--debug-overlay[=panels]` (`dev` builds): show the overlay from the start, with its
//!   default panels or a comma-separated list (`stats`, `graph`, `time`, `day`, `effects`,
//!   `combat`, `console`, `cvars`, `counts`, `all`). Offscreen captures draw it too.
//! - `--cue click|hit|swing`: play this cue (`content/audio/`) at the character on the real audio
//!   device (M2 E1, `audio.rs`); `--cue-repeat <seconds>` plays it again every so often. Slow motion
//!   bends and darkens it, and hitstop freezes `swing`. Only these flags open a device: no device is
//!   a logged state, and the offscreen modes refuse them.
//! - Offscreen modes (desktop), which never open a window or take focus, at `--size WxH`
//!   (default 1920x1080):
//!   - `--capture <png> [--capture-ticks N]`: render the scene after N fixed ticks (default
//!     90), write a PNG and exit. `--capture-frames F` draws F frames and writes the last, for
//!     temporal AA's history; `--capture-step S` puts S ticks between them (0, the default:
//!     the scene holds still at tick N; 1: it plays at 60 fps up to tick N).
//!     `--capture-every <ticks>` (M6 W25), with `--capture-frames`, plays those frames at the tier's frame rate (a tick
//!     apart at 60 a second, two at Mobile-Low's 30) unless `--capture-step` says, and writes one in `<ticks>` too, a
//!     multiple of those ticks, beside the PNG as `<name>-NNNNN.png`, numbered by tick and counted back from the last,
//!     which is the PNG's own frame: a sequence, for judging shimmer, ghosting and pops. A zone's streaming settles
//!     between its frames, so nothing comes in late; a place still appears whole as it comes within reach. With
//!     temporal AA two runs can differ a little, and more through a zone trip: `--aa msaa` for runs to compare byte
//!     for byte. Not with `--game`, `--draw-every` or `--capture-step 0`, nor over another sequence's frames.
//!   - `--bench <frames>`: run the per-frame CPU path that many times and log CPU time and
//!     allocations per frame, then GPU pass times. `--bench-overlap` (M6 B7) makes each frame wait for the frame
//!     graph's submission two frames back rather than for everything, so CPU and GPU overlap as a shipped frame's
//!     do, and logs `bench overlap` over the GPU timing's frames: whether the frames were CPU- or GPU-limited, and
//!     the work queued ahead of each and the queue's age on the GPU's clock (`bench::overlap`). Off by default.
//!     `--bench-ticks <first>-<last>` (M6 B5) has a fight's bench read only the frames drawn at those ticks, as a
//!     cut-in's while it plays, and report the rest as left out.
//!   - `--offscreen` (`dev` builds): keep drawing at up to 60 frames a second, one fixed step
//!     each, until the process is told to quit (Ctrl-C, `kill`) or `--frames N` have been drawn,
//!     with hot reload and live link on (`serve.rs`): what a device runs, without a window.
//!     `cargo xtask link capture <png>` writes what it draws.
//!   - `--replay <file>`, with `--capture` or `--bench`: play a recorded fight beside the scene,
//!     one tick per fixed step, and fail if it leaves the recorded checksums beside the file
//!     (`checksums.<architecture>.txt`) (M2 D2, `combat.rs`). A capture stops at the replay's end
//!     unless `--capture-ticks` picks an earlier tick. A bench goes on past the end, and says so.
//!     `--capture-through-trips` counts the replay's ticks rather than the stage's steps, stepping through
//!     a zone trip as a capture of the end does, so a capture lands after a trip (M5 M6). The frames a trip
//!     needs are lost, and none is followed by a step while the trip waits on its load, so the picture is
//!     the replay's ticks and the content's, never how long the load took (`capture.rs`).
//!   - `--record <file> --scenario <name> --script <name>`, with `--capture` or `--bench`: run a
//!     scenario on a script's actions for as many ticks as the mode steps, and write the replay.
//!     Without those two and without `--script`, in the windowed app, it records whoever's playing,
//!     through combat's bindings, and writes the file when the app quits (`combat.rs`).
//!   - `--cues`, with either: fire that simulation's cues as a game does (M2 E3, `cues.rs`), on the
//!     scene's character, or in `--arena` where its actors are: effects, screen effects and camera
//!     shakes, and in the windowed app its
//!     sounds and rumble, which load `audio.spack` and the `vo_<locale>` packs. A capture and a bench stay silent. `--decals off`
//!     keeps the cues' ground decals (M5 L7) from drawing, as the goldens from before them pin, and
//!     `--distortion off` their bends (M5 L6), as a `--vfx` show's too.
//!     Its cut-ins (M5 L10, the ultimate's close-up) play too; `--cutins off` plays none, as the goldens
//!     from before them pin, and `--cutins full` draws each across the whole frame, whatever its panel's
//!     shape. `--cutin-library <ron>` takes them from a `CutInLibrary` document instead of the shipped one.
//!     `--inset-supersample 1|1.5|2` draws the insets' and cut-ins' scenes at that multiple of their pictures
//!     in place of the tier's (M6 B9 and E2, `InsetSettings::supersample` and `cutin_supersample`: 2 on the
//!     desktops, 1 on the phones), for E2's probe of the cut-in's cost; 1 on a desktop leaves an inset with no
//!     antialiasing at all, and 1.5 resolves each pixel's footprint. `--cutin-supersample 1|1.5|2` sets the
//!     cut-ins' alone, over it, and `--cutin-filter on|off` (`dev` builds) filters a 1× cut-in along its edges.
//!   - `--serial-passes`: submit each frame graph pass on its own and wait for the GPU after
//!     it, logging each at debug level: a GPU crash or device loss then names its pass in the
//!     log, even on drivers that report nothing. Slow; for debugging, and for timing each pass
//!     alone: a `--bench` under it logs each pass's `gpu` row with nothing else on the GPU (M6 B2).
//!     On Metal, which overlaps a frame's passes, those rows split the frame by pass, read beside
//!     the overlapped run's and never added up as costs, since a pass run alone meets other caches
//!     and clocks; its `gpu frame` row holds the waits between passes too.
//!
//!   `--capture` and `--bench` exit with an error on an argument they don't know, so a misspelled
//!   pin can't render another picture; the windowed app and `--offscreen` log a warning.
//!
//!   An uncaptured GPU error fails all of these, in every build, with a failing exit and the error's
//!   text, and a capture writes no picture; a shipping app in a window logs it and keeps running.
//!
//! Desktop runs need cooked content: `cargo xtask run --platform macos` cooks and launches.
//!
//! # Measuring the character pixel
//!
//! M6 B6's switches and counters, in `dev` builds alone (a shipping build refuses them): what prices the anime
//! character pixel's terms on a bench, an arm of a probe each (m6-plan B9), and never a look anyone ships. Each
//! switch is one of the renderer's pipeline constants (`RenderSettings::character_switches`, `sapphire_render`'s
//! `measure` module); left out, every pipeline is the shipping one. They change the anime character family's
//! surfaces, outline hulls and eyes through hair on every tier, and add or leave out no pipeline.
//!
//! - `--measure-no-rim`: no depth-offset rim.
//! - `--measure-no-local-lights`: characters skip the local lights' loop; `--measure-light-cap <n>` walks at most
//!   `n` lights a character pixel (0, 8 and 64 are m6-plan P6's sweep).
//! - `--measure-one-received-slot`: another character's shadow from the first received slot alone (P1).
//! - `--measure-no-hull-shadow`: outline hulls take no cast or received shadow (P2); `--measure-unlit-hulls`:
//!   they are their line's color, unlit.
//! - `--hull-shadow one|both`: how outline hulls take their shadow (P2's arm): `one`, the default and the
//!   shipping line, one compare read of the cascade (a face's line its face's shadow, no other character's);
//!   `both` the line before P2, the cascades' tent and the received slots computed and one selected.
//! - `--character-cleanups on|off`: whether the character shader takes P3's cleanups (P3's arm): `on`, the
//!   default and the shipping pixel; `off` the three paths before P3, a face's light taken into head space a
//!   pixel, hair's three highlight coordinates and a select, and both ramp rows at full night.
//! - `--measure-material-read two-levels|fractional|whole`: how material textures are read: the shipping two
//!   whole levels, one read at the fractional level or one at the nearest whole level (P4).
//! - `--measure-control-unbound`: no control map is read, as if unbound (K4's probe); it acts on every character,
//!   so it stands for K4 only where every figure's control map is constant per region, as the benchmark's are.
//! - `--measure-no-wet-characters`: the character shader's weather branch compiled out (M6 W9's probe, the
//!   pixel before W9), beside `--wet-characters off`, which draws every character dry.
//! - `--probe-cell-classes on|off`: whether the probe grid's lookup reads through the relight's cell classes (M6
//!   E3's arm): `on`, the default and every tier's; `off` the lookup and the relight as they were before E3. It
//!   changes the environment's and foliage's pipelines and the relight's constants, never a character's.
//! - `--shelter-read gather|loads`: how the readers of the shelter map take the four texels its filter reads (M6
//!   V5d's arm, `RenderSettings::shelter_read`): `gather`, the default and every tier's, one gather; `loads` four
//!   loads as before V5d. The frame is the same to the byte under both. It rides the receivers' constants, so it
//!   changes the environment's, foliage's, terrain's, ice's and water's pipelines where shadows are on.
//! - `--probe-show spread|all`: how a reflection probe set shown under a cover is composed (M6 E4's arm): `spread`,
//!   the default and every tier's, the tier's bound a frame (four, one on Mobile-Low), the set read as the sky's
//!   reflection until whole; `all` the whole set on the frame it's shown, as E4's compositions were before it (the
//!   trip's loading of the set is E4's under either arm).
//! - `--reflection-reshow <frames>` (with `--bench`): the zone's reflection probes hidden and shown again under a
//!   cover every so many frames of a phase, so a timed phase holds show frames (E4's timed unit, in place of a trip:
//!   the zones a trip reaches have at most two probes, within the bound, so none holds a spread show). Read the show
//!   frames from `--bench-trace`'s `probe_dispatches`.
//! - `--measure-pixels`: counts, on the GPU, the character and outline-hull pixels the main view shows and the
//!   phones' edge upscaler's wholly flat 32-pixel groups (F1), as the bench's count rows `character pixels`,
//!   `hull pixels`, `upscale groups` and `flat upscale groups`. It builds two compute pipelines and adds their
//!   passes, so it is for a counted run (`--draw-every`), never a timed one. A frame's reading arrives a few
//!   frames late, so a row's spread is the pixel's and its total isn't a sum of frames.
//! - `--measure-probe-paths`: counts, on the same counters, the probe grid's per-pixel lookups by path (E3), as
//!   the five `probe lookups` rows (in open cells, by class, read whole, at an edge, outside the grid; counted
//!   only through the classes). It gives the environment's and foliage's pipelines a constant that writes each
//!   opaque pixel's path into scene colour's alpha, which the character pixel's rows and post's character mask
//!   read, so a run with it reads its probe rows alone; a counted run, never a timed one. The counts are the
//!   resolved pixels': under MSAA an edge's alpha rounds to a neighbouring path, and alpha-to-coverage foliage
//!   writes none.
//! - `--measure-shadow-paths`: counts, on the same counters, the main view's opaque environment and foliage
//!   pixels by their sun shadow lookup's path (M6 S3), as the four `cascade lookups` rows (past the cascades,
//!   classified lit, classified shadowed, filtered). It rides scene colour's alpha after the probe paths, which
//!   win where both are asked; a counted run's, never a timed one's, and under MSAA an edge's path rounds as the
//!   probe paths' do.
//! - `--measure-no-shadow-receiving`: every receiver reads 1 for the sun's cast shadow (the cascades, the
//!   characters' received maps and capsules) while every map still draws and binds (M6 S3's arm): what
//!   receiving costs apart from drawing. The face pass and spot shadows are left as they are.
//! - `--measure-one-shadow-tap`: the cascades read in one hardware-filtered compare tap in place of the tent and
//!   the blend (M6 S3's arm, P2's read for lines): what the taps cost apart from the rest.
//! - `--shadow-classify on|off`: whether cascade lookups are classified against their cascades' bounds before
//!   the tent (M6 S3, `ShadowSettings::classify`), over the tier's own (off on every tier). It holds only the
//!   tier the sandbox starts with: a tier changed in place takes that tier's.
//! - `--measure-sky-deck`: counts, on the same counters, the main view's sky pixels and those in 2 × 2 quads a
//!   storm deck covers whole (M6 W4c), as the rows `sky pixels` and `sky pixels under a whole deck`, whether or
//!   not the sky skips its layers there. The sky's main-pass pipelines mark them in scene colour's alpha, which
//!   no surface's paths share; a counted run's, never a timed one's.
//! - `--measure-occlusion`: counts, on the GPU, the main view's depth-writing surface draws no sample of which
//!   survives the frame's finished depth (M6 J7), as the bench's count rows `unseen draws`, `unseen triangles`
//!   and the rest of the far world's group: each draw is drawn again, depth-tested with no writes, inside an
//!   occlusion query of its own, and once more untested, so `uncovered draws` counts those that covered no
//!   sample at all. It builds two pipelines per vertex layout, adds a pass and stores the main pass's depth, so
//!   it is for a counted run, never a timed one; a frame's reading arrives a few frames late.
//! - `--measure-unfolded-overlays`: on a frame that upscales along edges (the phones), the interface and debug
//!   draw keep passes of their own rather than drawing in `upscale sharpen`'s (M6 F1), so the bench's
//!   `gpu_ui_us`, the fight bench's `gpu ui` row and the upscaler's own time read apart, for §3.3's rows. The
//!   frame is the same to the byte; the folded frame is the cost a phone pays.
//! - `--resolve-outputs inline|separate`: how temporal AA's resolve lays out its frame on the desktops (F6's arm):
//!   `inline`, the default and the shipping frame, works the responsive mask out inside the resolve and draws the
//!   effects after it over a display frame the resolve writes beside the history, or over depth of field's
//!   composite, with no copy; `separate` the frame before F6, the `responsive mask` pass and the effects over a
//!   whole copy of the frame. The frame is the same to the byte, so a timed pair prices the pass and the copy.
//! - `--character-prepass separate|shared`: where the scene prepass runs (the desktop tiers and Mobile-High), whether
//!   the characters draw once, first in it, into its targets and the character prepass's (`shared`, the default and
//!   the shipping frame, M6 F4), or in a character prepass of their own and again in the scene prepass (`separate`,
//!   the two passes before F4), so a timed run prices the one against the two. The frame is the same but where a
//!   listed character's surface ties exactly in depth, which the character section's order then decides
//!   (the renderer's crate docs).
//! - `--effects-view-test on|off`: whether a live effect whose bound misses the main view draws nothing (`on`, the
//!   default and the shipping frame, M6 E1), and a frame whose effects all miss it has no pass after the resolve
//!   and no display frame, or every effect draws wherever it is (`off`, the path before E1). The frame is the same
//!   to the byte, so a timed pair prices the test and the skip.
//! - `--hold-under-menus on|off`: whether a modal screen over the scene (`--ui-game` naming one, which a fight's
//!   pause is) holds the scene under it (`on`, the default and the shipping frame, M6 F7): the frame it first drew
//!   is put back under the screens, and nothing of the world's is recorded after; or the world is drawn under it
//!   every frame (`off`, the path before F7). The hold's first frame is the same to the byte, so a timed pair
//!   prices what the held frames skip.
//! - `--draw-list patch|rebuild`: whether the scene's draw list is patched in place for an instance added, removed
//!   or given another mesh, uploading only the records that changed (`patch`, the default and the shipping path, M6
//!   J6b), or rebuilt whole and uploaded whole for every change, a mesh upload included (`rebuild`, the path before
//!   J6b). The frame is the same to the byte, so a timed pair prices the patch on the bench's `draw list` rows.
//! - `--half-precision off|upscaler|character|both`: which programs build in half precision (M6 P7's arms), in
//!   place of the tier's (every tier's is `off`): the phones' edge upscale (`upscaler`, the spike), the anime
//!   character's colour assembly (`character`, the prototype) or both, on a device with `shader_f16`; elsewhere
//!   every arm is `off`, with a warning. `off` is the shipping frame, byte for byte. The fight bench's `fight phase`
//!   line gives `half_precision`, the arm the renderer took. The arms move pixels by a code value or so: they are
//!   for the timed sitting's kill lines (`bench/probes.ron`'s `half-precision`) and the goldens' comparison.
//! - `--far-proxies on|off`: whether a zone cell wholly past the far line draws as its proxy, in the main view,
//!   the prepasses and the cascades (`on`, at the tier's line or 64 m where the tier has none, M6 J7b), or as its
//!   instances with no proxy streamed (`off`, the path before J7b). Unset, the tier's, which ships none until
//!   the timed sitting reads the fall. A swap changes far pixels as a level switch does.
//! - `--foliage-field on|off`: whether the foliage field (M6 G2a) draws the plants placed in it, one instanced draw
//!   a view, kind and level, or builds and draws nothing (`off`). Unset, the tier's: on. Until a zone places its
//!   scatter sets (G2b), the stand of `--foliage field` is what it draws: in the field, or with `off` as entities
//!   at the same packed yaw and scale, the `foliage-field` probe's two arms.
//! - `--terrain draw|meshes`: a zone with terrain draws its ground as its terrain (`draw`, the default, M6 W13a),
//!   the meshes its tiles name as their stand-ins placed undrawn, or as those meshes with no terrain on the
//!   renderer (`meshes`): the measure m6-plan's W13 row asks for first (`bench/probes.ron`'s `terrain`). The nature
//!   zone's stand-ins are its cell meshes, 8 squares a side on `ci` and 16 on `budget`, coarser than the terrain's
//!   finest level; see the row's As built.
//! - `--terrain-broad on|off`: whether terrain samples each layer again, broader and turned, against its repeat
//!   (M6 W13c), faded in from 8 to 24 m at a 4 m repeat (`on`), or draws each layer's own sample alone (`off`).
//!   Unset, the tier's: on but on Mobile-Low. The `terrain-broad` probe's two arms.
//! - `--terrain-broad-slope on|off`: whether terrain's slope rule reads the ground's broad slope, four samples
//!   either side at the two finest levels (M6 W21, `on`), or each vertex's own normal (`off`). Unset, the tier's: on
//!   every tier. The `terrain-look` probe's two arms.
//! - `--terrain-object-lights on|off|<n>`: whether, on the per-object light path (the phones'), each quarter terrain
//!   draws takes a list of its most influential local lights and its pixels walk them (M6 W13d, `on`), or the ground
//!   takes no local light there (`off`, as before W13d); a number from 1 to 4 is `on` with at most that many a
//!   quarter in place of the tier's 4 (M6 W13e). Unset, the tier's: on, four a quarter, but off on Mobile-Low since
//!   M6 W13e's step. The `terrain-object-lights` and `terrain-object-lights-cap` probes' arms.
//! - `--terrain-wet on|off`: whether a wet frame darkens terrain where the sky reaches it (M6 W24, `on`), drawing it
//!   through its covered pipelines, or the ground stays dry in the rain and draws through its bare ones (`off`, as
//!   before W24). Unset, the tier's: since M6 W24b's step every tier's ground darkens in the plain pipelines with no
//!   shelter read (`TerrainSettings::wet_open`, Mobile-Low's from W24), which either value clears. The `terrain-wet`
//!   probe's arms: the tier's (`on`) and `off`.
//! - `--tree-proxies on|off|<metres>`: whether a field tree whose mesh carries a canopy proxy (M6 G3) casts it in
//!   the cascades in its leaves' place (`on`), or casts its cards (`off`). Unset, the tier's: on. The `tree-proxies`
//!   probe's three arms. A number is on, casting the proxies only into the cascades whose slice of the view begins
//!   that many metres from the eye or farther (M6 line 51; the tier's 20, `0` every cascade, as G3 built them).
//! - `--field-spot-casters on|off`: whether the foliage field's plants cast into the spot lights' shadow tiles (M6
//!   G2d, `on`), or into the cascades alone (`off`). Unset, the tier's: on. The `field-spot-lights` probe's two arms.
//! - `--tree-impostors on|off`: whether a field tree with an impostor atlas (M6 W16) draws impostors in its
//!   coarsest level's place past the tier's last level distance (`on`), or that level (`off`). Unset, the tier's:
//!   on. The `tree-impostors` probe's two arms.
//! - `--cap-impostors on|off`: whether a field tree the main view's draw cap has no room for draws as its kind's
//!   impostors (M6 G2f, `on`), or is left out, the coarsest first and impostors before any level (`off`, as before).
//!   Unset, the tier's: on. The `mobile-low-far-trees` probe's two arms.
//! - `--far-trees on|off`: whether a zone's far trees (M6 W16c), its trees of kinds with an impostor atlas past its
//!   held cells, draw (`on`), or none past the cells (`off`). Unset, the tier's: on. The `tree-impostors` probe's arm
//!   without them.
//! - `--impostor-sink on|off`: whether an impostor tree's card sinks by its ground's error (M6 W16d, `on`), or stands
//!   on its root (`off`, as before). Unset, the tier's: on. The `far-trees-sink` probe's `no-sink` arm.
//! - `--impostor-prepass on|off`: whether impostor trees draw in the scene prepass, cut as the main pass cuts them
//!   (M6 W28a, `on`), so a nature frame may take the prepass's depth, or in the main view alone (`off`, as before),
//!   its frame then keeping its own depth. Unset, the tier's: on. Only a renderer whose main pass may test `Equal` draws them there.
//! - `--field-crossfade on|off`: whether a field chunk's level switch crossfades by dither over 0.25 s, its
//!   two levels alpha-tested (`on`, M6 G2c), or pops (`off`). Unset, the tier's: on on the
//!   desktops, off on the phones. The `field-crossfade` probe's two arms.
//! - `--vines on|off`: whether the foliage field draws the vines a zone's wall strokes hang (M6 G10, `on`), or
//!   holds them undrawn (`off`). Unset, the tier's: on. The `hanging-plants` probe's two arms.
//! - `--field-cast-masks on|off`: whether a field chunk's change of casting level leaves stale only the kept cascades
//!   whose maps it reaches (M6 W28c, `on`), or every cascade (`off`, as before). `on` also leaves stale a kept map
//!   whose fit a chunk starts casting in, which `off` never did; and in the wind a kept map holds its plants' sway as
//!   last drawn, so a golden scene made before it that walks in a breeze pins it off. Any build; unset, the tier's: on.
//!   The `nature-field-cast-masks` probes' two arms.
//! - `--field-vertex shipped|lean|<halves>` (`dev` builds): the foliage field's vertex work (M6 W28e): grass's
//!   buffer read only inside its square (`trail`) and a draw's runs found through its table (`runs`), the same
//!   pictures. `lean` is the tiers' (both), `shipped` neither, as before, and a comma list those halves alone. The
//!   `nature-field-vertex` and `nature-field-vertex-halves` probes' arms.
//! - `--grass-edge on|off`: whether the grass ring's blades take the ground's colour as they shrink toward its
//!   edge (M6 G4b, `on`), or keep their own (`off`). Unset, the tier's: on. The `grass-ring-edge` probe's arms.
//! - `--grass-levels on|off` (any build): whether the grass ring draws its clumps past about 20 and 40 m with a half
//!   and a third of their blades, grown across the ground, and thins its last band clump by clump rather than
//!   shrinking every blade (M6 G11c, `on`). Unset, the tier's: off on every tier. The `grass-levels` probe's arms.
//! - `--far-land on|off`: whether a zone's backdrop is placed (M6 W22, `on`): the nature zone's far ring and its
//!   outcrops; `off` leaves them out. The `nature-land` probe's two arms.
//! - `--foliage-palette <n>`: every field kind draws palette `n` (0 to 3) of its materials in place of its zone's
//!   choice (M6 G4b); a material holding fewer draws its first. The `forest-palettes` golden's.
//!
//! The character triangles by pass (`main character triangles` and the rest) are count rows in every build.
//!
//! # The sky
//!
//! The zone's sky is the sky material `samples/sky.material.ron` (`content::SKY`), loaded with its
//! maps at startup and after every renderer rebuild, and drawn with time of day's sky layers:
//! card clouds on the horizon, cirrus, the sun and moon with their glows, stars and the Milky Way
//! (spec §5.12, "Sky").

mod app;
mod bench;
mod capture;
#[cfg(feature = "dev")]
mod combat_panel;
mod contact_sheet;
#[cfg(feature = "dev")]
mod dev;
mod display_text;
mod fight_bench;
mod input;
#[cfg(feature = "dev")]
mod link;
mod offscreen;
mod options;
#[cfg(feature = "dev")]
mod reload;
mod screen;
#[cfg(feature = "dev")]
mod serve;
#[cfg(feature = "dev")]
mod shader_edits;
mod smoke;
mod stats;

use sapphire_core::alloc::EngineAllocator;
use sapphire_crash::{CrashConfig, CrashGuard};
use sapphire_platform::App;
use sapphire_stage::AppStartup;

pub use app::SandboxApp;
pub use offscreen::OffscreenApp;

/// mimalloc, counted so the frame stats and the R6 check can see allocations.
#[global_allocator]
static GLOBAL: EngineAllocator = sapphire_core::alloc::engine_allocator();

/// Log target for the sandbox.
pub(crate) const LOG_TARGET: &str = "sapphire::sandbox";

/// Crash capture for the whole process: installed by [`startup`], released by [`shutdown`].
static PROCESS: AppStartup<CrashGuard> = AppStartup::new();

/// Process setup that runs before SDL starts, in the order `sapphire_crash` requires:
/// logging, crash capture, then the job system (spec §5.2).
///
/// Called from `main` on desktop and iOS (after `sapphire_crash::run_monitor_if_requested`),
/// and through the argument-taking hook on Android. Each process runs `SDL_main` once:
/// the app leaves `SDL_HINT_ANDROID_ALLOW_RECREATE_ACTIVITY` off, so SDL exits the process when
/// the activity is recreated (which is why the manifest handles every configuration change).
/// Only the first call does anything all the same.
pub fn startup() {
    let args: Vec<_> = std::env::args_os().map(|arg| arg.to_string_lossy().into_owned()).collect();
    startup_with_args(&args);
}

/// Android supplies the launch arguments through SDL_main, independently of the process's.
fn startup_with_args(args: &[String]) {
    PROCESS.start(install_diagnostics, || {
        let (config, classed) = worker_settings(args);
        let jobs = sapphire_jobs::init_with_starts(config, worker_starts(classed));
        tracing::info!(
            target: LOG_TARGET,
            topology = ?jobs.topology(),
            config = ?jobs.config(),
            classes = %sapphire_platform::worker_classes(),
            "job system ready"
        );
    });
}

/// Skip the program name as the full parse does. Bad values leave the defaults here so the
/// full parse can report them before the run starts.
fn worker_settings(args: &[String]) -> (sapphire_jobs::JobConfig, bool) {
    let flags = args.get(1..).unwrap_or_default();
    let compute_threads = options::compute_threads_requested(flags).ok().flatten();
    let config = sapphire_jobs::JobConfig {
        compute_threads: compute_threads.and_then(|threads| usize::try_from(threads.get()).ok()),
        ..sapphire_jobs::JobConfig::default()
    };
    (config, options::worker_classes_requested(flags).unwrap_or(true))
}

/// How the job system's workers start (M6 J3): as the game's do ([`sapphire_stage::worker_starts`]), in their kinds'
/// classes with the compute workers in Android's hint session, unless `classed` is false, which starts them as
/// before.
fn worker_starts(classed: bool) -> sapphire_jobs::ThreadStarts {
    if classed { sapphire_stage::worker_starts() } else { sapphire_jobs::ThreadStarts::default() }
}

/// The process arguments are immutable. A single scan covers all early mode decisions.
fn startup_options() -> &'static options::Startup {
    static STARTUP: std::sync::OnceLock<options::Startup> = std::sync::OnceLock::new();
    STARTUP.get_or_init(|| {
        let args: Vec<_> =
            std::env::args_os().skip(1).map(|arg| arg.to_string_lossy().into_owned()).collect();
        options::Startup::read(&args)
    })
}

/// Command-line help requested by `--help` or `-h`. The desktop entry point prints this
/// before startup or platform initialization, so help needs neither content nor a display.
pub fn command_help() -> Option<&'static str> {
    startup_options().help.then_some(options::USAGE)
}

/// `--version`'s line, if the process's arguments ask for it: the desktop entry point prints it before startup
/// or platform initialization, as it does help.
pub fn command_version() -> Option<String> {
    startup_options().version.then(options::version_line)
}

/// Whether the process's arguments ask for an offscreen mode (`--capture`, `--bench` or
/// `--offscreen`), which `main` runs as [`OffscreenApp`] in the background instead of opening the
/// windowed app.
pub fn offscreen_requested() -> bool {
    startup_options().offscreen
}

/// How `main` runs [`OffscreenApp`]: in the background, with no display. `--offscreen` hears Ctrl-C as a quit, and
/// writes its recording then; the other modes do all their work before the loop starts, so it ends them.
pub fn offscreen_options() -> sapphire_platform::RunOptions {
    sapphire_platform::RunOptions { background: true, headless: true, signals_end: !startup_options().serves }
}

/// Whether `args` ask for an offscreen mode: [`offscreen_requested`] for arguments that aren't the
/// process's. Android's `SDL_main` asks it of the launching intent's, and runs [`OffscreenApp`] for
/// a yes (M3 Z2b), so a capture or a bench, and a replay with either, runs on the emulator too.
pub fn asks_offscreen(args: &[String]) -> bool {
    options::Startup::read(args).offscreen
}

/// Releases process-wide resources once the platform loop has returned (desktop). iOS never
/// returns from `run`, and Android keeps the process alive, so neither calls it.
pub fn shutdown() {
    PROCESS.shutdown();
}

/// Set up GPU labels and crash capture. Capture failure still lets the app run.
fn install_diagnostics() -> Option<CrashGuard> {
    // A dev build's GPU traces name each pipeline by its whole key (M6 Z1c).
    #[cfg(feature = "dev")]
    sapphire_render::label_pipelines_by_key(true);

    let metadata = SandboxApp::METADATA;
    let dir = match sapphire_platform::cache_dir(&metadata) {
        Ok(dir) => dir.join("crashes"),
        Err(error) => {
            tracing::warn!(target: LOG_TARGET, %error, "no cache directory; crash capture off");
            return None;
        }
    };
    if let Ok(pending) = sapphire_crash::pending_reports(&dir)
        && !pending.is_empty()
    {
        tracing::warn!(target: LOG_TARGET, count = pending.len(), dir = %dir.display(), "crash reports from earlier runs");
    }
    match sapphire_crash::install(CrashConfig::new(metadata.name, metadata.version, dir)) {
        Ok(guard) => {
            tracing::info!(target: LOG_TARGET, capture = ?guard.native_capture(), run = guard.run_id(), "crash capture on");
            Some(guard)
        }
        Err(error) => {
            tracing::warn!(target: LOG_TARGET, %error, "crash capture unavailable");
            None
        }
    }
}

sapphire_platform::export_android_main!(
    SandboxApp,
    init_with_args = startup_with_args,
    offscreen = OffscreenApp,
    when = asks_offscreen
);

#[cfg(test)]
mod tests {
    use super::asks_offscreen;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|&arg| arg.to_owned()).collect()
    }

    #[test]
    fn worker_startup_and_the_app_read_the_same_launch_arguments() {
        use super::{options::Options, worker_settings};
        for launch in [args(&["sandbox"]), args(&["sandbox", "--compute-threads", "1", "--worker-class=off"])]
        {
            let (jobs, classed) = worker_settings(&launch);
            let (app, _) = Options::parse(&launch).expect("valid launch");
            assert_eq!(jobs.compute_threads, app.compute_threads.map(|threads| threads.get() as usize));
            assert_eq!(classed, !app.unclassed_workers);
        }
        let invalid = args(&["sandbox", "--compute-threads", "0"]);
        assert_eq!(worker_settings(&invalid).0.compute_threads, None);
        assert!(Options::parse(&invalid).is_err());
    }

    /// Android's entry picks the app by this, so a replay launched by an intent with a capture or a
    /// bench runs offscreen and ends, and one without stays the windowed app.
    #[test]
    fn an_intent_asking_for_a_capture_or_a_bench_runs_offscreen() {
        for asked in [
            &["--capture", "end.png", "--arena", "--replay", "zone-trip.sreplay"][..],
            &["--arena", "--replay", "zone-trip.sreplay", "--bench=1"],
            &["--offscreen", "--arena", "--fight", "--script", "fight-back"],
            &["--contact-sheet", "sheet.png"],
        ] {
            assert!(asks_offscreen(&args(asked)), "{asked:?}");
        }
        for windowed in [
            &[][..],
            &["--arena", "--fight"],
            &["--arena", "--replay", "zone-trip.sreplay"],
            &["--benchmark"],
        ] {
            assert!(!asks_offscreen(&args(windowed)), "{windowed:?}");
        }
    }
}
