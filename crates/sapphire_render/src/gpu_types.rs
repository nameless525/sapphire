//! GPU-visible structs. Each mirrors a WGSL struct in `shaders/frame.wgsl`; the layout tests
//! in `shaders.rs` compare sizes against naga's layout of the real shader source.

use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Mat4, Vec2, Vec3};
use sapphire_assets::material;

use crate::fog::{GpuFog, GpuFogVolumes, GpuUnderwater};
use crate::lights::LightUniforms;
use crate::lights::capsule_bins::UNBINNED_CAPSULES;
use crate::near::DepthFade;
use crate::{CameraData, FramePacket};

/// Per-frame constants (WGSL `FrameUniforms`, group 0).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct FrameUniforms {
    /// xyz: unit vector toward the world's key light (`FramePacket::sun`); characters take their
    /// light rigs' instead.
    pub sun_direction: [f32; 4],
    /// rgb: the world's key light's color × intensity.
    pub sun_radiance: [f32; 4],
    pub sky_zenith: [f32; 4],
    pub sky_horizon: [f32; 4],
    pub sky_ground: [f32; 4],
    /// x: presentation time in seconds (`FramePacket::time_seconds`), wrapped in `f64` to
    /// [`material::SHADER_TIME_PERIOD`], an hour, which keeps f32 precision to a fraction of a
    /// millisecond ([`material::shader_time`]). Only periodic effects read it, and those with
    /// authored rates complete whole cycles in it, so they never jump at the wrap: the anime
    /// character family packs its breaths, drift and sparkle so ([`material::whole_cycles`], review
    /// RS-003), and fog cards round their drift in the shader; star twinkle needn't. Motion that
    /// isn't periodic (cloud drift) is reduced on the CPU in `f64` instead. y: how much of the sun's light gathers
    /// into caustics under water, 0 to 1 (M6 H4, `water::sun_gathers`); z: the hours x has wrapped
    /// ([`material::shader_hours`]), for the water's own ripples, which never repeat; w: 0.
    pub time: [f32; 4],
    /// Light and list counts (see `LightUniforms`).
    pub lights: [u32; 4],
    /// The cluster grid's depth slices.
    pub clusters: [f32; 4],
    /// 0 by day, 1 at night (`FramePacket::day_night`).
    pub day_night: f32,
    /// The scale on materials' outline LOD cutoffs ([`crate::Renderer::set_outline_distance`],
    /// M1 C4).
    pub outline_distance: f32,
    /// How much of the world's authored emission shows (`FramePacket::emission_scale`, M1 W1's
    /// keyed emission), made safe by [`emission_scale()`].
    pub emission_scale: f32,
    /// 1 when this group's view reads the capsules by cluster (M5 L18, the `lights` module's
    /// `capsule_bins`): the main view's, on a frame with capsules and bins on. 0 takes the first
    /// of each list: insets, and any frame without. Set by [`Self::with_capsules`].
    pub capsule_bins: u32,
    /// rgb: ambient light from above (`FramePacket::ambient`, sky × intensity).
    pub ambient_sky: [f32; 4],
    /// rgb: ambient light from below (ground × intensity).
    pub ambient_ground: [f32; 4],
    /// rgb: the share of the key light kept in shadow (`FramePacket::shadow_tint`).
    pub shadow_tint: [f32; 4],
    /// x: wetness; y: how far puddles have filled (`FramePacket::weather`, held to 0 to 1, NaN
    /// dry), which the environment's wet surfaces read (M5 L4); both 0 is a dry frame. z: snow; w:
    /// sand (M6 Y2), which the environment's cover surfaces read (M6 V5). Frost is [`Self::cover`]'s.
    pub weather: [f32; 4],
    /// The fog over the world and the sky (`FramePacket::fog`, M1 W3).
    pub fog: GpuFog,
    /// x: the most of each capsule list a view without masks takes (M5 L18): the main view's lists'
    /// capacity, and an inset's [`UNBINNED_CAPSULES`] whatever its lists hold, since it reads no
    /// masks. yzw: 0. Set by [`Self::with_capsules`].
    pub capsules: [u32; 4],
    /// The frame's local fog volumes (`FramePacket::fog_volumes`, M6 V2), WGSL's `fog_volumes` (its `count` and
    /// its `volumes`): none until [`Self::with_fog_volumes`].
    pub fog_volumes: GpuFogVolumes,
    /// Rain on surfaces (M6 W7, `RainSurfaceSettings::uniform`): x the ring layers a puddle walks, y a ring
    /// cell's chance of a ring each period, z the walls' streaks; all 0 without rain. Set by [`Self::with_rain`].
    pub rain: [f32; 4],
    /// Where the shelter map lies (M6 W6, `ShelterTexture::place`, frame.wgsl's `shelter_height`): xy its first
    /// texel's corner, z texels a meter, w texels a side, 0 with no map. Set by [`Self::with_rain`].
    pub shelter: [f32; 4],
    /// The weather's cover past snow and sand (M6 V5, `CoverSurfaceSettings::uniform`): x frost, y the glints'
    /// strength, zw 0. Set by [`Self::with_cover`].
    pub cover: [f32; 4],
    /// The water the main view's camera is in (M6 W4, `FramePacket::underwater`), WGSL's `under_water`: zeros out
    /// of any, and in every view but the main one. Set by [`Self::with_underwater`].
    pub under_water: GpuUnderwater,
    /// Where the water's caustics stand at the frame's time (M6 H4), WGSL's `caustics`.
    pub caustics: crate::water::CausticFrame,
}

impl FrameUniforms {
    pub(crate) fn new(
        frame: &FramePacket,
        lights: LightUniforms,
        outline_distance: f32,
        fog: GpuFog,
    ) -> Self {
        let toward_sun = (-frame.sun.direction).try_normalize().unwrap_or(Vec3::Y);
        Self {
            sun_direction: toward_sun.extend(0.0).to_array(),
            sun_radiance: (frame.sun.color * frame.sun.intensity).extend(0.0).to_array(),
            sky_zenith: frame.sky.zenith.extend(1.0).to_array(),
            sky_horizon: frame.sky.horizon.extend(1.0).to_array(),
            sky_ground: frame.sky.ground.extend(1.0).to_array(),
            // NaN clamps to 0, so a bad packet draws day rather than spreading NaN.
            time: [
                material::shader_time(frame.time_seconds),
                crate::water::sun_gathers(frame),
                material::shader_hours(frame.time_seconds),
                0.0,
            ],
            lights: lights.lights,
            clusters: lights.clusters,
            day_night: frame.day_night,
            outline_distance,
            emission_scale: emission_scale(frame.emission_scale),
            // Set as the frame records, once its capsules are binned.
            capsule_bins: 0,
            capsules: [UNBINNED_CAPSULES as u32, 0, 0, 0],
            rain: [0.0; 4],
            shelter: [0.0; 4],
            cover: [0.0; 4],
            ambient_sky: (frame.ambient.sky * frame.ambient.intensity).extend(0.0).to_array(),
            ambient_ground: (frame.ambient.ground * frame.ambient.intensity).extend(0.0).to_array(),
            shadow_tint: frame.shadow_tint.extend(0.0).to_array(),
            weather: {
                let weather = frame.weather.clamped();
                [weather.wetness, weather.puddles, weather.snow, weather.sand]
            },
            fog,
            fog_volumes: GpuFogVolumes::default(),
            under_water: GpuUnderwater::default(),
            caustics: crate::water::CausticFrame::new(frame.time_seconds, toward_sun),
        }
    }

    /// These constants with the water the main view's camera is in (M6 W4).
    pub(crate) fn with_underwater(self, under_water: GpuUnderwater) -> Self {
        Self { under_water, ..self }
    }

    /// These constants with the frame's fog volumes.
    pub(crate) fn with_fog_volumes(self, fog_volumes: GpuFogVolumes) -> Self {
        Self { fog_volumes, ..self }
    }

    /// These constants as an inset's (M5 L18): the capsules are binned for the main view's clusters,
    /// so an inset takes the first of each list, at most [`UNBINNED_CAPSULES`], however many the
    /// lists hold for the main view's masks.
    pub(crate) fn inset_capsules(self) -> Self {
        self.with_capsules(false, UNBINNED_CAPSULES)
    }

    /// These constants with the rain on surfaces `rain` and the shelter map's `place` (M6 W7).
    pub(crate) fn with_rain(self, rain: [f32; 4], place: [f32; 4]) -> Self {
        Self { rain, shelter: place, ..self }
    }

    /// These constants with the weather's cover past snow and sand (M6 V5).
    pub(crate) fn with_cover(self, cover: [f32; 4]) -> Self {
        Self { cover, ..self }
    }

    /// These constants with their view reading the capsules by cluster where `masks` (M5 L18), and
    /// otherwise taking the first `limit` capsules of each list at most.
    pub(crate) fn with_capsules(self, masks: bool, limit: usize) -> Self {
        Self { capsule_bins: u32::from(masks), capsules: [limit as u32, 0, 0, 0], ..self }
    }
}

/// The packet's emission scale as shaders read it: never negative, and 1 (as authored) for a
/// value that isn't finite, so a bad packet can't take every material's emission, or with it
/// the whole world, to infinity or NaN.
pub(crate) fn emission_scale(scale: f32) -> f32 {
    if scale.is_finite() { scale.max(0.0) } else { 1.0 }
}

/// One view: a camera rendering into a target of a given size (WGSL `ViewUniforms`, group 1,
/// bound with a dynamic offset).
///
/// Under temporal AA (M1 R7) the projection is jittered by a sub-pixel offset each frame, and
/// every matrix that maps to clip space carries it, so every pass rasterizes the same jittered
/// samples. Velocity must not move with the jitter, so the view also keeps its unjittered
/// `clip_from_world`, and `previous_clip_from_world` is unjittered too.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct ViewUniforms {
    pub view_from_world: [[f32; 4]; 4],
    /// Jittered under temporal AA.
    pub clip_from_view: [[f32; 4]; 4],
    /// Jittered under temporal AA.
    pub clip_from_world: [[f32; 4]; 4],
    /// The inverse of the jittered `clip_from_world`.
    pub world_from_clip: [[f32; 4]; 4],
    /// The unjittered `clip_from_world` in the last frame this view drew, for velocity.
    pub previous_clip_from_world: [[f32; 4]; 4],
    /// xyz: camera position.
    pub position: [f32; 4],
    /// xy: target size in pixels; zw: reciprocals.
    pub viewport: [f32; 4],
    /// `clip_from_world` without the jitter: what velocity compares with the last frame's.
    pub unjittered_clip_from_world: [[f32; 4]; 4],
    /// xy: this frame's jitter in pixels, x right and y down (the image moves by it); zw: the
    /// same in NDC. Zero without temporal AA.
    pub jitter: [f32; 4],
    /// x: the proximity fade's turn this frame (M1 C7, [`crate::temporal::fade_turn`]): a
    /// sixteenth under temporal AA, 0 without and in every other view. y: 1 in a shadow cascade
    /// past the first, where the foliage field's casters drop leaf flutter (M6 G3,
    /// [`Self::without_flutter`]); 0 in every other view. zw: how foliage fades near the eye
    /// ([`DepthFade`]): 0, not at all, in every view but the main one.
    pub dither: [f32; 4],
    /// What keeps outlines whole below render scale 1 (M4 T6, `whole_line` in outline.wgsl):
    /// x, the output's height over this target's (1 at scale 1, and in every view but the main
    /// one); y, the narrowest line this target's samples draw without gaps, in its pixels: their
    /// spacing, 1 single-sampled and 1/n under n× MSAA. zw hold the reciprocal output dimensions.
    pub lines: [f32; 4],
    /// x: the frame's fog volumes a ray through this view's pixels can reach, a bit each by its slot (M6 W28b,
    /// [`GpuFogVolumes::seen`]): every one ([`ALL_FOG_VOLUMES`]) but in the main view, which takes those its
    /// frustum leaves in ([`Self::seeing_fog_volumes`]). yzw: 0.
    pub fog_volumes: [u32; 4],
    /// How the environment's surfaces fade near the eye (the `near` module). xy: the fade's lanes
    /// ([`DepthFade::lanes`]), 0, not at all, in every view but the main one; z: the height under which a floor below
    /// the eye stays whole. w: 0.
    pub solids: [f32; 4],
}

/// Every fog volume's bit, as a view that leaves none out has them (M6 W28b; `FOG_EVERY_VOLUME` in `frame.wgsl`).
pub(crate) const ALL_FOG_VOLUMES: u32 = u32::MAX;

impl ViewUniforms {
    /// The view from `camera` into a target of `size` pixels, jittered by `jitter` pixels (x
    /// right, y down; zero without temporal AA), which drew the last frame with the unjittered
    /// `previous_clip_from_world` (its own `proj × view` on the first frame).
    pub(crate) fn new(
        camera: &CameraData,
        (width, height): (u32, u32),
        previous_clip_from_world: Mat4,
        jitter: [f32; 2],
    ) -> Self {
        let (width, height) = (width as f32, height as f32);
        let clip_from_view = jittered_projection(camera.proj, jitter, (width, height));
        let clip_from_world = clip_from_view * camera.view;
        let ndc = jitter_ndc(jitter, (width, height));
        Self {
            view_from_world: camera.view.to_cols_array_2d(),
            clip_from_view: clip_from_view.to_cols_array_2d(),
            clip_from_world: clip_from_world.to_cols_array_2d(),
            world_from_clip: clip_from_world.inverse().to_cols_array_2d(),
            previous_clip_from_world: previous_clip_from_world.to_cols_array_2d(),
            position: camera.position.extend(1.0).to_array(),
            viewport: [width, height, width.recip(), height.recip()],
            unjittered_clip_from_world: (camera.proj * camera.view).to_cols_array_2d(),
            jitter: [jitter[0], jitter[1], ndc.x, ndc.y],
            dither: [0.0; 4],
            lines: [1.0, 1.0, width.recip(), height.recip()],
            fog_volumes: [ALL_FOG_VOLUMES, 0, 0, 0],
            solids: [0.0; 4],
        }
    }

    /// The view with the proximity fade's dither turned by `turn` this frame (M1 C7).
    pub(crate) fn with_fade_turn(self, turn: f32) -> Self {
        Self { dither: [turn, self.dither[1], self.dither[2], self.dither[3]], ..self }
    }

    /// The view with foliage near its eye fading by `fade`.
    pub(crate) fn with_foliage_fade(self, fade: DepthFade) -> Self {
        let [gone, per_metre] = fade.lanes();
        Self { dither: [self.dither[0], self.dither[1], gone, per_metre], ..self }
    }

    /// The view with the environment's surfaces near its eye fading by `fade`, but for floors under `floor`.
    pub(crate) fn with_solid_fade(self, fade: DepthFade, floor: f32) -> Self {
        let [gone, per_metre] = fade.lanes();
        Self { solids: [gone, per_metre, floor, 0.0], ..self }
    }

    /// The view as a shadow cascade's past the first (M6 G3): field plants cast without leaf flutter
    /// there, a motion finer than those maps' texels, keeping sway and bend (`foliage.wgsl`'s
    /// `caster_weights`).
    pub(crate) fn without_flutter(self) -> Self {
        Self { dither: [self.dither[0], 1.0, self.dither[2], self.dither[3]], ..self }
    }

    /// The view as the scene's, upscaled to an `output` of that many pixels, its target drawn
    /// with `samples` samples a pixel (M4 T6): below render scale 1 its outlines keep the pixels
    /// they cover at scale 1, up to their samples' spacing. At scale 1 the ratio is exactly 1, and
    /// lines draw as they did.
    pub(crate) fn upscaled_to(self, output: (u32, u32), samples: u32) -> Self {
        let ratio = output.1 as f32 / self.viewport[1];
        Self {
            lines: [
                ratio,
                (samples.max(1) as f32).recip(),
                (output.0 as f32).recip(),
                (output.1 as f32).recip(),
            ],
            ..self
        }
    }

    /// The view with its pixels' rays taking only the frame's fog volumes whose bits `seen` has (M6 W28b): the main
    /// view's, by [`GpuFogVolumes::seen`].
    pub(crate) fn seeing_fog_volumes(self, seen: u32) -> Self {
        Self { fog_volumes: [seen, 0, 0, 0], ..self }
    }
}

/// `jitter` pixels (x right, y down) in NDC for a target of `size` pixels: NDC spans 2 units
/// across the target, and its y runs up.
fn jitter_ndc(jitter: [f32; 2], (width, height): (f32, f32)) -> Vec2 {
    Vec2::new(2.0 * jitter[0] / width, -2.0 * jitter[1] / height)
}

/// `proj` with its image moved by `jitter` pixels: a translation in clip space by the NDC offset
/// times w, which leaves depth and every other entry of a perspective projection alone (its
/// focal lengths, which outline widths read, included). Exactly `proj` for a zero jitter.
pub(crate) fn jittered_projection(proj: Mat4, jitter: [f32; 2], size: (f32, f32)) -> Mat4 {
    if jitter == [0.0, 0.0] {
        return proj;
    }
    Mat4::from_translation(jitter_ndc(jitter, size).extend(0.0)) * proj
}

/// One mesh instance (WGSL `InstanceData`, storage buffer indexed by instance). 192 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct InstanceData {
    pub world_from_object: [[f32; 4]; 4],
    /// Inverse-transpose of the upper 3×3, as WGSL `mat3x3<f32>` (columns padded to 16 bytes).
    pub normal_from_object: [[f32; 4]; 3],
    /// `world_from_object` in the last frame drawn, for velocity: equal to it unless the
    /// instance moved since.
    pub previous_world_from_object: [[f32; 4]; 4],
    /// The instance's entry in the frame's character buffer: 0, the world's key light, unless
    /// the frame lists it as a character (see the `characters` module).
    pub character: u32,
    /// How far its character has faded (M1 C7, 1 − [`CharacterInstance::opacity`]): 0 drawn
    /// whole. The prepasses' faded pipelines dither by it.
    ///
    /// [`CharacterInstance::opacity`]: crate::CharacterInstance::opacity
    pub fade: f32,
    /// How far its character has dissolved (M5 L11, [`MaterialDrive::dissolved`]): 0 whole.
    /// The prepasses' masked pipelines cut by it, as by the fade.
    ///
    /// [`MaterialDrive::dissolved`]: crate::MaterialDrive::dissolved
    pub dissolve: f32,
    /// 1 for an instance that never fades near the eye ([`InstanceDeltas::unfading`]), 0 for every other.
    ///
    /// [`InstanceDeltas::unfading`]: crate::InstanceDeltas::unfading
    pub unfading: u32,
}

impl InstanceData {
    /// A new instance at `transform`, with no motion yet.
    pub(crate) fn new(transform: Mat4) -> Self {
        let mut data = Self::zeroed();
        data.set_transform(transform);
        data.previous_world_from_object = data.world_from_object;
        data
    }

    /// Moves the instance to `transform`, keeping where it was last drawn.
    pub(crate) fn set_transform(&mut self, transform: Mat4) {
        let inverse = Mat3::from_mat4(transform).inverse();
        // A degenerate (zero-scale) transform has no inverse; its triangles have no area anyway.
        let normal = if inverse.is_finite() { inverse.transpose() } else { Mat3::IDENTITY };
        self.world_from_object = transform.to_cols_array_2d();
        self.normal_from_object = [
            normal.x_axis.extend(0.0).to_array(),
            normal.y_axis.extend(0.0).to_array(),
            normal.z_axis.extend(0.0).to_array(),
        ];
    }

    /// After a frame drew it: its next frame starts where this one ended. Returns whether it
    /// moved in this frame, in which case it must be uploaded once more to come to rest.
    pub(crate) fn settle(&mut self) -> bool {
        let moved = self.previous_world_from_object != self.world_from_object;
        self.previous_world_from_object = self.world_from_object;
        moved
    }
}

/// One draw record: which instance and which material a draw uses, and how to decode its
/// mesh's vertices. Read by the vertex shaders as instance-step vertex attributes (WGSL
/// `DrawRecord`, locations 5–9) from slot 0. See the crate docs on submission paths. 48 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct DrawData {
    pub instance: u32,
    pub material: u32,
    pub dequantize: Dequantize,
}

/// A mesh's vertex dequantization: object position = `position_offset + position_scale × p`,
/// `uv = uv_transform.xy + uv_transform.zw × uv`, with `p` and `uv` as the vertex fetch reads
/// them (see `sapphire_assets::mesh::ArchivedVertexStreams::position_transform`). 40 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct Dequantize {
    pub position_offset: [f32; 3],
    pub position_scale: [f32; 3],
    pub uv_transform: [f32; 4],
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Weather;

    #[test]
    fn the_emission_scale_reaches_shaders_finite_and_never_negative() {
        let uniforms = |scale: f32| {
            let frame = FramePacket { emission_scale: scale, ..FramePacket::default() };
            FrameUniforms::new(&frame, LightUniforms::default(), 1.0, GpuFog::default()).emission_scale
        };
        assert_eq!(uniforms(1.0), 1.0, "the default: as authored");
        assert_eq!((uniforms(0.15), uniforms(2.5), uniforms(0.0)), (0.15, 2.5, 0.0));
        assert_eq!(uniforms(-0.5), 0.0, "none, never a negative light");
        assert_eq!((uniforms(f32::NAN), uniforms(f32::INFINITY)), (1.0, 1.0), "as authored");
    }

    /// The weather's four lanes (M6 Y2): wetness, puddles, snow and sand, each held to 0 to 1; ice
    /// isn't among them.
    #[test]
    fn the_weather_fills_its_four_lanes() {
        let lanes = |weather: Weather| {
            let frame = FramePacket { weather, ..FramePacket::default() };
            FrameUniforms::new(&frame, LightUniforms::default(), 1.0, GpuFog::default()).weather
        };
        assert_eq!(lanes(Weather::DRY), [0.0; 4]);
        let cover = Weather { wetness: 0.25, puddles: 0.5, snow: 0.75, sand: 0.125, ice: 1.0 };
        assert_eq!(lanes(cover), [0.25, 0.5, 0.75, 0.125]);
        assert_eq!(lanes(Weather { snow: 2.0, sand: f32::NAN, ..Weather::DRY }), [0.0, 0.0, 1.0, 0.0]);
    }

    /// Outlines keep whole below render scale 1 by the view's `lines` (M4 T6): at scale 1 the
    /// ratio must be exactly 1, so lines draw as they did, bit for bit.
    #[test]
    fn views_tell_outlines_their_scale_and_sample_spacing() {
        let camera = CameraData::look_at(Vec3::Z, Vec3::ZERO, Vec3::Y, 0.8, 16.0 / 9.0, 0.05);
        let view = |size, output, samples| {
            ViewUniforms::new(&camera, size, Mat4::IDENTITY, [0.0; 2]).upscaled_to(output, samples).lines
        };
        assert_eq!(ViewUniforms::new(&camera, (640, 360), Mat4::IDENTITY, [0.0; 2]).lines[..2], [1.0, 1.0]);
        for rows in [360, 361, 592, 1080, 1170, 2160] {
            assert_eq!(view((640, rows), (640, rows), 1)[0], 1.0, "{rows} rows at scale 1");
        }
        assert_eq!(view((448, 252), (640, 360), 1)[..2], [360.0 / 252.0, 1.0], "0.7, single-sampled");
        assert_eq!(view((640, 299), (1280, 592), 4)[..2], [592.0 / 299.0, 0.25], "4× MSAA's spacing");
    }

    /// At the output's size each axis maps independently, since scaled_size rounds them
    /// independently. Also keep the cases where using the height for both axes went out of bounds.
    #[test]
    fn resolved_pixels_read_the_scene_at_their_own_centres() {
        use crate::quality::TierTable;
        use crate::quality::dynamic::STEP;
        use crate::quality::ladder::{LadderState, Rung};
        use crate::renderer::{MIN_RENDER_SCALE, scaled_size};
        const OUTPUTS: [(u32, u32); 30] = [
            (1280, 720),
            (1280, 800),
            (1366, 768),
            (1440, 900),
            (1536, 864),
            (1600, 900),
            (1680, 1050),
            (1920, 1080),
            (1920, 1200),
            (2560, 1080),
            (2560, 1440),
            (2560, 1600),
            (2880, 1800),
            (3024, 1964),
            (3440, 1440),
            (3456, 2234),
            (3840, 1600),
            (3840, 2160),
            (5120, 1440),
            (5120, 2160),
            (5120, 2880),
            (1280, 590),
            (1600, 740),
            (2400, 1080),
            (2532, 1170),
            (2556, 1179),
            (2796, 1290),
            (3120, 1440),
            (2388, 1668),
            (2732, 2048),
        ];
        let camera = CameraData::look_at(Vec3::Z, Vec3::ZERO, Vec3::Y, 0.8, 16.0 / 9.0, 0.05);
        let table = TierTable::shipped();
        let reduced =
            ViewUniforms::new(&camera, (956, 538), Mat4::IDENTITY, [0.0; 2]).upscaled_to((1366, 768), 1);
        let x = 1202.5 * reduced.lines[2] * reduced.viewport[0];
        assert!((x - 841.574).abs() < 0.001, "{x}");
        let mut past_the_edge = Vec::new();
        for tier in table.tiers() {
            let floor = tier.resolution.dynamic_floor;
            let mut factors: Vec<f32> = (0..=20).map(|step| (1.0 - step as f32 * STEP).max(floor)).collect();
            factors.extend(tier.ladder.iter().filter_map(|rung| match rung {
                Rung::Scale(scale) => Some(*scale),
                _ => None,
            }));
            factors.push(LadderState::of(&tier.ladder).scale);
            for output in OUTPUTS {
                let base = tier.resolution.base_scale(output.1);
                for &factor in &factors {
                    let scale = (base * factor).clamp(MIN_RENDER_SCALE, 1.0);
                    let scene = scaled_size(output, scale);
                    let [ratio, _, dx, dy] = ViewUniforms::new(&camera, scene, Mat4::IDENTITY, [0.0; 2])
                        .upscaled_to(output, 1)
                        .lines;
                    let last = (output.0 - 1, output.1 - 1);
                    let unheld =
                        (((last.0 as f32 + 0.5) / ratio) as u32, ((last.1 as f32 + 0.5) / ratio) as u32);
                    let what = format!("{} at {output:?}, scale {scale}: scene {scene:?}", tier.id);
                    assert_eq!(((last.0 as f32 + 0.5) * dx * scene.0 as f32) as u32, scene.0 - 1, "{what}");
                    assert_eq!(((last.1 as f32 + 0.5) * dy * scene.1 as f32) as u32, scene.1 - 1, "{what}");
                    assert!(unheld.1 < scene.1, "{what}: the last row lands on {}", unheld.1);
                    assert!(unheld.0 <= scene.0 + 1, "{what}: the last column lands on {}", unheld.0);
                    if unheld.0 >= scene.0 {
                        past_the_edge.push((tier.id, output, scene));
                    }
                }
            }
        }
        let desktop_high = crate::quality::TierId::DesktopHigh;
        assert!(
            past_the_edge.contains(&(desktop_high, (5120, 2160), (3413, 1440))),
            "the review's case: {past_the_edge:?}"
        );
    }

    #[test]
    fn normal_matrix_handles_non_uniform_and_degenerate_scale() {
        let data = InstanceData::new(Mat4::from_scale(Vec3::new(2.0, 1.0, 1.0)));
        assert_eq!(data.normal_from_object[0], [0.5, 0.0, 0.0, 0.0]);
        let flat = InstanceData::new(Mat4::from_scale(Vec3::new(1.0, 0.0, 1.0)));
        assert_eq!(flat.normal_from_object[1], [0.0, 1.0, 0.0, 0.0]);
    }

    #[test]
    fn instances_keep_their_last_drawn_transform_until_they_settle() {
        let at = |x: f32| Mat4::from_translation(Vec3::new(x, 0.0, 0.0));
        let mut data = InstanceData::new(at(1.0));
        assert_eq!(data.previous_world_from_object, data.world_from_object, "new instances don't move");
        data.set_transform(at(2.0));
        data.set_transform(at(3.0));
        assert_eq!(data.previous_world_from_object, at(1.0).to_cols_array_2d(), "drawn last at 1");
        assert!(data.settle(), "moved");
        assert_eq!(data.previous_world_from_object, at(3.0).to_cols_array_2d());
        assert!(!data.settle(), "at rest");
    }
}
