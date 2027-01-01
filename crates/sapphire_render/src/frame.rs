//! The extract boundary (spec §4.6, rule R4): the plain data the renderer draws from.
//!
//! Each frame the app's extract systems fill one [`FramePacket`] from the simulation, and the
//! renderer reads only that. A packet holds `Copy` data and owned vectors, never references
//! into the simulation or gameplay types, so it can be handed to render workers while the next
//! frame simulates (§4.2).
//!
//! - **Views and scene constants** are rewritten whole every frame; they are small. The scene
//!   constants are the frame's look: the key light, the sun and moon, the sky gradient and the
//!   sky's layers over it (discs, stars, clouds), ambient light, fog, the shadow tint, the
//!   character rig's key light, the day/night factor, the emission scale and post-processing.
//!   Time of day resolves all of them from one set of keys (`sapphire_world::tod`, M1 W1; look
//!   pillar 1); the renderer sees only the values. The weather's wetness ([`Weather`], M5 L4)
//!   joins them, resolved by the stage from a zone and its day, and the wind field foliage sways
//!   in ([`WindField`], M1 W6, M6 Y1: the global [`Wind`], turbulence and local volumes), calm
//!   until the world sends one.
//! - **Local lights** are rewritten whole every frame too: a frame has a few dozen at most
//!   (spec §3.4), and the renderer culls and lists them per frame anyway.
//! - **Characters** are rewritten whole every frame as well: each [`CharacterInstance`] gives an
//!   instance its character light rig ([`CharacterLighting`], M1 C2), resolved by the world for
//!   this frame's camera and time of day, which changes whenever either moves, and its face
//!   ([`CharacterFace`], M1 C3): the head's pose and the expression weights, which animation
//!   moves.
//! - **The on-screen interface** is rewritten whole every frame too ([`UiDrawList`], M2 I2): a few
//!   dozen quads, which `sapphire_ui` paints into the packet's own vector.
//! - **Instances are deltas.** The renderer keeps every instance in a persistent GPU scene, so a
//!   packet carries only the instances added, changed or removed since the previous one. The
//!   renderer must therefore see every packet, in order (see [`crate::Renderer::prepare`]).
//! - **Poses are deltas too.** A [`SkinnedInstance`] gives a skinned or morphed instance a new
//!   pose: a range of [`FramePacket::palettes`] (its skinning palette) and of
//!   [`FramePacket::morph_weights`]. An animated character sends one every frame; one that holds
//!   still (hitstop, pause) sends none and keeps its last pose, which costs nothing to draw.
//! - **Insets** ([`FramePacket::insets`], M3 U6) are rewritten whole every frame: a few views
//!   after the main camera, each drawing the instances it names into a picture of its own, which
//!   the interface shows where a quad names it. An instance an inset names draws nowhere else.
//! - **Debug draws** ([`FramePacket::debug`], M2 T1) are rewritten whole every frame, and empty
//!   unless development tools turned them on.
//!
//! Packets live in a [`FramePacketRing`] of three, the in-flight depth of the pipelined frame:
//! one being extracted, one being rendered, one spare so neither side waits. A packet's vectors
//! keep their capacity when the ring reuses it, so a warm frame allocates nothing for its
//! packet. What the packet gains in later milestones is listed on [`FramePacket`].

use std::ops::Range;

use glam::camera::rh::{proj::directx, view};
use glam::{Affine3A, Mat4, Quat, Vec2, Vec3};
use sapphire_core::debug_draw::DebugDrawList;
use sapphire_look::{
    AmbientLight, Celestial, CharacterLight, CharacterLighting, DirectionalLight, Fog, FogLift, FogVolume,
    PostParams, SkyGradient, SkyLayers, UiDrawList, VfxFrame, VfxStamp,
};
// The frame's weather is the look's plain data (M5 L4), re-exported here as it always was, and so are
// its wind (M6 Y1), its storm's sky (M6 Y4) and the sky's optics (M6 V11).
pub use sapphire_look::{
    MAX_STORM_CELLS, MoonPhase, Rainbow, SkyOptics, StormCell, StormDeck, StormSky, Weather, Wind, WindField,
    WindVolume,
};

use sapphire_assets::rig::ExpressionBinds;

use crate::beams::Beam;
use crate::fog::Underwater;
use crate::froxels::FroxelAir;
use crate::near::DepthFade;
use crate::precipitation::PrecipitationFrame;
use crate::water::RingEvent;
use crate::{MaterialHandle, MeshHandle, ProbeKeys};

/// Packets in a [`FramePacketRing`]: one extracting, one rendering, one spare.
const RING_SIZE: usize = 3;

/// Everything the renderer needs to draw one frame.
///
/// # Later milestones
///
/// The packet grows with the systems that feed it (spec §4.6). Shadow cascades (R4) are views the
/// renderer makes itself; UI 3D insets (M3 U6) are [`Self::insets`]. Each type's docs name its
/// readers.
#[derive(Clone, Debug, PartialEq)]
pub struct FramePacket {
    /// Numbers packets in extraction order. Consecutive packets differ by one, which is how
    /// the renderer checks that it saw them all.
    pub frame: u64,
    /// What to draw from. The first view is the main camera; with none, the frame draws
    /// nothing (no target this frame), though its instance deltas still apply.
    pub views: Vec<ViewData>,
    /// The world's key light, which shades the scene and (with R4) casts its shadows: the sun
    /// by day and the moon at night, blended through twilight by time of day.
    pub sun: DirectionalLight,
    pub sky: SkyGradient,
    /// The sun and the moon themselves, and the turn of the star field: where the sky draws
    /// its discs and stars (W2).
    pub celestial: Celestial,
    /// What the sky draws over its gradient (W2): the sun's and moon's discs and glows, the
    /// stars and the clouds' light. The default draws nothing over the gradient.
    pub sky_layers: SkyLayers,
    /// The zone's sky material
    /// ([`MaterialFamily::Sky`](sapphire_assets::material::MaterialFamily)): the discs' sizes,
    /// the moon's face, star twinkle and density, the Milky Way, and the cloud and cirrus maps
    /// with their scale and drift. `None`, or a handle that isn't an uploaded sky material, draws
    /// with [`SkyMaterial::default`](sapphire_assets::material::SkyMaterial): default disc sizes,
    /// even stars and no clouds.
    pub sky_material: Option<MaterialHandle>,
    pub ambient: AmbientLight,
    /// Which keys of the ambient probe grid's bake
    /// ([`Renderer::set_probe_grid`](crate::Renderer::set_probe_grid)) this frame's bounce light
    /// blends, resolved by time of day from the frame's hour (M1 W5). The default blends none: a
    /// grid then lends sky light alone.
    pub probe_keys: ProbeKeys,
    /// Which keys of the shown reflection probes' bake
    /// ([`Renderer::set_reflection_probes`](crate::Renderer::set_reflection_probes)) this frame's probes
    /// blend, resolved by time of day from the frame's hour as [`Self::probe_keys`] are (M5 L3). The default
    /// names none, and probes then compose from their first key.
    pub reflection_keys: ProbeKeys,
    /// Distance and height fog over the world and the sky (M1 W3), which fog cards take their
    /// light from. The default has none.
    ///
    /// GPU fog uses the scalar shader's finite range for renderable rays. Their world
    /// offsets and squared lengths must be finite, and their incoming colors must fit
    /// the HDR target. If the profile can exceed that range, the renderer draws a clear
    /// atmosphere and reports it in [`crate::FogStats`]. Cards are checked separately.
    /// The wider CPU evaluator is available through [`Fog::ray`].
    pub fog: Fog,
    /// The local fog volumes this frame draws (M6 V2, the [`fog`](crate::fog) module's "Fog volumes"), the
    /// nearest the camera first: the world chooses at most its tier's
    /// ([`FogVolumeSettings::volumes`](crate::fog::FogVolumeSettings::volumes)) and fades the last, and the
    /// renderer draws at most that many of them. The default has none.
    pub fog_volumes: Vec<FogVolume>,
    /// The lit circles that lift a dark fog volume's darkness this frame (M6 V3, `sapphire_look::fog`'s
    /// "Darkness"): the world chooses at most its tier's
    /// ([`FogVolumeSettings::lifts`](crate::fog::FogVolumeSettings::lifts)), the carried light's first, and the
    /// renderer takes at most that many, and none on a frame with no dark volume. The default has none.
    pub fog_lifts: Vec<FogLift>,
    /// Linear RGB the key light keeps inside cast shadows, so shadows are colored rather than
    /// black (look pillar 4): black is a physical shadow, a dim blue-violet the anime one. Read
    /// by the environment shader (W4) on the shadow side of its terminator and in cast shadow
    /// (R4's, which enter its terminator), times each material's own tint. Characters in cast
    /// shadow take their materials' authored shade colors instead (C1).
    pub shadow_tint: Vec3,
    /// The weather's wetness inputs, which the environment's wet surfaces read (M5 L4). The
    /// default is dry, which draws as the world drew before weather.
    pub weather: Weather,
    /// How much frost rimes the world's surfaces, 0 (none) to 1 (M6 V5): the weather's keyed frost or its ice,
    /// resolved by the stage, which the environment's cover surfaces draw over every face with snow and sand
    /// ([`Weather::snow`], [`Weather::sand`]). The default has none.
    pub frost: f32,
    /// The sea's share, 0 (calm) to 1 (a storm's), which scales every water body's waves (M6 H1a): the weather's
    /// (`WeatherFrame::sea`) or a tool's. The default is calm: flat water.
    pub sea: f32,
    /// Draws every water body as still water (M6 H3b): no ripples riding a current, no rapids' foam and no falls,
    /// for the running water's probe (`--river-flow off`). The default draws a river running.
    pub still_water: bool,
    /// The water the main view's camera is in, or within reach of under its surface (M6 W4): the stage's, from its
    /// water twin at the eye. Every fogged pass draws the water's own fog for the stretch of each ray under that
    /// surface (the fog module's "Under water"); `None`, the default, draws as before.
    pub underwater: Option<Underwater>,
    /// Rings spreading on the water from points this frame (M6 W5, [`RingEvent`]): a swimmer's strokes, entries,
    /// dives and leaves, and the points of a moving swimmer's wake, the stage's, those that show most first. Every
    /// drawn body reads the tier's most of them ([`WaterSettings::ring_events`](crate::WaterSettings::ring_events))
    /// and counts the rest dropped. The default has none.
    pub ring_events: Vec<RingEvent>,
    /// The wind field foliage sways in (M1 W6, M6 Y1; `sapphire_look::wind`): the global wind,
    /// turbulence and the volumes alive this frame, strongest first. A tier's GPU readers take the
    /// first of them (`WindSettings::volumes`). The default is calm.
    pub wind: WindField,
    /// What falls this frame and the shelter it falls past (M6 W6, the [`precipitation`](crate::precipitation)
    /// module): the weather frame's layers, resolved by the stage, and the exposure map about the camera. The
    /// default has nothing falling and no shelter, which draws nothing.
    pub precipitation: PrecipitationFrame,
    /// The storm's sky (M6 Y4, the sky's storm layer): the weather's storm deck, resolved by
    /// the stage with its cells on the horizon and the lightning's flashes. The default has no deck, which draws
    /// through the sky's plain variants.
    pub storm: StormSky,
    /// The sky's optics (M6 V11, the sky's optics layer): the rainbow, the halo and the aurora, resolved by the
    /// stage from the weather. The default draws none, through the sky's plain variants.
    pub sky_optics: SkyOptics,
    /// Time of day's curve for the character rig's key light: the world resolves each
    /// character's [`CharacterLighting`] from it, so the renderer reads it only through
    /// [`Self::characters`].
    pub character_light: CharacterLight,
    /// 0 by day, 1 at night: the anime character shader's day/night ramp blend (C1; spec §5.12
    /// "Ramps"), and anything else that has a day and a night look. The frame uniforms carry it
    /// as `day_night`.
    pub day_night: f32,
    /// How much of the world's authored emission shows (time of day's emission key, M1 W1's
    /// keyed emission): the environment shader multiplies its materials' emission by it, but
    /// for the share each keeps steady at every hour (the material's
    /// [`emission_steady`](sapphire_assets::material::EnvironmentMaterial::emission_steady)), so
    /// lanterns and lit windows can rest pale by day and glow at night under one exposure. 1,
    /// the default, draws emission as authored, as does a value that isn't finite; a negative
    /// one draws none. Characters' emission never follows it: their glow is part of their
    /// design at any hour.
    pub emission_scale: f32,
    /// Presentation time in seconds, read from the owning clock (rule R2), for animation:
    /// cloud drift and star twinkle. It is never wrapped: the renderer reduces it as each use
    /// needs, in `f64`, so motion keeps its precision in long sessions and never jumps. Shaders
    /// get it wrapped to an hour (the frame uniforms' `time`), for periodic effects.
    pub time_seconds: f64,
    /// Exposure, bloom, tone curve, grade and vignette, and the compositing layers over them
    /// (M1 P2: the diffusion glow, characters' bloom, gradient layers, the lens flare, the
    /// vignette's tint and the player's sharpening), and the screen effects over them (M1 P3:
    /// [`PostParams::effects`], the world's effect stack resolved for this frame). Defaults to
    /// Sapphire's default look, without the layers or any effect.
    pub post: PostParams,
    /// Point and spot lights. When more are visible than the renderer's
    /// [`RenderSettings::max_lights`](crate::RenderSettings::max_lights) allows, it keeps the
    /// nearest; a cluster that more reach than it can list keeps the earliest in this order.
    pub lights: Vec<LocalLight>,
    /// How many of [`Self::lights`], from the first, the cap keeps whatever their distance (M6 V3: the party's
    /// carried light, which a phone's eight must never drop): they come first among those kept, nearest the
    /// camera first where even they are more than the cap. A light the view culls is culled all the same. 0 by
    /// default.
    pub priority_lights: u32,
    /// The frame's light beams (M6 V10, the [`beams`](crate::beams) module): soft cones of a lamp's or a window's
    /// light in the air, resolved by the stage from lights that have them, lit as their lights are this frame. The
    /// renderer draws the nearest and brightest in the tier's cap of slots of view; the default has none.
    pub beams: Vec<Beam>,
    /// Froxel fog's air, if the frame lights it (M6 V14a, the [`froxels`](crate::froxels) module): its zone opted in
    /// (or a tool asks), with the zone's sun share. The renderer lights it on a tier with it and a frame with fog;
    /// none by default.
    pub froxels: Option<FroxelAir>,
    /// This frame's characters: the instances the character light rig lights (M1 C2), each with
    /// its rig resolved for this frame. Instances not listed draw with the world's key light
    /// and unstyled GI ([`CharacterLighting::unstyled`]); an instance listed twice takes its
    /// last entry. The renderer ignores, and counts, an entry for an instance it doesn't draw or
    /// whose lighting or face isn't valid ([`CharacterInstance::is_valid`]).
    pub characters: Vec<CharacterInstance>,
    /// Mesh instances added, changed or removed since the previous packet.
    pub instances: InstanceDeltas,
    /// New poses for skinned or morphed instances, applied after [`Self::instances`], so an
    /// instance can be added and posed in one packet. Add them with [`Self::push_skinned`].
    pub skinned: Vec<SkinnedInstance>,
    /// This frame's skinning palettes, back to back: each [`SkinnedInstance::palette`] is a
    /// range of it. The per-frame bone-matrix buffer of spec §4.6.
    pub palettes: Vec<Affine3A>,
    /// This frame's morph target weights, back to back: each
    /// [`SkinnedInstance::morph_weights`] is a range of it.
    pub morph_weights: Vec<f32>,
    /// This frame's debug draws (M2 T1; the [`debug_draw`](crate::debug_draw) module): lines and
    /// labels as plain data, rewritten whole every frame, and empty in a build that never enables
    /// drawing (spec §5.20).
    pub debug: DebugDrawList,
    /// This frame's effects (M2 E2): the sprites and ribbon points `sapphire_vfx` resolved, plain
    /// values the renderer draws without knowing an emitter, a curve or an owner's clock (rule
    /// R4). Empty, the default, costs nothing: see the [`vfx`](crate::vfx) module.
    pub vfx: VfxFrame,
    /// This frame's footprints (M6 V7, the [`vfx`](crate::vfx) module's `stamp`): the prints the stage's pool
    /// holds, each where a foot landed, as deep as it still reads. Rewritten whole every frame; empty, the
    /// default, builds and draws nothing.
    pub stamps: Vec<VfxStamp>,
    /// The on-screen interface, drawn over the finished frame (M2 I2, the `ui` module): rewritten
    /// whole every frame, like the lights. Left empty, nothing of it is built or drawn.
    pub ui: UiDrawList,
    /// This frame's insets (M3 U6, the `inset` module): characters drawn into pictures of their own,
    /// which [`Self::ui`]'s inset runs show. Rewritten whole every frame; empty, the default, builds
    /// and draws nothing.
    pub insets: Vec<InsetView>,
    /// The instances the insets draw, back to back: each [`InsetView::instances`] is a range of it.
    pub inset_instances: Vec<InstanceId>,
    /// Hold the scene under the interface (M6 F7, the renderer's `held` module): the world as the frame
    /// that took the hold drew it, not drawn again, with this frame's interface over it. A game asks while a
    /// modal screen is up over a paused fight; the renderer draws the frame whole where it can't hold
    /// ([`RenderSettings::hold_scene`](crate::RenderSettings::hold_scene) off, an inset drawing, a debug view),
    /// and the frame that asks first is drawn whole too. Its instance deltas, its poses and a camera cut still
    /// apply, for the frame that ends the hold: a held frame with any of them has the world prepared, though not
    /// drawn (M6 Z3), and one with none, as a paused fight's, only its interface. False, the default, draws every
    /// frame.
    pub hold_scene: bool,
    /// The ground starts over from this frame, as a run started again in the same place asks: grass's interaction
    /// buffer and deep snow's press at rest, whatever bodies did before it (as
    /// [`Renderer::reset_interaction_buffer`](crate::Renderer::reset_interaction_buffer) does for a zone's change).
    /// Said once: a frame that is skipped, held or lost doesn't lose it.
    pub ground_starts_over: bool,
}

impl FramePacket {
    /// The main camera's view, if this frame draws one.
    pub fn main_view(&self) -> Option<&ViewData> {
        self.views.first()
    }

    /// Poses instance `id`: appends `palette` to [`Self::palettes`] and `morph_weights` to
    /// [`Self::morph_weights`], then a [`SkinnedInstance`] naming both ranges. Allocates nothing
    /// once the packet's vectors have grown to hold a frame's poses.
    pub fn push_skinned(
        &mut self,
        id: InstanceId,
        palette: impl IntoIterator<Item = Affine3A>,
        morph_weights: impl IntoIterator<Item = f32>,
    ) {
        let palette = append(&mut self.palettes, palette);
        let morph_weights = append(&mut self.morph_weights, morph_weights);
        self.skinned.push(SkinnedInstance { id, palette, morph_weights });
    }

    /// The skinning palette `skinned` names, or `None` if its range is outside this packet's.
    pub fn palette(&self, skinned: &SkinnedInstance) -> Option<&[Affine3A]> {
        self.palettes.get(skinned.palette.range())
    }

    /// The morph weights `skinned` names, or `None` if its range is outside this packet's.
    pub fn morph_weights(&self, skinned: &SkinnedInstance) -> Option<&[f32]> {
        self.morph_weights.get(skinned.morph_weights.range())
    }

    /// Empties the packet for `frame`, keeping its vectors' capacity.
    fn reset(&mut self, frame: u64) {
        let Self {
            frame: number,
            views,
            sun,
            sky,
            celestial,
            sky_layers,
            sky_material,
            ambient,
            probe_keys,
            reflection_keys,
            fog,
            fog_volumes,
            fog_lifts,
            priority_lights,
            shadow_tint,
            weather,
            frost,
            sea,
            still_water,
            underwater,
            ring_events,
            wind,
            precipitation,
            storm,
            sky_optics,
            character_light,
            day_night,
            emission_scale,
            time_seconds,
            post,
            lights,
            beams,
            froxels,
            characters,
            instances,
            skinned,
            palettes,
            morph_weights,
            debug,
            vfx,
            stamps,
            ui,
            insets,
            inset_instances,
            hold_scene,
            ground_starts_over,
        } = self;
        *number = frame;
        views.clear();
        *sun = DirectionalLight::default();
        *sky = SkyGradient::default();
        *celestial = Celestial::default();
        *sky_layers = SkyLayers::default();
        *sky_material = None;
        *ambient = AmbientLight::default();
        *probe_keys = ProbeKeys::default();
        *reflection_keys = ProbeKeys::default();
        *fog = Fog::default();
        fog_volumes.clear();
        fog_lifts.clear();
        *priority_lights = 0;
        *shadow_tint = Vec3::ZERO;
        *weather = Weather::default();
        *frost = 0.0;
        *sea = 0.0;
        *still_water = false;
        *underwater = None;
        ring_events.clear();
        *wind = WindField::default();
        precipitation.clear();
        *storm = StormSky::default();
        *sky_optics = SkyOptics::default();
        *character_light = CharacterLight::default();
        *day_night = 0.0;
        *emission_scale = 1.0;
        *time_seconds = 0.0;
        *post = PostParams::default();
        lights.clear();
        beams.clear();
        *froxels = None;
        characters.clear();
        instances.clear();
        skinned.clear();
        palettes.clear();
        morph_weights.clear();
        debug.clear();
        vfx.clear();
        stamps.clear();
        ui.reset();
        insets.clear();
        inset_instances.clear();
        *hold_scene = false;
        *ground_starts_over = false;
    }

    /// Adds inset view `view`, drawing `instances`, which draw nowhere else this frame: appends them to
    /// [`Self::inset_instances`] and sets the view's range. Allocates nothing once the packet's vectors
    /// have grown to hold a frame's insets.
    pub fn push_inset(&mut self, view: InsetView, instances: impl IntoIterator<Item = InstanceId>) {
        let instances = append(&mut self.inset_instances, instances);
        self.insets.push(InsetView { instances, ..view });
    }

    /// Size, camera, subjects and lighting all use the same first nonempty view of each number.
    pub(crate) fn active_insets(&self) -> impl Iterator<Item = &InsetView> + Clone {
        use crate::inset::MAX_INSETS;
        let mut seen = [0; MAX_INSETS];
        let mut count = 0;
        self.insets
            .iter()
            .filter(move |view| {
                if view.size.0 == 0 || view.size.1 == 0 || seen[..count].contains(&view.inset) {
                    return false;
                }
                seen[count] = view.inset;
                count += 1;
                true
            })
            .take(MAX_INSETS)
    }

    /// The instances `inset` draws, or `None` if its range is outside this packet's.
    pub fn inset_instances(&self, inset: &InsetView) -> Option<&[InstanceId]> {
        self.inset_instances.get(inset.instances.range())
    }
}

/// An empty frame 0 in the renderer's default look: no views, lights, characters or instances,
/// and every scene constant at its type's default, but emission, which shows as authored.
impl Default for FramePacket {
    fn default() -> Self {
        Self {
            frame: 0,
            views: Vec::new(),
            sun: DirectionalLight::default(),
            sky: SkyGradient::default(),
            celestial: Celestial::default(),
            sky_layers: SkyLayers::default(),
            sky_material: None,
            ambient: AmbientLight::default(),
            probe_keys: ProbeKeys::default(),
            reflection_keys: ProbeKeys::default(),
            fog: Fog::default(),
            fog_volumes: Vec::new(),
            fog_lifts: Vec::new(),
            priority_lights: 0,
            shadow_tint: Vec3::ZERO,
            weather: Weather::default(),
            frost: 0.0,
            sea: 0.0,
            still_water: false,
            underwater: None,
            ring_events: Vec::new(),
            wind: WindField::default(),
            precipitation: PrecipitationFrame::default(),
            storm: StormSky::default(),
            sky_optics: SkyOptics::default(),
            character_light: CharacterLight::default(),
            day_night: 0.0,
            emission_scale: 1.0,
            time_seconds: 0.0,
            post: PostParams::default(),
            lights: Vec::new(),
            beams: Vec::new(),
            froxels: None,
            characters: Vec::new(),
            instances: InstanceDeltas::default(),
            skinned: Vec::new(),
            palettes: Vec::new(),
            morph_weights: Vec::new(),
            debug: DebugDrawList::default(),
            vfx: VfxFrame::default(),
            stamps: Vec::new(),
            ui: UiDrawList::default(),
            insets: Vec::new(),
            inset_instances: Vec::new(),
            hold_scene: false,
            ground_starts_over: false,
        }
    }
}

/// Appends `values` to `vec` and returns where they went.
fn append<T>(vec: &mut Vec<T>, values: impl IntoIterator<Item = T>) -> PacketRange {
    let start = vec.len();
    vec.extend(values);
    let index = |at: usize| u32::try_from(at).expect("a packet's palettes and weights fit u32 ranges");
    PacketRange { start: index(start), len: index(vec.len() - start) }
}

/// The ring of packets extraction writes into, reused frame after frame.
///
/// [`Self::begin`] starts the next frame's packet in the oldest slot; extract systems then fill
/// [`Self::current_mut`], and the renderer reads [`Self::current`]. Before the first `begin`,
/// the current packet is an empty frame 0, so begun frames count from 1.
#[derive(Clone, Debug, Default)]
pub struct FramePacketRing {
    packets: [FramePacket; RING_SIZE],
    current: usize,
}

impl FramePacketRing {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts the next frame: empties the oldest packet, numbers it one past the current one
    /// and makes it current.
    pub fn begin(&mut self) -> &mut FramePacket {
        let frame = self.packets[self.current].frame + 1;
        self.current = (self.current + 1) % RING_SIZE;
        let packet = &mut self.packets[self.current];
        packet.reset(frame);
        packet
    }

    /// The packet begun last.
    pub fn current(&self) -> &FramePacket {
        &self.packets[self.current]
    }

    pub fn current_mut(&mut self) -> &mut FramePacket {
        &mut self.packets[self.current]
    }
}

/// One view: a camera the renderer draws from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewData {
    pub camera: CameraData,
    /// The camera cut to a new shot this frame, or jumped (a teleport, a respawn): nothing it
    /// drew before carries over. Temporal AA drops its history, and velocity counts the camera
    /// as unmoved. Set it for the first frame of the new shot only: if that frame is lost before
    /// its passes run, the cut applies to the next one that runs.
    pub cut: bool,
    /// How alpha-tested foliage near this camera fades: [`DepthFade::NONE`] unless whoever moves the camera says.
    /// Opaque foliage (trunks, solid canopies) never does.
    pub foliage_fade: DepthFade,
    /// How the environment's surfaces near this camera fade (the `near` module), likewise. Floors and the instances
    /// of [`InstanceDeltas::unfading`] never do.
    pub solid_fade: DepthFade,
    /// The height in the world of the feet of whom this camera follows, which says what floors are theirs; `None`
    /// where it follows nobody.
    pub feet: Option<f32>,
}

impl ViewData {
    /// A view from `camera` that continues the last frame's.
    pub fn new(camera: CameraData) -> Self {
        Self { camera, cut: false, foliage_fade: DepthFade::NONE, solid_fade: DepthFade::NONE, feet: None }
    }
}

/// A 3D inset (M3 U6, spec §5.17's "render-to-texture insets"): a few instances, drawn from a camera of
/// their own into a picture the interface shows. It is a view the packet names, as the main camera
/// is, and the renderer knows nothing of the node that shows it: a quad of [`FramePacket::ui`] in a
/// run naming [`Self::inset`] does (`sapphire_look::UiInsetRun`).
///
/// - **What it draws:** the instances in [`Self::instances`], and nothing else: no sky, environment,
///   fog, local lights or effects. Those instances draw nowhere else, neither in the main view nor in
///   any shadow map, character prepass or debug view. A listed character lights by its own entry in
///   [`FramePacket::characters`], resolved for this camera, as the main view's are for theirs; it still
///   reads the world's shadow maps and probe grid where it stands, so a showcase stands clear of both.
/// - **Its look:** the anime character shading, outlines and eyes of the world, through the same
///   pipelines, then exposed by [`Self::exposure`] and graded through post's tone curve and grade.
///   It has no bloom, vignette or screen effects. The picture is opaque: [`Self::backdrop`] fills what
///   no character covers, since the scene's alpha carries glow and can't say where characters are.
/// - **When it draws:** only when what it shows changed: its camera, size, exposure, ambient light or
///   backdrop, its instances, their poses or character entries, the world sun or the grade. A still showcase
///   costs nothing past its first frame, and time alone (breathing emission, eye highlights) doesn't
///   move it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InsetView {
    /// What the interface's inset runs name it by. The first nonempty view of a number wins.
    pub inset: u16,
    pub camera: CameraData,
    /// The picture's size in pixels, as the node showing it covers the target. The renderer's
    /// [`RenderSettings::inset`](crate::RenderSettings::inset) bounds it for the tier.
    pub size: (u32, u32),
    /// A range of [`FramePacket::inset_instances`]: set by [`FramePacket::push_inset`].
    pub instances: PacketRange,
    /// The multiplier on its light before the grade, as post's exposure is on the world's.
    pub exposure: f32,
    /// The light its characters' GI takes in place of the world's ambient.
    pub ambient: AmbientLight,
    /// Linear light behind its characters, exposed and graded with them.
    pub backdrop: Vec3,
    /// How soft what isn't a character goes behind them (M5 L8), as the radius of its blur over the
    /// picture's height, at most [`MAX_FOCUS_BLUR`](sapphire_look::MAX_FOCUS_BLUR): 0, the default, is
    /// none. Only where the tier has soft backdrops
    /// ([`DepthOfFieldSettings::insets`](crate::DepthOfFieldSettings::insets)); elsewhere it's ignored.
    pub soft_backdrop: f32,
    /// A cut-in's (M5 L10): `None` for a showcase. A cut-in's picture is sized by the tier's
    /// [`InsetSettings::cutin_side`](crate::inset::InsetSettings::cutin_side) and draws every frame, since its
    /// character moves; its backdrop may run to a second color and carry speed lines. Its backdrop is its own, so
    /// it ignores [`Self::soft_backdrop`].
    pub cutin: Option<InsetCutIn>,
}

/// What a cut-in's view adds to an inset's (M5 L10, [`InsetView::cutin`]): its backdrop's gradient and lines,
/// which its resolve draws over what no character covers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InsetCutIn {
    /// The linear light the backdrop reaches on its far side, from [`InsetView::backdrop`] on its near side.
    pub backdrop_far: Vec3,
    /// From the near side to the far, in the picture's texture coordinates (+y down), over the picture's extent
    /// along it: the far color is reached at the picture's far corner when this is a unit direction divided by
    /// the sum of its components' sizes. Zero is a flat backdrop.
    pub toward: Vec2,
    /// Speed lines over the backdrop, sized in the picture's heights: opacity 0 draws none. Their coverage is
    /// the backdrop's, whatever this says.
    pub lines: crate::post::SpeedLines,
}

impl InsetView {
    /// Inset `inset` from `camera` into a picture of `size` pixels, at exposure 1 under `ambient` before
    /// a black backdrop, with no instances until [`FramePacket::push_inset`] adds it.
    pub fn new(inset: u16, camera: CameraData, size: (u32, u32), ambient: AmbientLight) -> Self {
        let instances = PacketRange::default();
        Self {
            inset,
            camera,
            size,
            instances,
            exposure: 1.0,
            ambient,
            backdrop: Vec3::ZERO,
            soft_backdrop: 0.0,
            cutin: None,
        }
    }
}

/// Names one mesh instance across packets. The app picks it (the sandbox uses the entity's
/// bits); it must be unique among live instances and stay the same while the instance lives.
/// The renderer maps it to a slot in its instance buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct InstanceId(pub u64);

/// Changes to the set of mesh instances since the previous packet. The renderer applies
/// [`Self::removed`] first, then [`Self::changed`] in order, so an instance removed and added
/// again within one frame survives, then [`Self::cells`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InstanceDeltas {
    /// Instances added, or whose mesh or transform changed, with their current state.
    pub changed: Vec<MeshInstance>,
    /// Instances that stopped drawing. IDs the renderer doesn't know are ignored, so reporting
    /// one that was never drawn is harmless.
    pub removed: Vec<InstanceId>,
    /// The zone cell each instance draws as part of (M6 J7b), sent with the instance or after it and
    /// held until it is removed. IDs the renderer doesn't draw are ignored; an instance never named
    /// here is no cell's.
    pub cells: Vec<(InstanceId, CellPart)>,
    /// How far each instance named casts among the sun's cascades (M6 H5), sent with the instance or after it
    /// and held until it is removed or named again. IDs the renderer doesn't draw are ignored; an instance never
    /// named here casts into every cascade.
    pub reaches: Vec<(InstanceId, CasterReach)>,
    /// Instances that never fade near the eye ([`ViewData::solid_fade`]), as a zone's backdrop doesn't, sent with the
    /// instance or after it and held until it is removed. IDs the renderer doesn't draw are ignored.
    pub unfading: Vec<InstanceId>,
}

impl InstanceDeltas {
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty()
            && self.removed.is_empty()
            && self.cells.is_empty()
            && self.reaches.is_empty()
            && self.unfading.is_empty()
    }

    /// Empties every list, keeping their capacity: a packet begun again carries none of the last frame's.
    pub fn clear(&mut self) {
        let Self { changed, removed, cells, reaches, unfading } = self;
        changed.clear();
        removed.clear();
        cells.clear();
        reaches.clear();
        unfading.clear();
    }
}

/// Which of the sun's cascades an instance casts into (M6 H5).
///
/// - [`Self::Every`]: every cascade its bounds reach, the default.
/// - [`Self::Fresh`]: only those drawn every frame, never a cached one (M5 D8's kept cascades): for an instance
///   that moves for its look alone, every frame, as a floater on the waves does. Its shadow ends where the
///   cached cascades start (about 15 m on the desktops and 7 m on the phones), as foliage's flutter does, so
///   its motion never draws a cached cascade again. With no cached cascades it casts as [`Self::Every`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CasterReach {
    #[default]
    Every,
    Fresh,
}

/// What a mesh instance is of a zone's cell (M6 J7b): what the far line takes as one. A cell is far
/// when every one of its instances but its proxy lies wholly past the line from the main view's camera,
/// so its bounds are its instances' together, whatever the zone says they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CellPart {
    /// The cell, unique among the frame's cells (the stage's zone's cell index).
    pub cell: u32,
    /// It is the cell's proxy: one coarse mesh of the whole cell, drawn in place of its other instances while
    /// the cell lies wholly past the tier's far line
    /// ([`CullingThresholds::far_proxies`](crate::CullingThresholds::far_proxies)), and never otherwise.
    pub proxy: bool,
}

/// A skinned or morphed instance's pose this frame (spec §4.6, §5.12 "Skinning and morph
/// targets"). The instance itself, its mesh and transform, comes through
/// [`FramePacket::instances`]; this says only how its mesh deforms.
///
/// - **Palette:** one matrix per entry of the mesh's skinning palette
///   ([`Skin::binds`](sapphire_assets::mesh::Skin)), in its order:
///   `model_from_joint(binds[i].joint) × binds[i].inverse_bind_matrix`, with the joint's
///   transform taken from the animated pose, in the mesh's object space (the instance's
///   transform then places it in the world). A mesh with morph targets but no skin takes an
///   empty palette.
/// - **Morph weights:** one per morph target, in the mesh's order. Missing weights count as 0,
///   and weights past the mesh's targets are ignored. The renderer never reads the targets'
///   default weights: whatever animates them starts from those.
///
/// An instance that has never been posed draws in its bind pose with every weight at 0. The
/// renderer ignores, and counts, a pose for an instance it doesn't draw with a skinned or
/// morphed mesh, one whose palette length differs from the mesh's, and one with a non-finite
/// matrix or weight, or whose derived bounds cannot stay finite. A palette or morph may take
/// the mesh past its cooked bounds: the renderer includes both when bounding the instance
/// ([`SkinningStats::past_bounds`](crate::SkinningStats)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SkinnedInstance {
    pub id: InstanceId,
    /// The range of [`FramePacket::palettes`] holding its palette.
    pub palette: PacketRange,
    /// The range of [`FramePacket::morph_weights`] holding its weights.
    pub morph_weights: PacketRange,
}

/// A character's face this frame (spec §5.12 "Faces"; M1 C3): what the face permutation of the
/// anime character shader reads beside the character's lighting, through the same entry.
///
/// Instances of a character that draw no face material (its body, hair) may carry any valid
/// face, the default included; the renderer packs it all the same. An invalid one drops the
/// whole entry, lighting included ([`CharacterInstance::is_valid`]). A face drawn by an instance the frame
/// doesn't list faces +Z with +Y up, as models do at rest, with every weight 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CharacterFace {
    pub head: HeadBasis,
    pub expression: FaceExpression,
}

impl CharacterFace {
    /// Whether the shader can read it: a head basis that orthonormalizes
    /// ([`HeadBasis::orthonormalized`]) and finite weights.
    pub fn is_valid(&self) -> bool {
        let FaceExpression { blush, gloom } = self.expression;
        self.head.orthonormalized().is_some() && blush.is_finite() && gloom.is_finite()
    }
}

/// Which way a head faces this frame, in world space: the face shader takes the key light in
/// this basis (`sapphire_assets::character_maps`, "Head space"), its right being
/// `forward × up`.
///
/// For a skinned character it is the model's forward and up (+Z and +Y, as glTF and VRM models
/// face) turned by the head joint's world rotation relative to its rest pose ([`Self::turned`]):
/// the head bone of the rig's humanoid mapping. Neither vector need be unit length, nor `up`
/// exactly perpendicular to `forward`: the renderer orthonormalizes them, keeping `forward`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeadBasis {
    pub forward: Vec3,
    pub up: Vec3,
}

impl HeadBasis {
    /// A head at rest in a model at the world's origin: facing +Z with +Y up.
    pub const REST: Self = Self { forward: Vec3::Z, up: Vec3::Y };

    /// The rest basis turned by `rotation`: for a head joint, its world-space rotation in the
    /// current pose times the inverse of its model-space rotation at rest.
    pub fn turned(rotation: Quat) -> Self {
        Self { forward: rotation * Vec3::Z, up: rotation * Vec3::Y }
    }

    /// Forward and up as a unit basis, up made perpendicular to forward; `None` if the vectors
    /// aren't finite or don't span a plane.
    pub fn orthonormalized(self) -> Option<(Vec3, Vec3)> {
        let forward = self.forward.try_normalize()?;
        let up = (self.up - forward * self.up.dot(forward)).try_normalize()?;
        Some((forward, up))
    }
}

impl Default for HeadBasis {
    fn default() -> Self {
        Self::REST
    }
}

/// A face's expression weights, each scaling a channel of its material's expression map
/// (`sapphire_assets::character_maps::face_expression`): 0 is none, 1 the full painted effect.
/// Driven by facial animation curves, never by material swaps, so every character wearing a
/// material animates its own. The shader clamps them to `[0, 1]`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FaceExpression {
    /// Tints the painted cheeks toward the material's blush color.
    pub blush: f32,
    /// Pushes the painted region (the brow, the upper face) into its shadow tones.
    pub gloom: f32,
}

/// A range of one of a [`FramePacket`]'s flat arrays. `Copy`, unlike `Range<u32>`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PacketRange {
    pub start: u32,
    pub len: u32,
}

impl PacketRange {
    pub fn range(self) -> Range<usize> {
        let start = self.start as usize;
        start..start + self.len as usize
    }
}

/// The main camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraData {
    /// World to view space: right-handed, the camera looks down −Z.
    pub view: Mat4,
    /// View to clip space. Must be reverse-Z with an infinite far plane and Y-up NDC, as built
    /// by `glam::camera::rh::proj::directx::perspective_infinite_reverse` (WebGPU shares
    /// DirectX's clip space).
    pub proj: Mat4,
    /// World-space eye position.
    pub position: Vec3,
}

impl CameraData {
    /// A perspective camera at `eye` looking at `target`.
    pub fn look_at(eye: Vec3, target: Vec3, up: Vec3, fov_y_radians: f32, aspect: f32, z_near: f32) -> Self {
        Self {
            view: view::look_at_mat4(eye, target, up),
            proj: directx::perspective_infinite_reverse(fov_y_radians, aspect, z_near),
            position: eye,
        }
    }

    /// How far `point` lies in front of the camera along its view axis, negative behind it. Every
    /// point of a plane parallel to the screen has the same, however far it is from the eye.
    pub(crate) fn view_depth(&self, point: Vec3) -> f32 {
        -self.view.transform_point3(point).z
    }
}

/// One character's data for a frame: the character light rig that lights the instance `id`
/// (M1 C2), the character's face (M1 C3), its body, which its shadow is cast from (M1 R4), how
/// much of it draws (M1 C7) and what the game drives on its materials (M5 L11). A character drawn
/// as several instances (body, face, hair, a weapon) lists each, with the same lighting, face,
/// body, opacity and drive, and a body that casts ([`CharacterBody::casts`]).
///
/// Listings in one state with a body that casts are one character's parts: the renderer draws
/// them as one, sharing one per-character entry, so its eyes draw over its own eye whites and
/// through its own hair, its bangs shadow its own face, its rim and fade treat the parts as
/// one, and capsule AO counts its body once. Two characters therefore differ in at least their
/// bodies. Parts listed with the default body (radius 0) are each a character of their own as
/// far as those effects go.
///
/// Being listed is what makes an instance a character for shadows too: it never casts into the
/// world's shadow cascades and receives them (environment casters) and the other characters'
/// shadows (M5 L12), never its own, so a character never shadows itself; its own shadow on the
/// ground, the environment and the other characters comes from its body (see [`CharacterBody`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacterInstance {
    pub id: InstanceId,
    pub lighting: CharacterLighting,
    pub face: CharacterFace,
    pub body: CharacterBody,
    /// How much of the character draws (M1 C7, spec §5.12 "Proximity fade"): 1 whole, 0 none,
    /// clamped to that range. Below 1 a screen-space dither keeps that share of its pixels in
    /// every pass that draws it (surfaces, outlines, eyes through hair, the prepasses), which
    /// temporal AA resolves into a blend and MSAA into a share of each pixel's samples, and the
    /// character's rim eases out over the fade's first eighth. The world resolves it from the
    /// camera's distance to the body (`sapphire_world::ProximityFade`), so the camera never clips
    /// into a character. Its shadow
    /// stays whole while any of it draws; at 0 it casts nothing, nor capsule AO.
    pub opacity: f32,
    /// What the game drives on its anime character materials this frame (M5 L11): how far it has
    /// dissolved, its emission's scale and a flash. [`MaterialDrive::NONE`] draws it as authored.
    pub drive: MaterialDrive,
}

impl CharacterInstance {
    /// Whether the renderer can draw by it: its lighting, its face, its body and its drive are
    /// all valid, and its opacity is a number.
    pub fn is_valid(&self) -> bool {
        self.lighting.is_valid()
            && self.face.is_valid()
            && self.body.is_valid()
            && !self.opacity.is_nan()
            && self.drive.is_valid()
    }

    /// How far it has faded: 1 − its opacity, within 0 to 1.
    pub fn fade(&self) -> f32 {
        1.0 - self.opacity.clamp(0.0, 1.0)
    }
}

/// What the game drives on a character's anime character materials, per frame (M5 L11, spec
/// §5.12, "As built (M5 L11)"): presentation alone, which the simulation never reads. Each
/// material says how its character looks dissolving (`sapphire_assets::material::Dissolve`), and
/// how much each region glows ([`emission`](Self::emission) scales it); the game says when.
///
/// - **Dissolve:** a value noise over each surface's UVs cuts away every point below
///   `dissolve`, in every pass that draws the character, as its proximity fade does: its opaque
///   draws move to the alpha-tested variants while it dissolves. The points just above the cut
///   glow in the material's edge color, blooming as the world's light; it takes no rim. Its
///   shadow is cut as its surfaces are, and at 1 it casts nothing, nor capsule AO.
/// - **Emission:** scales every region's authored glow (a charge, a power-up), breathing as
///   authored.
/// - **Flash:** a color added over its surfaces, unlit (a hit, a parry); its outlines keep their
///   line.
/// - **Expression binds** (M6 A21, [`binds`](Self::binds)): VRM 1.0's material color and
///   texture-transform binds of the expressions its face shows, resolved on the CPU
///   (`sapphire_anim::FaceLayer::binds`), by material slot of the character's mesh: the mesh of
///   the instance listed first in this state, which for a VRM is the whole character. Each bound
///   slot's base, shade, emission, rim and outline colors move toward their targets by their
///   weights, and its maps are read through the UV transform (an eye with an expression atlas
///   reads the atlas instead, `sapphire_assets::material::EyeShading::atlas`). Binds move what
///   draws, never what's cut: an alpha-tested slot cuts by its own coverage at its own
///   coordinates, as the masked prepasses do. [`ExpressionBinds::NONE`] binds nothing.
/// - **Weather** (M6 W9, [`weather`](Self::weather)): how wet the character is, how much snow
///   dusts it and the waterline it stands in, which the stage steps from the shelter over its head,
///   what falls and the water at its feet. [`CharacterWeather::DRY`] draws it as authored.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaterialDrive {
    /// How far the character has dissolved: 0 whole, 1 gone, clamped to that range.
    pub dissolve: f32,
    /// What its materials' emission is scaled by: 1 as authored, 0 none; not below 0.
    pub emission: f32,
    /// The flash over it, linear RGB × intensity (about 1 is white over a lit surface); black for
    /// none, and no component below 0.
    pub flash: Vec3,
    /// The expressions' material binds, by slot (M6 A21): at most
    /// [`MAX_BOUND_SLOTS`](sapphire_assets::rig::MAX_BOUND_SLOTS) slots. A bind is drawn by the GPU
    /// material its slot draws with, so two slots of one character drawing one material share the
    /// first bind on it, and a second slot's bind on that material is never read.
    pub binds: ExpressionBinds,
    /// The weather on it (M6 W9).
    pub weather: CharacterWeather,
}

impl MaterialDrive {
    /// Nothing driven: the materials as authored.
    pub const NONE: Self = Self {
        dissolve: 0.0,
        emission: 1.0,
        flash: Vec3::ZERO,
        binds: ExpressionBinds::NONE,
        weather: CharacterWeather::DRY,
    };

    /// Whether the renderer can draw by it: every value finite, the emission's scale and the
    /// flash not negative.
    pub fn is_valid(&self) -> bool {
        self.dissolve.is_finite()
            && self.emission.is_finite()
            && self.emission >= 0.0
            && self.flash.is_finite()
            && self.flash.cmpge(Vec3::ZERO).all()
            && self.binds.is_finite()
            && self.weather.is_valid()
    }

    /// How far the character has dissolved, within 0 to 1.
    pub fn dissolved(&self) -> f32 {
        self.dissolve.clamp(0.0, 1.0)
    }

    /// Whether it is gone: dissolved all the way.
    pub fn gone(&self) -> bool {
        self.dissolved() >= 1.0
    }
}

impl Default for MaterialDrive {
    fn default() -> Self {
        Self::NONE
    }
}

/// The weather on a character, as the anime character shader draws it (M6 W9, spec §5.12, "As
/// built (M6 W9)"): presentation alone, resolved by the stage (`sapphire_stage`'s soaking, from the
/// shelter over its head, what falls and the water at its feet) and read here as values (R4). It
/// changes the surface the shading lights, never how it lights it: the ramps and the two-tone split
/// stay where they are, as the world's wet surfaces keep theirs (M5 L4).
///
/// - **Wetness** darkens and deepens the albedo on both sides of the split, as rain darkens the
///   world's porous surfaces, and lifts a highlight of the key light and the rim: clothes and hair
///   wholly, skin by half, eyes not at all.
/// - **Dusting** lays snow's white over what faces the sky, lit by the same split.
/// - **The waterline** soaks every point below it, whatever the wetness, and washes the dusting off
///   there: wading, or come out of the water.
///
/// [`Self::DRY`] draws exactly what the character drew before weather.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CharacterWeather {
    /// How wet it is, 0 (dry) to 1 (soaked), clamped to that range.
    pub wetness: f32,
    /// How much snow dusts what faces up, 0 to 1, clamped to that range.
    pub dusting: f32,
    /// The height in world space under which it is soaked, if any.
    pub waterline: Option<f32>,
}

impl CharacterWeather {
    /// No weather: the character as authored.
    pub const DRY: Self = Self { wetness: 0.0, dusting: 0.0, waterline: None };

    /// Whether the renderer can draw by it: every value finite.
    pub fn is_valid(&self) -> bool {
        self.wetness.is_finite() && self.dusting.is_finite() && self.waterline.is_none_or(f32::is_finite)
    }
}

/// A character's body this frame, as a capsule in world space: every point within `radius` of
/// the segment from `base` (the lower sphere's centre) to `top` (its head), and its part in the characters'
/// shadows of each other (`role`). Its shadow on the ground, the environment and the other
/// characters is cast from it (M1 R4, M5 L12, spec §5.12 "Lighting"):
///
/// - **On desktop** each character near the camera draws a shadow map of its own, a
///   high-resolution frustum from the key light around its body and its instances' bounds, which
///   environment surfaces receive: crisp contact shadows under its feet. The other characters
///   receive it too, up to the tier's few nearest along the light; its own instances never do.
/// - **On phones,** and for characters past the desktop's maps or [`ShadowRole::Ambient`], the
///   capsule itself casts a soft shadow onto environment surfaces and the other characters.
///
/// The instances listed with equal bodies are one character, which casts one shadow; a character
/// drawn as several instances lists the same body with each (and the same state, so its parts
/// share one entry: see [`CharacterInstance`]). Capsule AO (W5) reads the body too: each
/// character's ambient takes what the other bodies leave of it, each body once however many
/// instances list it. A body of radius 0 (the default) casts no shadow of a character's own,
/// nor capsule AO: the character still receives the world's.
///
/// Its `detail` says whether the character may draw at a coarser level of detail (M5 D5): the
/// body is what makes a character's parts one, so its parts choose their level together.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CharacterBody {
    /// Place this one radius above the feet of an upright character. Grass and snow
    /// check the bottom of the capsule against what it stands on.
    pub base: Vec3,
    pub top: Vec3,
    pub radius: f32,
    pub role: ShadowRole,
    pub detail: CharacterDetail,
    pub footing: Footing,
}

/// Whether a character stands on anything, as the stage knows it: the renderer has only the terrain to tell by, and a
/// character may stand on a bridge over it, or hang still over either at a jump's top.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Footing {
    /// Nobody said: it stands where the terrain lies right under its feet, and anywhere in a world without one.
    #[default]
    Unknown,
    /// On whatever surface lies at this world height under it: the ground, a bridge, a floor.
    On(f32),
    /// On nothing: it jumps, falls, climbs or swims.
    Air,
}

/// Whether a character may draw at a coarser level of detail (M5 D5, spec §5.12 "Scene and
/// draws"), as the stage resolves it each frame: the renderer never guesses who matters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CharacterDetail {
    /// Always its meshes' first level, in every view: the character the player controls and
    /// whoever is on the field with it, what they hold, and every character in a cutscene's or a
    /// cut-in's shot. The default, so a character nobody marks never goes coarser.
    #[default]
    Whole,
    /// Each view chooses its level by its meshes' cooked error projected to pixels, with
    /// hysteresis, as it chooses a static instance's: enemies, a zone's ambient characters,
    /// stand-ins off the field. Its parts take one level, chosen by the character's bounds. Only
    /// a character whose body casts ([`CharacterBody::casts`]) can be told apart from its parts,
    /// so one with no body stays whole.
    ByError,
}

/// A character's part in the characters' shadows of each other (M5 L12, spec §5.12 "Lighting"):
/// whether it takes the other characters' shadows and draws a map of its own on desktop. The hook
/// a crowd's ambient characters (C10, C11) take, so that dozens of them never sample each other's
/// shadows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ShadowRole {
    /// The party and named characters (enemies, bosses, whoever a scene is about): it draws a map
    /// of its own on desktop while it is among the nearest the camera, and it receives the other
    /// characters' shadows, their maps or their capsules, up to the tier's
    /// [`ShadowSettings::others`](crate::ShadowSettings::others).
    #[default]
    Named,
    /// A crowd's ambient character: it casts only its capsule, on every tier, onto the world and
    /// the named characters, and it receives no other character's shadow, only the world's.
    Ambient,
}

impl CharacterBody {
    /// A named character's capsule from `base` to `top`, `radius` thick.
    pub fn capsule(base: Vec3, top: Vec3, radius: f32) -> Self {
        Self {
            base,
            top,
            radius,
            role: ShadowRole::Named,
            detail: CharacterDetail::Whole,
            footing: Footing::Unknown,
        }
    }

    /// The same body with `footing`.
    pub fn with_footing(self, footing: Footing) -> Self {
        Self { footing, ..self }
    }

    /// The same body with `role`.
    pub fn with_role(self, role: ShadowRole) -> Self {
        Self { role, ..self }
    }

    /// The same body with `detail` (M5 D5).
    pub fn with_detail(self, detail: CharacterDetail) -> Self {
        Self { detail, ..self }
    }

    /// Whether the renderer can draw by it: finite, with a radius of 0 or more.
    pub fn is_valid(&self) -> bool {
        self.base.is_finite() && self.top.is_finite() && self.radius.is_finite() && self.radius >= 0.0
    }

    /// Whether it casts a shadow: a radius above 0.
    pub fn casts(&self) -> bool {
        self.radius > 0.0
    }

    /// The body moved by `transform`: its ends placed, its radius grown by the transform's
    /// largest stretch, so it still holds the body it held. For rotation and scale that's the
    /// largest scale; a sheared transform grows it by a bound that never falls short.
    pub fn transformed(&self, transform: Mat4) -> Self {
        let footing = match self.footing {
            Footing::On(height) => {
                Footing::On(transform.transform_point3(Vec3::new(self.base.x, height, self.base.z)).y)
            }
            footing => footing,
        };
        Self {
            base: transform.transform_point3(self.base),
            top: transform.transform_point3(self.top),
            radius: self.radius * crate::bounds::max_stretch(transform),
            footing,
            ..*self
        }
    }
}

/// A point or spot light (spec §5.12 "Lighting"). The anime character shader adds it to the
/// sun's light within the same two-tone model: the same light/shadow split and authored shadow
/// color, in the light's color (see `anime_character.wgsl`).
///
/// Its brightness is `color × intensity` wherever it is near, fading smoothly to nothing at
/// `range`, with no inverse-square hot spot: an intensity of 1 lights a surface next to it as
/// brightly as a unit sun.
///
/// The renderer ignores a light that can't light anything: a range under a millimeter or not
/// finite, an intensity that isn't positive, a black or non-finite color, or a spot without a
/// direction. Negative color channels count as 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocalLight {
    /// World-space position.
    pub position: Vec3,
    /// Linear RGB.
    pub color: Vec3,
    pub intensity: f32,
    /// Distance in meters at which the light has faded to nothing.
    pub range: f32,
    pub kind: LightKind,
}

/// The shape of a [`LocalLight`]'s light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LightKind {
    /// Light in every direction.
    Point,
    /// A cone along `direction` (need not be normalized): full brightness within
    /// `inner_angle` of it, fading smoothly to nothing at `outer_angle`. Both are half-angles in
    /// radians, at most π; an inner angle beyond the outer one is taken as the outer one.
    ///
    /// `shadow`: its author asks it to cast shadows (M5 L16). On a tier that casts spot shadows
    /// ([`ShadowSettings::spots`](crate::ShadowSettings::spots)) the renderer gives it a cached tile
    /// while it is among the flagged spots nearest the view; one wider than 120° casts nothing.
    Spot { direction: Vec3, inner_angle: f32, outer_angle: f32, shadow: bool },
}

/// One drawn mesh, as an instance delta carries it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshInstance {
    pub id: InstanceId,
    pub mesh: MeshHandle,
    /// Object to world. Mirroring (negative determinant) is not supported yet: it flips
    /// winding, so the anime character and outline passes would cull the wrong faces.
    pub transform: Mat4,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_is_reverse_z_with_infinite_far() {
        let camera = CameraData::look_at(Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO, Vec3::Y, 1.0, 1.5, 0.1);
        let depth = |z: f32| {
            let clip = camera.proj * camera.view * Vec3::new(0.0, 0.0, z).extend(1.0);
            clip.z / clip.w
        };
        assert!((depth(4.9) - 1.0).abs() < 1e-5, "near plane maps to 1");
        assert!(depth(0.0) > depth(-100.0), "nearer is greater");
        assert!(depth(-1.0e7) > 0.0 && depth(-1.0e7) < 1.0e-6, "far away approaches 0");
    }

    fn fill(packet: &mut FramePacket, instances: u64) {
        let camera = CameraData::look_at(Vec3::Z, Vec3::ZERO, Vec3::Y, 1.0, 1.0, 0.1);
        packet.views.push(ViewData::new(camera));
        packet.sun.intensity = 2.0;
        packet.celestial.sphere = Quat::from_rotation_x(0.5);
        packet.sky_layers.stars = 1.0;
        packet.sky_layers.clouds.coverage = 0.5;
        packet.sky_material = Some(MaterialHandle::from_raw(3));
        packet.fog.far.density = 0.01;
        packet.shadow_tint = Vec3::splat(0.4);
        packet.weather = Weather { wetness: 0.5, puddles: 0.25, snow: 0.125, sand: 0.0625, ice: 0.5 };
        packet.wind = WindField::new(Wind { direction: Vec3::Z, strength: 1.5, gustiness: 0.5 });
        packet.day_night = 1.0;
        packet.emission_scale = 0.25;
        packet.time_seconds = 1.5;
        packet.lights.push(LocalLight {
            position: Vec3::Y,
            color: Vec3::ONE,
            intensity: 1.0,
            range: 2.0,
            kind: LightKind::Point,
        });
        let lighting = CharacterLighting::unstyled(DirectionalLight::default());
        let face = CharacterFace {
            expression: FaceExpression { blush: 0.5, gloom: 0.0 },
            ..CharacterFace::default()
        };
        let body = CharacterBody::capsule(Vec3::ZERO, Vec3::Y, 0.25);
        packet.characters.push(CharacterInstance {
            id: InstanceId(0),
            lighting,
            face,
            body,
            opacity: 1.0,
            drive: MaterialDrive::NONE,
        });
        for id in 0..instances {
            packet.instances.changed.push(MeshInstance {
                id: InstanceId(id),
                mesh: MeshHandle::from_raw(0),
                transform: Mat4::IDENTITY,
            });
        }
        packet.instances.removed.push(InstanceId(99));
        let palette = (0..3).map(|joint| Affine3A::from_translation(Vec3::splat(joint as f32)));
        packet.push_skinned(InstanceId(0), palette, [0.5, 1.0]);
        packet.push_skinned(InstanceId(1), [Affine3A::IDENTITY], []);
        let inset = InsetView::new(2, camera, (64, 96), AmbientLight::default());
        packet.push_inset(inset, [InstanceId(1), InstanceId(2)]);
    }

    #[test]
    fn an_inset_names_its_own_instances() {
        let mut packet = FramePacket::default();
        fill(&mut packet, 2);
        let camera = packet.views[0].camera;
        packet.push_inset(InsetView::new(5, camera, (8, 8), AmbientLight::default()), [InstanceId(7)]);
        let [first, second] = [packet.insets[0], packet.insets[1]];
        assert_eq!(packet.inset_instances(&first), Some(&[InstanceId(1), InstanceId(2)][..]));
        assert_eq!(packet.inset_instances(&second), Some(&[InstanceId(7)][..]));
        let past = InsetView { instances: PacketRange { start: 2, len: 9 }, ..second };
        assert_eq!(packet.inset_instances(&past), None);
    }

    #[test]
    fn only_the_first_nonempty_view_of_each_inset_is_used() {
        let mut packet = FramePacket::default();
        fill(&mut packet, 2);
        let valid = packet.insets[0];
        packet.insets[0].size.0 = 0;
        packet.push_inset(valid, [InstanceId(7)]);
        packet.push_inset(valid, [InstanceId(8)]);
        packet.push_inset(InsetView { inset: 3, ..valid }, [InstanceId(9)]);
        packet.push_inset(InsetView { inset: 4, ..valid }, [InstanceId(10)]);
        let subjects =
            packet.active_insets().flat_map(|view| packet.inset_instances(view).expect("valid range"));
        assert!(subjects.copied().eq([InstanceId(7), InstanceId(9)]));
    }

    #[test]
    fn ring_numbers_frames_and_starts_each_packet_empty() {
        let mut ring = FramePacketRing::new();
        assert_eq!(ring.current(), &FramePacket::default(), "an empty frame 0 before the first begin");
        for frame in 1..=7 {
            let packet = ring.begin();
            assert_eq!(packet.frame, frame);
            assert_eq!(packet, &FramePacket { frame, ..FramePacket::default() }, "reset completely");
            fill(packet, 4);
            assert_eq!(ring.current().instances.changed.len(), 4);
        }
    }

    /// A packet begun after one carrying casters' reaches (M6 H5) carries none: every instance list starts empty,
    /// however many frames each slot of the ring has carried them.
    #[test]
    fn a_packet_begun_after_one_carrying_reaches_carries_none() {
        let mut ring = FramePacketRing::new();
        for frame in 1..=3 * RING_SIZE as u64 {
            let packet = ring.begin();
            assert_eq!(packet.instances, InstanceDeltas::default(), "frame {frame} begins empty");
            fill(packet, 2);
            packet.instances.reaches.extend((0..2).map(|id| (InstanceId(id), CasterReach::Fresh)));
        }
    }

    #[test]
    fn warm_packets_reuse_their_storage() {
        let mut ring = FramePacketRing::new();
        // Warm every slot once.
        for _ in 0..RING_SIZE {
            fill(ring.begin(), 8);
        }
        let storage = |packet: &FramePacket| {
            (
                packet.views.as_ptr(),
                packet.views.capacity(),
                packet.lights.as_ptr(),
                packet.characters.as_ptr(),
                packet.instances.changed.as_ptr(),
                packet.instances.changed.capacity(),
                packet.instances.removed.as_ptr(),
                packet.skinned.as_ptr(),
                packet.palettes.as_ptr(),
                packet.morph_weights.as_ptr(),
                packet.insets.as_ptr(),
                packet.inset_instances.as_ptr(),
            )
        };
        let warm: Vec<_> = ring.packets.iter().map(storage).collect();
        for _ in 0..3 * RING_SIZE {
            fill(ring.begin(), 8);
        }
        let reused: Vec<_> = ring.packets.iter().map(storage).collect();
        assert_eq!(warm, reused, "no packet vector was reallocated");
    }

    #[test]
    fn head_bases_turn_with_the_head_and_orthonormalize() {
        let turned = HeadBasis::turned(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2));
        assert!(turned.forward.abs_diff_eq(Vec3::X, 1e-6) && turned.up.abs_diff_eq(Vec3::Y, 1e-6));
        let (forward, up) = HeadBasis { forward: Vec3::new(0.0, 0.0, 3.0), up: Vec3::new(0.0, 2.0, 1.0) }
            .orthonormalized()
            .expect("a basis");
        assert_eq!((forward, up), (Vec3::Z, Vec3::Y), "up loses its forward part");
        assert_eq!(HeadBasis { forward: Vec3::ZERO, up: Vec3::Y }.orthonormalized(), None);
        assert_eq!(HeadBasis { forward: Vec3::Y, up: Vec3::NEG_Y }.orthonormalized(), None, "parallel");
        assert_eq!(HeadBasis { forward: Vec3::Z, up: Vec3::splat(f32::NAN) }.orthonormalized(), None);
    }

    #[test]
    fn faces_are_valid_with_a_basis_and_finite_weights() {
        assert!(CharacterFace::default().is_valid(), "at rest");
        let tilted = HeadBasis { forward: Vec3::new(0.0, 0.0, 3.0), up: Vec3::new(0.0, 2.0, 1.0) };
        assert!(CharacterFace { head: tilted, ..CharacterFace::default() }.is_valid());
        let broken = [
            CharacterFace { head: HeadBasis { forward: Vec3::Y, up: Vec3::Y }, ..CharacterFace::default() },
            CharacterFace {
                expression: FaceExpression { blush: f32::NAN, gloom: 0.0 },
                ..CharacterFace::default()
            },
            CharacterFace {
                expression: FaceExpression { blush: 0.0, gloom: f32::INFINITY },
                ..CharacterFace::default()
            },
        ];
        for face in broken {
            assert!(!face.is_valid(), "{face:?}");
        }
        // Weights outside [0, 1] are valid: the shader clamps them.
        let strong = CharacterFace {
            expression: FaceExpression { blush: 2.0, gloom: -1.0 },
            ..CharacterFace::default()
        };
        assert!(strong.is_valid());
        let lighting = CharacterLighting::unstyled(DirectionalLight::default());
        let character = CharacterInstance {
            id: InstanceId(0),
            lighting,
            face: broken[0],
            body: CharacterBody::default(),
            opacity: 1.0,
            drive: MaterialDrive::NONE,
        };
        assert!(!character.is_valid(), "a broken face makes the entry invalid");
        assert!(CharacterInstance { face: strong, ..character }.is_valid());
    }

    #[test]
    fn bodies_are_valid_when_finite_and_cast_with_a_radius() {
        let body = CharacterBody::capsule(Vec3::ZERO, Vec3::Y, 0.3);
        assert!(body.is_valid() && body.casts());
        assert!(CharacterBody::default().is_valid(), "no shadow of its own, but valid");
        assert!(!CharacterBody::default().casts());
        for broken in [
            CharacterBody { radius: -0.1, ..body },
            CharacterBody { radius: f32::NAN, ..body },
            CharacterBody { top: Vec3::splat(f32::INFINITY), ..body },
        ] {
            assert!(!broken.is_valid(), "{broken:?}");
        }
        let lighting = CharacterLighting::unstyled(DirectionalLight::default());
        let face = CharacterFace::default();
        let broken = CharacterBody { radius: -1.0, ..body };
        assert!(
            !CharacterInstance {
                id: InstanceId(0),
                lighting,
                face,
                body: broken,
                opacity: 1.0,
                drive: MaterialDrive::NONE
            }
            .is_valid()
        );
        let moved = body.transformed(Mat4::from_scale_rotation_translation(
            Vec3::splat(2.0),
            Quat::IDENTITY,
            Vec3::X,
        ));
        assert_eq!(moved, CharacterBody::capsule(Vec3::X, Vec3::new(1.0, 2.0, 0.0), 0.6));
    }

    #[test]
    fn skinned_instances_name_their_palette_and_weights() {
        let mut packet = FramePacket::default();
        fill(&mut packet, 0);
        let [first, second] = packet.skinned[..] else { panic!("two poses") };
        assert_eq!(first.palette, PacketRange { start: 0, len: 3 });
        assert_eq!(second.palette, PacketRange { start: 3, len: 1 });
        assert_eq!(second.morph_weights, PacketRange { start: 2, len: 0 });
        let palette = packet.palette(&first).expect("in range");
        assert_eq!(palette[2].translation, Vec3::splat(2.0).into());
        assert_eq!(packet.morph_weights(&first), Some(&[0.5, 1.0][..]));
        assert_eq!(packet.palette(&second), Some(&[Affine3A::IDENTITY][..]));
        assert_eq!(packet.morph_weights(&second), Some(&[][..]));
        let outside = SkinnedInstance { palette: PacketRange { start: 3, len: 2 }, ..second };
        assert_eq!(packet.palette(&outside), None);
    }
}
