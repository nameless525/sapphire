//! Per-character data on the GPU (spec §5.12 "Character light rig" and "Faces", M1 C2 and C3):
//! the light rig and the face of every character the frame lists ([`FramePacket::characters`]),
//! for the anime character shader.
//!
//! - **The buffer** (group 0 binding 3, fragment-visible) holds one [`GpuCharacter`] per
//!   character this frame, after entry 0: the fallback every other instance reads, the world's
//!   key light with unstyled GI ([`CharacterLighting::unstyled`]), a face at rest
//!   ([`CharacterFace::default`]) and no shadow probe. It is rewritten whole when any entry
//!   changes (while the hour runs, the camera moves for a rig whose key, GI or camera rim
//!   depends on it, or a head, an expression, a body, an opacity or a drive changes, the
//!   frame's ambient light changes, or the reflection probe it stands by, M5 L3): 896 bytes a
//!   character. With shadows on, the face pass (M1 R4) writes each entry's `shadow.visibility`
//!   on the GPU, after the upload, in every frame where a face or an eye draws; with a probe
//!   grid, the character ambient pass (M1 W5) writes its `ambient`.
//! - **Which entry an instance reads** is the `character` field of its instance data, which the
//!   vertex stage passes on as a flat varying. Entries follow the packet's order, so a character
//!   listed in the same place frame after frame keeps its entry and its instance data isn't
//!   uploaded again; one that moves in the list, joins it or leaves it is uploaded once.
//! - **A character's parts share its entry** (M1 review RS-001). A character drawn as several
//!   instances (body, face, hair, a weapon) lists each with one state: equal lighting, face,
//!   body, opacity and drive, and a body that casts. A listing in the state of an earlier one points
//!   its instance at that entry, so the parts are one character wherever the shaders tell
//!   characters apart: the character prepass's IDs (the eye layers' mask, eyes through hair,
//!   the bangs' shadow, the rim and the camera rim's gating), the fade's dither and capsule AO.
//!   Parts with the default body (radius 0) can't be told from characters that happen to be lit
//!   alike, so each takes an entry of its own. An explicit actor key, which would group parts
//!   whatever their state, waits for M2's gameplay actors.
//! - Frames without a main view draw nothing, so they leave every entry as it was.
//!
//! # The proximity fade (M1 C7)
//!
//! A character listed with an opacity below 1 ([`CharacterInstance::opacity`]) fades: its entry's
//! [`GpuCharacterFade`] holds how far (1 − the opacity), which the anime character shader and its
//! outlines read, and so does its instance data (`InstanceData::fade`), which the prepasses'
//! masked pipelines read in their vertex stage (the character prepass binds no group 0). Every
//! pass that draws the character keeps the same pixels, by a screen-space dither (`frame.wgsl`):
//!
//! - **Its opaque draws move to the alpha-tested variants** of their parts, whose fragment stage
//!   can discard: the draw list routes them there while the instance fades, so opaque pipelines
//!   never carry a discard (on tile-based GPUs that would cost every opaque draw its hidden
//!   surface removal). Alpha-tested materials alpha-test by their flag, so routed opaque ones
//!   don't. A slot that starts or stops fading rebuilds the draw list once, and the variant's
//!   pipelines (its outline and eyes through hair too) are built then if no draw had needed them.
//! - **The prepasses** draw the alpha-tested variants through masked pipelines
//!   (`prepass.wgsl`), which cut out by the alpha test and the dither as the main pass does: the
//!   character prepass's depth and IDs (the rim, the bangs' shadow, eyes through hair, temporal
//!   AA's responsive mask) and the scene prepass's depth and velocity show what lies behind the
//!   character through its holes, as through an alpha-tested surface's cutouts. Opaque variants
//!   keep the plain pipelines, which never discard.
//! - **Under temporal AA** the dither turns every frame, through all sixteen of its thresholds
//!   in a 16-frame cycle ([`crate::temporal::fade_turn`]), which the resolve averages into a
//!   blend: a fading character's pixels take the world's reactivity, and the dither's order puts
//!   the character and what lies behind it in every 3 × 3 neighborhood (from a fade of 3/16 to
//!   13/16), so the clip keeps the blend; under MSAA (the phones) the alpha-tested variants write a sample mask
//!   (`fs_*_covered`): a share of each pixel's samples, the dither rounding between the levels,
//!   so the resolve blends there too, and the single-sample prepasses keep the pixels where that
//!   share isn't empty. Without either the pattern holds still.
//! - **Only the anime character family fades:** a listed instance's environment or foliage
//!   surfaces (a prop held as part of the character) stay whole.
//! - **The rim** goes while the character fades: its depth step would find the character's own
//!   holes. Its shadow stays whole (casters draw it unfaded) while any of it draws: faded all the
//!   way, it belongs to no body group, so it casts no shadow nor capsule AO (M5 L12). Transparent
//!   surfaces discard whole pixels by the same dither.
//!
//! # Driven materials (M5 L11)
//!
//! A character's [`MaterialDrive`] fills its entry's [`GpuCharacterDrive`]: how far it has
//! dissolved, its emission's scale and its flash, which the anime character shader reads; the
//! dissolve goes into its instance data too (`InstanceData::dissolve`), for the masked prepasses.
//! A dissolving instance is cut as a fading one is ([`InstanceSlots::set_cut`]), so its opaque
//! draws take the same alpha-tested variants and masked prepasses, which cut by the dissolve's
//! noise (`dissolve_noise` in `materials.wgsl`) where they dither by the fade, and it takes no
//! rim. Its shadow is cut as its surfaces are, through the masked casters (M5 L12), and a character
//! dissolved all the way ([`MaterialDrive::gone`]) belongs to no body group, so it casts no shadow
//! nor capsule AO.
//!
//! # Expression binds (M6 A21)
//!
//! A character's [`MaterialDrive::binds`], VRM 1.0's material color and texture-transform binds of
//! the expressions its face shows, fill its drive's [`GpuCharacterBind`]s, one a bound material
//! slot, at most [`MAX_BOUND_SLOTS`]: each slot is resolved here to the material its mesh draws it
//! with (the mesh of the instance whose listing made the entry), whose index in the anime character
//! blocks is what a draw carries, so the shader finds a draw's binds by its material
//! (`material_bind` in `shaders/materials.wgsl`). The entries are rebuilt every frame, so a mesh
//! reloaded with other materials is followed. A slot the mesh doesn't have, or one drawn with
//! another family's material, binds nothing. Since a draw finds its bind by its material, two slots
//! drawing one material share the first bind on it (a second is never read): give each bound slot
//! its own material. A character with no binds holds [`NO_BIND`] in every entry and draws its
//! pixels as before.
//!
//! # Weather (M6 W9)
//!
//! A character's [`MaterialDrive::weather`] ([`CharacterWeather`], stepped by the stage) fills its drive's
//! `weather`: how wet it is, how much snow dusts it and its waterline, which the anime character shader reads
//! on one branch a dry character skips (`anime_character.wgsl`'s "Weather on the character"). It is part of
//! what makes one character ([`one_character`]), so a character's parts, listed with one state, share it, and
//! [`Characters::weathered`] counts the instances drawn under it. A frame with no weather on any character
//! uploads the entries it uploaded before, all zeros in the weather.
//!
//! # Per-character data of later packages
//!
//! Each package's per-character data is a struct of its own inside [`GpuCharacter`] (WGSL
//! `CharacterData` in `frame.wgsl`): C2's is the rig, C3's the face beside it, R4's the shadow
//! (where the face pass samples the environment's shadow over the head, and what it found), W5's
//! the ambient light its stylized GI reads ([`GpuCharacterAmbient`]: the frame's hemisphere, the
//! other characters' capsule AO, and where a probe grid reads it from), C7's the fade, C8's the
//! style and M5 L11's the drive, which M6 A21's expression binds joined. M5 L12's shadows of the
//! other characters it receives went into R4's shadow ([`GpuReceived`]).
//! Later ones (C4's outline lighting) add theirs the same way. A character's data is then found
//! through one index and one binding: the fragment stage's fourth and last storage buffer (see
//! the crate docs, "Binding budget").

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use sapphire_assets::character_maps::face_sdf::HeadLight;
use sapphire_assets::material::MaterialFamily;
use sapphire_assets::rig::{ColorTarget, ExpressionBinds, MAX_BOUND_SLOTS, SlotBinds};
use sapphire_rhi::wgpu;

use crate::ambient::reflection_probes::{NO_PROBE, ProbePicker};
use crate::buffer::{self, GrowableBuffer};
use crate::character_prepass::ID_ENTRY_MASK;
use crate::mesh_pool::MeshRecord;
use crate::scene::InstanceSlots;
use crate::{
    AmbientLight, CameraRim, CharacterBody, CharacterDetail, CharacterFace, CharacterInstance,
    CharacterLighting, CharacterShade, CharacterWeather, FramePacket, InsetView, InstanceId, MaterialDrive,
    MaterialHandle, ShadowRole,
};

/// The frame's instances as the characters' entries read them: the slots (the packet's instance
/// deltas applied), the meshes they draw and each material's family, which binds go on (M6 A21).
pub(crate) type Instances<'a> =
    (&'a mut InstanceSlots, &'a [MeshRecord], &'a dyn Fn(MaterialHandle) -> MaterialFamily);

/// Every material an anime character's, for tests whose instances draw no meshes.
#[cfg(test)]
pub(crate) fn anime_family(_: MaterialHandle) -> MaterialFamily {
    MaterialFamily::AnimeCharacter
}

/// The radius of the sphere around a character's head that the face pass samples the
/// environment's shadow over (M1 R4), in meters: an anime head's.
pub(crate) const HEAD_PROBE_RADIUS: f32 = 0.12;

const ENTRY_BYTES: u64 = size_of::<GpuCharacter>() as u64;
const _: () = assert!(ENTRY_BYTES == 896, "the module docs' size of an entry");

/// One character's entry in the character buffer (WGSL `CharacterData`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuCharacter {
    pub rig: GpuRig,
    pub face: GpuFace,
    pub shadow: GpuCharacterShadow,
    pub ambient: GpuCharacterAmbient,
    pub fade: GpuCharacterFade,
    pub style: GpuCharacterStyle,
    pub drive: GpuCharacterDrive,
    pub reflection: GpuCharacterReflection,
}

/// The reflection probe a character reflects as the shaders read it (WGSL `CharacterReflection`, M5 L3),
/// chosen on the CPU by where its body's centre stands. 16 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuCharacterReflection {
    /// The probe, or [`NO_PROBE`]: the sky's reflection alone, as before probes.
    pub probe: u32,
    /// How much of its cube it takes, 0 to 1.
    pub weight: f32,
    pub _padding: [u32; 2],
}

impl GpuCharacterReflection {
    pub(crate) const NONE: Self = Self { probe: NO_PROBE, weight: 0.0, _padding: [0; 2] };

    /// The probe `picker` picks for a character centred at `centre`, or none without a picker or a centre.
    fn picked(picker: Option<&ProbePicker>, centre: Option<Vec3>) -> Self {
        match (picker, centre) {
            (Some(picker), Some(centre)) => {
                let (probe, weight) = picker.pick(centre);
                Self { probe, weight, _padding: [0; 2] }
            }
            _ => Self::NONE,
        }
    }
}

/// A character's light rig as the shader reads it (WGSL `CharacterRig`). 80 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuRig {
    /// xyz: unit vector toward the key light; w: the rim's scale.
    pub key_direction: [f32; 4],
    /// rgb: the key light's color × intensity; w: the local lights' luminance ceiling.
    pub key_radiance: [f32; 4],
    /// xyz: the head's center, world space; w: the GI's intensity.
    pub head: [f32; 4],
    /// x: the GI's camera bias; y: its saturation ceiling; z: its value ceiling; w: 1 where the
    /// head is known, so face and hair regions spherize, else 0.
    pub gi: [f32; 4],
    /// rgb: the GI's skin tint; w: 0.
    pub skin_tint: [f32; 4],
}

/// A character's face as the shader reads it (WGSL `CharacterFace`, M1 C3). 64 bytes since M6 P3
/// added its light.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuFace {
    /// xyz: unit head-forward, world space; w: 0.
    pub forward: [f32; 4],
    /// xyz: unit head-up, world space, perpendicular to forward; w: 0.
    pub up: [f32; 4],
    /// x: blush; y: gloom; zw: 0.
    pub expression: [f32; 4],
    /// The rig's key light in the head's basis ([`head_light`], M6 P3), which the face shader compares
    /// its face map with: x, y [`HeadLight::horizontal`] and [`HeadLight::vertical`]; z
    /// [`HeadLight::side`]; w 1 where [`HeadLight::mirrored`], else 0. Taken here once a character
    /// rather than by every face pixel, since the key and the head are the character's.
    pub light: [f32; 4],
}

/// A character's shadow as the shaders read it (WGSL `CharacterShadow`, M1 R4). 64 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuCharacterShadow {
    /// xyz: the head's center, world space; w: the radius the face pass samples over around it,
    /// 0 for no head (the face stays lit).
    pub probe: [f32; 4],
    /// x: the key light's visibility there past environment casters, 1 as uploaded; the face pass
    /// writes it on the GPU. yzw: 0.
    pub visibility: [f32; 4],
    /// The other characters' shadows it receives (M5 L12), which the shadow planner chooses.
    pub received: GpuReceived,
}

/// The other characters' shadows a character receives as the shaders read them (WGSL
/// `CharacterReceived`, M5 L12; the `shadows` module docs, "Characters shadowing each other").
/// 32 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuReceived {
    /// Per slot: the caster's map, its index in the shadow uniforms' maps, or its capsule, its
    /// index in their capsules with [`RECEIVED_CAPSULE`] set.
    pub casters: [u32; 4],
    /// Per slot: how much of that shadow it takes, 0 (an empty slot) to 1.
    pub weights: [f32; 4],
}

/// The bit of a [`GpuReceived`] slot that says it names a capsule (WGSL `RECEIVED_CAPSULE`).
pub(crate) const RECEIVED_CAPSULE: u32 = 1 << 31;

/// A character's ambient light as the shaders read it (WGSL `CharacterAmbient`, M1 W5). 64
/// bytes.
///
/// The CPU writes the frame's hemisphere (time of day's ambient sky and ground along +Y, exactly
/// what `ambient_light` reads, so a character draws as before W5 without a grid), times what
/// the other characters' bodies leave of it (capsule AO); with a probe grid the character
/// ambient pass replaces the hemisphere with the grid's around the body every frame.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuCharacterAmbient {
    /// rgb: the light from the hemisphere's pole, color × intensity, times `axis[3]`; w: 0.
    pub sky: [f32; 4],
    /// rgb: the light from the opposite pole, likewise; w: 0.
    pub ground: [f32; 4],
    /// xyz: the unit axis from ground to sky; w: what capsule AO leaves of the light.
    pub axis: [f32; 4],
    /// xyz: where the grid is read, world space: the body's center, or the head without a body;
    /// w: 1 with somewhere to read it, else 0 (the frame's hemisphere stays).
    pub probe: [f32; 4],
}

impl GpuCharacterAmbient {
    /// The frame's `ambient` hemisphere, read from the grid at `probe` where there is one.
    fn new(ambient: &AmbientLight, probe: Option<Vec3>) -> Self {
        Self {
            sky: (ambient.sky * ambient.intensity).extend(0.0).to_array(),
            ground: (ambient.ground * ambient.intensity).extend(0.0).to_array(),
            axis: [0.0, 1.0, 0.0, 1.0],
            probe: probe.map_or([0.0; 4], |probe| probe.extend(1.0).to_array()),
        }
    }

    /// The hemisphere darkened by capsule AO leaving `visibility` of it.
    fn occluded(mut self, visibility: f32) -> Self {
        for channel in 0..3 {
            self.sky[channel] *= visibility;
            self.ground[channel] *= visibility;
        }
        self.axis[3] = visibility;
        self
    }
}

/// What capsule AO from `others` leaves of the ambient light of a character with `body` (M1 W5):
/// each other body as the environment's capsule AO sees it (`capsule_occlusion` in
/// `ambient.wgsl`: a sphere at the point of its axis nearest the body's center, its
/// cosine-weighted solid angle faded out between three and five radii), averaged over every way
/// the character's surface faces, which takes a quarter of it. Bodies equal to `body` are the
/// same character's and bodies of radius 0 cast nothing.
pub(crate) fn capsule_visibility<'a>(
    body: &CharacterBody,
    others: impl IntoIterator<Item = &'a CharacterBody>,
) -> f32 {
    let center = 0.5 * (body.base + body.top);
    let mut visibility = 1.0;
    for other in others {
        if other == body || !other.casts() {
            continue;
        }
        let axis = other.top - other.base;
        let length_squared = axis.length_squared();
        let along = if length_squared > 1e-8 {
            ((center - other.base).dot(axis) / length_squared).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let distance = center.distance(other.base + along * axis).max(1e-4);
        let radius = other.radius;
        let ratio = radius / distance.max(radius);
        let reach = 1.0 - smoothstep(2.0 * radius, 4.0 * radius, distance - radius);
        visibility *= 1.0 - 0.25 * ratio * ratio * reach;
    }
    visibility
}

/// WGSL's `smoothstep`.
fn smoothstep(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A character's proximity fade as the shaders read it (WGSL `CharacterFade`, M1 C7). 16 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuCharacterFade {
    /// x: how far it has faded, 1 − its opacity: 0 drawn whole. yzw: 0.
    pub amount: [f32; 4],
}

/// The character shading follow-ups' per-character values as the shaders read them (WGSL
/// `CharacterStyle`, M1 C8). 32 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuCharacterStyle {
    /// rgb: the shadow side's hue at a luminance of 1; w: its share of the shadow side's light,
    /// 0 to 1, 0 for the key light's own ([`CharacterShade`]).
    pub shade: [f32; 4],
    /// xyz: unit vector toward the camera rim's light; w: its share of the rim's gating, 0 to 1,
    /// 0 for the key light's alone ([`CameraRim`]).
    pub camera_rim: [f32; 4],
}

/// What the game drives on a character's materials as the shaders read it (WGSL
/// `CharacterDrive`, M5 L11, [`MaterialDrive`]). 560 bytes since M6 W9 added the weather (544 since
/// M6 A21 added the binds, 32 before).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuCharacterDrive {
    /// x: how far it has dissolved, 0 to 1; y: its emission's scale, 1 as authored; zw: 0.
    pub levels: [f32; 4],
    /// rgb: the flash, color × intensity; w: 1 while it flashes, else 0.
    pub flash: [f32; 4],
    /// The expressions' binds (M6 A21; see the module docs, "Expression binds"): the bound
    /// materials first, then [`NO_BIND`]s.
    pub binds: [GpuCharacterBind; MAX_BOUND_SLOTS],
    /// The weather on it (M6 W9, [`CharacterWeather`]): x how wet it is, 0 to 1; y how much snow
    /// dusts it, 0 to 1; z the waterline's height in world space; w 1 where it has one, else 0.
    /// All 0 for a dry character, which takes the shader's weather branch nowhere.
    pub weather: [f32; 4],
}

/// A bind entry's material when it binds nothing (WGSL `NO_BIND`).
pub(crate) const NO_BIND: u32 = u32::MAX;

/// One material's expression binds as the shader reads them (WGSL `CharacterBind`, M6 A21): its
/// colors' targets and weights, each moving `weight` of the way from the material's own, and its
/// UV transform. 128 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuCharacterBind {
    /// x: the material's index in the anime character blocks (a draw record's `material`), or
    /// [`NO_BIND`]; yzw: 0.
    pub material: [u32; 4],
    /// xy: the UV transform's scale; zw: its offset: `uv × scale + offset`.
    pub uv: [f32; 4],
    /// x: the base color's weight; y: the UV transform's (how much of it is the expressions'); zw: 0.
    pub weights: [f32; 4],
    /// The base color's target, linear RGBA.
    pub base: [f32; 4],
    /// rgb: the shade color's target (MToon's, absolute); a: its weight.
    pub shade: [f32; 4],
    /// rgb: the emission's target; a: its weight.
    pub emission: [f32; 4],
    /// rgb: the rim color's target (MToon's, the tint × the strength); a: its weight.
    pub rim: [f32; 4],
    /// rgb: the outline color's target; a: its weight.
    pub outline: [f32; 4],
}

impl GpuCharacterBind {
    /// An entry that binds nothing.
    const NONE: Self = Self {
        material: [NO_BIND, 0, 0, 0],
        uv: [1.0, 1.0, 0.0, 0.0],
        weights: [0.0; 4],
        base: [0.0; 4],
        shade: [0.0; 4],
        emission: [0.0; 4],
        rim: [0.0; 4],
        outline: [0.0; 4],
    };

    /// `slot`'s binds, on the material whose block index is `material`.
    fn new(slot: &SlotBinds, material: u32) -> Self {
        let [base, shade, emission, rim, outline] = slot.colors;
        let rgb = |color: ColorTarget| {
            let [r, g, b, _] = color.value;
            [r, g, b, color.weight]
        };
        Self {
            material: [material, 0, 0, 0],
            uv: [slot.uv_scale[0], slot.uv_scale[1], slot.uv_offset[0], slot.uv_offset[1]],
            weights: [base.weight, slot.uv_weight, 0.0, 0.0],
            base: base.value,
            shade: rgb(shade),
            emission: rgb(emission),
            rim: rgb(rim),
            outline: rgb(outline),
        }
    }

    /// `binds` packed, each bound slot on the material `material` says its mesh draws it with
    /// (its block index), the slots it says none for left out.
    fn pack(binds: &ExpressionBinds, material: &dyn Fn(u32) -> Option<u32>) -> [Self; MAX_BOUND_SLOTS] {
        let mut packed = [Self::NONE; MAX_BOUND_SLOTS];
        let bound = binds.slots().iter().filter_map(|slot| Some(Self::new(slot, material(slot.slot)?)));
        for (entry, bind) in packed.iter_mut().zip(bound) {
            *entry = bind;
        }
        packed
    }
}

impl GpuCharacterDrive {
    /// `drive` packed, its binds on the materials `material` finds for their slots.
    fn new(drive: &MaterialDrive, material: &dyn Fn(u32) -> Option<u32>) -> Self {
        let flashes = drive.flash.cmpgt(Vec3::ZERO).any();
        Self {
            levels: [drive.dissolved(), drive.emission.max(0.0), 0.0, 0.0],
            flash: drive.flash.max(Vec3::ZERO).extend(if flashes { 1.0 } else { 0.0 }).to_array(),
            binds: GpuCharacterBind::pack(&drive.binds, material),
            weather: Self::weather(&drive.weather),
        }
    }

    /// `weather` packed, its shares held to 0 to 1.
    fn weather(weather: &CharacterWeather) -> [f32; 4] {
        let share = |value: f32| value.clamp(0.0, 1.0);
        let (line, has_line) = weather.waterline.map_or((0.0, 0.0), |line| (line, 1.0));
        [share(weather.wetness), share(weather.dusting), line, has_line]
    }

    /// Whether the weather draws on it (M6 W9).
    fn weathered(&self) -> bool {
        self.weather != [0.0; 4]
    }
}

/// The key radiance on a character's shaded side, matching `shade_light` in `anime_character.wgsl`.
pub fn character_shade_light(shade: &CharacterShade, key: Vec3) -> Vec3 {
    let (hue, share) = normalized_shade(shade);
    key.lerp(hue * crate::lights::luminance(key), share)
}

fn normalized_shade(shade: &CharacterShade) -> (Vec3, f32) {
    let luminance = crate::lights::luminance(shade.hue);
    // A black hue is no hue: the key light's own, as a share of 0 is.
    if luminance > 1e-6 { (shade.hue / luminance, shade.share.clamp(0.0, 1.0)) } else { (Vec3::ONE, 0.0) }
}

impl GpuCharacterStyle {
    /// The style of a character lit with `shade` and `camera_rim`.
    fn new(shade: &CharacterShade, camera_rim: &CameraRim) -> Self {
        let (hue, share) = normalized_shade(shade);
        // A light without a direction is none: the key light's rim, as a share of 0 is. Without a
        // share the entry holds no direction, so the camera rim's doesn't rewrite it.
        let rim_share = camera_rim.share.clamp(0.0, 1.0);
        let rim = match (-camera_rim.direction).try_normalize() {
            Some(toward) if rim_share > 0.0 => toward.extend(rim_share),
            _ => Vec3::Y.extend(0.0),
        };
        Self { shade: hue.extend(share).to_array(), camera_rim: rim.to_array() }
    }
}

impl GpuCharacterShadow {
    /// Where the face pass samples for a character with `lighting` and `body`: its rig's head if
    /// it has one, else the top of its body, else nowhere.
    fn new(lighting: &CharacterLighting, body: &CharacterBody) -> Self {
        let head = lighting.gi.head.or(body.casts().then_some(body.top));
        let probe = head.map_or([0.0; 4], |head| head.extend(HEAD_PROBE_RADIUS).to_array());
        Self { probe, visibility: [1.0, 0.0, 0.0, 0.0], received: GpuReceived::default() }
    }
}

/// The light toward `toward_light` (unit, world space) in the head whose unit `forward` and `up` are
/// given, as the face shader compares its map with it: its components along the head's right, up and
/// forward, the right being `forward × up` (`-X` at rest, since models face `+Z` with `+Y` up), the
/// rule the shader's `cross(forward, up)` follows under `MEASURE_CHARACTER_CLEANUPS_OFF`.
pub(crate) fn head_light(toward_light: Vec3, forward: Vec3, up: Vec3) -> HeadLight {
    let right = forward.cross(up);
    HeadLight::new([toward_light.dot(right), toward_light.dot(up), toward_light.dot(forward)])
}

impl GpuFace {
    /// `face` packed, its head orthonormalized (at rest if it has no basis, which valid faces
    /// do), with the key light toward `toward_key` in its head.
    fn new(face: &CharacterFace, toward_key: Vec3) -> Self {
        let (forward, up) = face.head.orthonormalized().unwrap_or((Vec3::Z, Vec3::Y));
        let expression = face.expression;
        let light = head_light(toward_key, forward, up);
        Self {
            forward: forward.extend(0.0).to_array(),
            up: up.extend(0.0).to_array(),
            expression: [expression.blush, expression.gloom, 0.0, 0.0],
            light: [light.horizontal, light.vertical, light.side, if light.mirrored { 1.0 } else { 0.0 }],
        }
    }
}

impl GpuCharacter {
    /// The entry of a character lit by `lighting`, with `face` and `body`, under the frame's
    /// `ambient` light, faded by `fade` and its materials driven by `drive`, whose binds' slots
    /// `material` finds the materials of.
    fn new(
        lighting: &CharacterLighting,
        face: &CharacterFace,
        body: &CharacterBody,
        ambient: &AmbientLight,
        fade: f32,
        drive: &MaterialDrive,
        material: &dyn Fn(u32) -> Option<u32>,
    ) -> Self {
        let CharacterLighting { key, rim, local_light_ceiling, gi, shade, camera_rim } = *lighting;
        let toward_key = (-key.direction).try_normalize().unwrap_or(Vec3::Y);
        Self {
            rig: GpuRig {
                key_direction: toward_key.extend(rim).to_array(),
                key_radiance: (key.color * key.intensity).extend(local_light_ceiling).to_array(),
                head: gi.head.unwrap_or(Vec3::ZERO).extend(gi.intensity).to_array(),
                // No ceiling is the largest finite one: the shader divides by the value, never
                // by the ceiling, so it stays finite.
                gi: [
                    gi.camera_bias,
                    gi.max_saturation,
                    gi.max_value.min(f32::MAX),
                    if gi.head.is_some() { 1.0 } else { 0.0 },
                ],
                skin_tint: gi.skin_tint.extend(0.0).to_array(),
            },
            face: GpuFace::new(face, toward_key),
            shadow: GpuCharacterShadow::new(lighting, body),
            ambient: GpuCharacterAmbient::new(
                ambient,
                body.casts().then(|| 0.5 * (body.base + body.top)).or(lighting.gi.head),
            ),
            fade: GpuCharacterFade { amount: [fade, 0.0, 0.0, 0.0] },
            style: GpuCharacterStyle::new(&shade, &camera_rim),
            drive: GpuCharacterDrive::new(drive, material),
            reflection: GpuCharacterReflection::NONE,
        }
    }

    /// The entry of `character`, under the frame's `ambient` light, whose binds' slots `material`
    /// finds the materials of.
    fn of(
        character: &CharacterInstance,
        ambient: &AmbientLight,
        material: &dyn Fn(u32) -> Option<u32>,
    ) -> Self {
        let CharacterInstance { lighting, face, body, drive, .. } = character;
        Self::new(lighting, face, body, ambient, character.fade(), drive, material)
    }

    /// The same entry before the shadow planner said which shadows it receives.
    fn unreceived(&self) -> Self {
        Self { shadow: GpuCharacterShadow { received: GpuReceived::default(), ..self.shadow }, ..*self }
    }

    /// Whether nothing of its character draws: dissolved all the way (M5 L11) or faded all the way,
    /// so it casts nothing (M5 L12).
    fn unseen(&self) -> bool {
        self.drive.levels[0] >= 1.0 || self.fade.amount[0] >= 1.0
    }
}

/// The renderer's per-character data: this frame's entries and the buffer that holds them.
#[derive(Debug)]
pub(crate) struct Characters {
    list: CharacterList,
    /// The entries differ from what the buffer holds.
    unsent: bool,
    buffer: GrowableBuffer,
    /// Characters take capsule AO from each other's bodies (M1 W5).
    capsule_ao: bool,
}

impl Characters {
    pub(crate) fn new(device: &wgpu::Device, capsule_ao: bool) -> Self {
        let limits = device.limits();
        let max = limits.max_storage_buffer_binding_size.min(limits.max_buffer_size);
        let usage = wgpu::BufferUsages::STORAGE;
        let buffer = GrowableBuffer::new(device, "characters", usage, 16 * ENTRY_BYTES, max);
        Self { list: CharacterList::default(), unsent: false, buffer, capsule_ao }
    }

    /// Whether characters take capsule AO from each other's bodies from the next frame on: another tier's
    /// setting (M4 T3), whose renderer keeps these entries.
    pub(crate) fn set_capsule_ao(&mut self, capsule_ao: bool) {
        self.capsule_ao = capsule_ao;
        self.unsent = true;
    }

    /// Uploads the entries again with the next frame, whether they changed or not: what a pass
    /// wrote into them on the GPU (the probe grid's ambient, M1 W5) no longer holds.
    pub(crate) fn invalidate(&mut self) {
        self.unsent = true;
    }

    /// Builds the frame's entries from `packet` and points the instances in `slots` (which
    /// already has the packet's instance deltas applied) at them, their binds on the materials of
    /// `meshes`; see [`CharacterList::update`]. Returns `true` when the buffer was replaced, so
    /// bind groups that use it must be rebuilt.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        packet: &FramePacket,
        (slots, meshes, family): Instances<'_>,
        probes: Option<&ProbePicker>,
    ) -> bool {
        profiling::scope!("Characters::prepare");
        if packet.main_view().is_none() {
            // Nothing is listed, so no fade changes: the last frame's change was acted on.
            self.list.cut_changed.clear();
            return false;
        }
        self.unsent |= self.list.update(packet, (slots, meshes, family), self.capsule_ao, probes);
        // The entries are uploaded whole whenever they change, so nothing needs keeping.
        let bytes = self.list.entries.len() as u64 * ENTRY_BYTES;
        let replaced = self.buffer.reserve(device, queue, bytes, 0);
        self.unsent |= replaced;
        replaced
    }

    /// Gives each character the other characters' shadows the shadow planner chose for it (M5
    /// L12): `received` holds them per body group ([`CharacterTable::bodies`]); a character whose
    /// body casts nothing, or past `received`'s end, receives none. Every frame with a view, after
    /// [`Self::prepare`], shadows on or off, so no entry keeps a frame's before.
    pub(crate) fn receive(&mut self, received: &[GpuReceived]) {
        self.unsent |= self.list.receive(received);
    }

    /// Group 0 binding 3.
    pub(crate) fn buffer(&self) -> &wgpu::Buffer {
        self.buffer.buffer()
    }

    /// Instances the last frame with a view lit with their own rigs.
    pub(crate) fn lit(&self) -> u32 {
        self.list.lit
    }

    /// Instances the last frame with a view drew faded (M1 C7) or dissolving (M5 L11).
    pub(crate) fn faded(&self) -> u32 {
        self.list.faded
    }

    /// Instances the last frame with a view drew under weather (M6 W9): wet, dusted or by a
    /// waterline.
    pub(crate) fn weathered(&self) -> u32 {
        self.list.weathered
    }

    /// The slots whose instances this frame started or stopped fading or dissolving: the draw
    /// list, which draws such instances through other variants, must follow them (M6 J6b: it
    /// patches each, or rebuilds whole on the arm that never patches). None on a frame without a
    /// view.
    pub(crate) fn cut_changed(&self) -> &[u32] {
        &self.list.cut_changed
    }

    /// Entries the last frame with a view ignored: for instances it doesn't draw, with lighting
    /// or a face that isn't valid, or past the 16,383 entries the character prepass's IDs hold.
    pub(crate) fn ignored(&self) -> u32 {
        self.list.ignored
    }

    /// Times the buffer grew.
    pub(crate) fn growths(&self) -> buffer::GrowthStats {
        self.buffer.growths()
    }

    /// The entry the instance in `slot` reads this frame: 0 unless the frame lists it.
    pub(crate) fn entry(&self, slot: u32) -> u32 {
        self.list.next.get(slot as usize).copied().unwrap_or(0)
    }

    /// The last frame with a view's characters as the entries resolved them, for shadows.
    pub(crate) fn table(&self) -> CharacterTable<'_> {
        self.list.table()
    }

    /// Splits the characters between a frame's passes: the uploads pass writes the entries, and
    /// the character prepass draws the instances with an entry, by slot.
    pub(crate) fn split_for_record(&mut self) -> (CharacterUpload<'_>, CharacterSlots<'_>) {
        let upload = CharacterUpload {
            entries: &self.list.entries,
            unsent: &mut self.unsent,
            buffer: self.buffer.buffer(),
        };
        (upload, CharacterSlots { entries: &self.list.next })
    }
}

/// Each instance slot's character this frame, for the passes that pick draws by it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CharacterSlots<'a> {
    /// Per slot: its entry, 0 for none; slots past the end have none.
    entries: &'a [u32],
}

impl CharacterSlots<'_> {
    /// Whether the instance in `slot` is a character this frame.
    pub(crate) fn listed(&self, slot: u32) -> bool {
        self.entries.get(slot as usize).is_some_and(|&entry| entry != 0)
    }
}

/// A frame's characters as its entries resolved them (M1 review RS-005): the instances listed,
/// the entry each reads and the body each entry's character casts with. The shadow planner
/// classifies and groups instances by it, so each casts as the character, or the world, it
/// shades as: an instance past the entries the prepass's IDs hold, or listed again in another
/// state, is what its entry makes it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CharacterTable<'a> {
    /// The instance slots given an entry, in the order the packet first lists them.
    pub listed: &'a [u32],
    /// Per slot: its entry, 0 for none.
    entries: &'a [u32],
    /// Per entry: its inset, or none for a world character.
    insets: &'a [Option<u16>],
    /// Per entry: its body's index in `bodies`, or [`NO_GROUP`].
    groups: &'a [u32],
    /// The bodies that cast of the entries instances read, each once, in entry order: one per
    /// character with a shadow of its own.
    pub bodies: &'a [CharacterBody],
    /// The entries, the fallback included.
    pub count: u32,
    /// The entries as the GPU takes them, the fallback included: where the face pass samples (M6 S1g).
    gpu: &'a [GpuCharacter],
}

impl CharacterTable<'_> {
    /// Where the face pass samples the cascades this frame (M6 S1g): each entry's head probe, a sphere around its
    /// head, for those that have one.
    pub(crate) fn heads(&self) -> impl Iterator<Item = crate::bounds::Sphere> + '_ {
        self.gpu.iter().filter(|entry| entry.shadow.probe[3] > 0.0).map(|entry| {
            let [x, y, z, radius] = entry.shadow.probe;
            crate::bounds::Sphere { center: Vec3::new(x, y, z), radius }
        })
    }

    /// Smallest UV scale the material's maps can see, including untransformed reads and an
    /// eye atlas's whole transform at partial weight (anime_character.wgsl).
    pub(crate) fn uv_scale(&self, slot: u32, material: u32) -> f32 {
        let Some(&entry) = self.entries.get(slot as usize) else { return 1.0 };
        if entry == 0 {
            return 1.0;
        }
        let binds = &self.gpu[entry as usize].drive.binds;
        let Some(bind) = binds.iter().find(|b| b.material[0] == material) else { return 1.0 };
        let weight = bind.weights[1];
        if weight <= 0.0 {
            return 1.0;
        }
        bind.uv[..2]
            .iter()
            .fold(1.0_f32, |scale, &axis| scale.min(axis.abs()).min((1.0 + (axis - 1.0) / weight).abs()))
    }

    /// Whether the character the slot actually draws has faded or dissolved all the way.
    pub(crate) fn unseen(&self, slot: u32) -> bool {
        self.entries
            .get(slot as usize)
            .and_then(|&entry| self.gpu.get(entry as usize))
            .is_some_and(GpuCharacter::unseen)
    }

    /// Whether this slot stands in a separate inset scene.
    pub(crate) fn in_inset(&self, slot: u32) -> bool {
        let entry = self.entries.get(slot as usize).copied().unwrap_or(0);
        self.insets.get(entry as usize).is_some_and(Option::is_some)
    }

    /// The index in [`Self::bodies`] of the body the instance in `slot` casts with: `None` if
    /// its character's body casts nothing, or the frame doesn't list it.
    pub(crate) fn body(&self, slot: u32) -> Option<u32> {
        let entry = self.entries.get(slot as usize).copied().unwrap_or(0);
        self.groups.get(entry as usize).copied().filter(|&group| group != NO_GROUP)
    }
}

/// The characters' share of a frame's uploads pass.
pub(crate) struct CharacterUpload<'a> {
    entries: &'a [GpuCharacter],
    unsent: &'a mut bool,
    buffer: &'a wgpu::Buffer,
}

impl CharacterUpload<'_> {
    /// Writes the entries if they changed since the buffer was last written, through `belt`.
    pub(crate) fn write(self, belt: &mut wgpu::util::StagingBelt, encoder: &mut wgpu::CommandEncoder) {
        if std::mem::take(self.unsent) {
            buffer::stage(belt, encoder, self.buffer, 0, bytemuck::cast_slice(self.entries));
        }
    }
}

/// The group of an entry whose body casts nothing, or that no instance reads.
const NO_GROUP: u32 = u32::MAX;

/// A body's bits, −0 taken as 0, its role and its detail: bodies that compare equal (valid ones
/// are finite) have the same key. What it stands on says nothing of the capsule.
pub(crate) type BodyKey = ([u32; 7], ShadowRole, CharacterDetail);

pub(crate) fn body_key(body: &CharacterBody) -> BodyKey {
    let CharacterBody { base, top, radius, role, detail, footing: _ } = *body;
    let bits = [base.x, base.y, base.z, top.x, top.y, top.z, radius].map(|value| (value + 0.0).to_bits());
    (bits, role, detail)
}

/// Whether `a` and `b` list one character's parts: its lighting, face, body, fade and drive, all
/// equal, with a body that casts (M1 review RS-001). Parts of a character with no body of its
/// own can't be told from characters that happen to be lit alike, so they never share.
pub fn one_character(a: &CharacterInstance, b: &CharacterInstance) -> bool {
    a.body.casts()
        && a.body == b.body
        && a.lighting == b.lighting
        && a.face == b.face
        && a.fade() == b.fade()
        && a.drive == b.drive
}

/// The entries and which instance reads which, on the CPU. Its vectors are reused, so a warm
/// frame allocates nothing.
#[derive(Debug, Default)]
pub(crate) struct CharacterList {
    /// The last frame with a view: the fallback, then one entry per character it listed.
    entries: Vec<GpuCharacter>,
    /// The frame before's, to tell whether they changed.
    previous: Vec<GpuCharacter>,
    /// The instance slots the last frame gave an entry, and scratch for this frame's.
    listed: Vec<u32>,
    listing: Vec<u32>,
    /// Per instance slot: the entry this frame gives it, 0 for none.
    next: Vec<u32>,
    /// Per entry of the frame being built, its body, for capsule AO between characters.
    bodies: Vec<CharacterBody>,
    /// Per entry of the frame being built: the listing it was made from (its index in the
    /// packet), and the entry made before it with the same body that casts, 0 for none.
    sources: Vec<u32>,
    same_body: Vec<u32>,
    /// Per entry, the inset whose light it takes, or none in the world.
    insets: Vec<Option<u16>>,
    /// While the frame's entries are built, the last entry made with each body that casts; once
    /// they are, each such body's group.
    by_body: HashMap<BodyKey, u32>,
    /// Per entry of the frame being built: whether an instance reads it, and its body's group
    /// (an index into `occluders`), or [`NO_GROUP`].
    read: Vec<bool>,
    groups: Vec<u32>,
    /// The bodies that cast of the entries instances read, each once, in entry order: the
    /// frame's characters as capsule AO and shadows count them.
    occluders: Vec<CharacterBody>,
    /// Per occluder: what capsule AO from the others leaves of the ambient light around it.
    visibilities: Vec<f32>,
    /// The complete ordered inputs of `visibilities`; lighting and expressions do not affect AO.
    visibility_bodies: Vec<CharacterBody>,
    /// Per instance slot: how far its character has faded (M1 C7) and dissolved (M5 L11) this
    /// frame, 0 for none.
    fades: Vec<f32>,
    dissolves: Vec<f32>,
    /// Instances the last frame lit with their own rigs, and the entries it ignored.
    lit: u32,
    ignored: u32,
    /// Instances the last frame drew under weather (M6 W9): wet, dusted or by a waterline.
    weathered: u32,
    /// Instances the last frame drew faded or dissolving, and the slots it started or stopped
    /// either for (M6 J6b: the draw list patches each).
    faded: u32,
    cut_changed: Vec<u32>,
}

impl CharacterList {
    /// Builds the entries for `packet`: the fallback from its key light, with a face at rest,
    /// then each valid character of an instance in `slots`, in packet order. A listing in the
    /// state of an earlier one ([`one_character`]: the same character's other part) shares its
    /// entry. Points each of those instances at its entry and gives it its fade, and every
    /// instance the last frame listed but this one doesn't back at the fallback, whole. With
    /// `capsule_ao`, each character's ambient takes what the others' bodies leave of it
    /// ([`capsule_visibility`]), each body once however many entries carry it. With `probes`, each
    /// character of the frame's own (not an inset's) reflects the reflection probe it stands by (M5 L3).
    /// A character's binds go on the materials `meshes` says its instance's mesh draws its slots with
    /// (M6 A21). Returns whether the entries changed.
    pub(crate) fn update(
        &mut self,
        packet: &FramePacket,
        (slots, meshes, family): Instances<'_>,
        capsule_ao: bool,
        probes: Option<&ProbePicker>,
    ) -> bool {
        std::mem::swap(&mut self.entries, &mut self.previous);
        self.entries.clear();
        self.bodies.clear();
        self.sources.clear();
        self.insets.clear();
        self.insets.push(None);
        self.same_body.clear();
        self.by_body.clear();
        let fallback = CharacterLighting::unstyled(packet.sun);
        let ambient = &packet.ambient;
        let none = CharacterBody::default();
        let still = MaterialDrive::NONE;
        self.entries.push(GpuCharacter::new(
            &fallback,
            &CharacterFace::default(),
            &none,
            ambient,
            0.0,
            &still,
            &|_| None,
        ));
        self.bodies.push(none);
        self.sources.push(u32::MAX);
        self.same_body.push(0);
        // Slots are never given back, so the last frame's are all below this.
        self.next.resize(slots.len(), 0);
        self.fades.resize(slots.len(), 0.0);
        self.dissolves.resize(slots.len(), 0.0);
        for &slot in &self.listed {
            self.next[slot as usize] = 0;
            self.fades[slot as usize] = 0.0;
            self.dissolves[slot as usize] = 0.0;
        }
        self.listing.clear();
        (self.lit, self.ignored, self.faded, self.weathered) = (0, 0, 0, 0);
        self.cut_changed.clear();
        for (index, character) in packet.characters.iter().enumerate() {
            let Some(slot) = slots.slot(character.id).filter(|_| character.is_valid()) else {
                self.ignored += 1;
                continue;
            };
            // The materials its mesh draws its bound slots with (M6 A21).
            let mesh = slots.mesh(slot).and_then(|mesh| meshes.get(mesh.index()));
            let material = |bound: u32| {
                let slot = mesh?.slots.get(bound as usize)?;
                (family(slot.material.handle) == MaterialFamily::AnimeCharacter).then_some(slot.material.slot)
            };
            let inset = inset_of(packet, character.id);
            let scene = inset.map(|view| view.inset);
            let entry = match self.shared(character, packet, scene, &material) {
                Some(entry) => entry,
                // An entry past the character prepass's ID bits would alias an earlier
                // character's (or none), so new characters stop there.
                None if self.entries.len() > ID_ENTRY_MASK as usize => {
                    self.ignored += 1;
                    continue;
                }
                // An inset's character takes its inset's ambient light (M3 U6), and no probe.
                None => {
                    self.insets.push(scene);
                    match inset {
                        Some(inset) => {
                            // And no head for the face pass (M6 V12): an inset stands where no shadow of the
                            // world reaches, the storm deck's included, so its faces stay lit.
                            let entry = self.push(index, character, &inset.ambient, None, &material);
                            self.entries[entry as usize].shadow.probe = [0.0; 4];
                            entry
                        }
                        None => self.push(index, character, ambient, probes, &material),
                    }
                }
            };
            // Every slot is 0 here until this frame gives it an entry: an instance listed again
            // takes its last entry, and counts once.
            if self.next[slot as usize] == 0 {
                self.lit += 1;
                self.listing.push(slot);
            }
            self.next[slot as usize] = entry;
            self.fades[slot as usize] = character.fade();
            self.dissolves[slot as usize] = character.drive.dissolved();
        }
        self.group_bodies();
        if capsule_ao {
            // Each character's body occludes once, however many instances list it (M1 review
            // RS-002), and every entry with one body sees the same others.
            let occluders = &self.occluders;
            if self.visibility_bodies != *occluders {
                self.visibilities.clear();
                self.visibilities.extend(occluders.iter().map(|body| capsule_visibility(body, occluders)));
                self.visibility_bodies.clone_from(occluders);
            }
            for (entry, gpu) in self.entries.iter_mut().enumerate().skip(1) {
                if self.insets[entry].is_some() {
                    continue;
                }
                let visibility = match self.groups[entry] {
                    NO_GROUP => 1.0,
                    group => self.visibilities[group as usize],
                };
                gpu.ambient = gpu.ambient.occluded(visibility);
            }
        }
        let removed = self.listed.iter().filter(|&&slot| self.next[slot as usize] == 0);
        for &slot in removed.chain(&self.listing) {
            let entry = self.next[slot as usize];
            self.weathered += u32::from(entry != 0 && self.entries[entry as usize].drive.weathered());
            slots.set_character(slot, entry);
            let (fade, dissolve) = (self.fades[slot as usize], self.dissolves[slot as usize]);
            if slots.set_cut(slot, fade, dissolve) {
                self.cut_changed.push(slot);
            }
        }
        let cut = |slot: usize| self.fades[slot] > 0.0 || self.dissolves[slot] > 0.0;
        self.faded = self.listing.iter().filter(|&&slot| cut(slot as usize)).count() as u32;
        std::mem::swap(&mut self.listed, &mut self.listing);
        // What each receives is [`Self::receive`]'s to compare.
        self.entries.len() != self.previous.len()
            || self.entries.iter().zip(&self.previous).any(|(entry, before)| *entry != before.unreceived())
    }

    /// Gives each entry of the last update the other characters' shadows its body group receives
    /// (`received`, per group; none past its end or without a group), and returns whether any entry
    /// receives other than the frame before's.
    pub(crate) fn receive(&mut self, received: &[GpuReceived]) -> bool {
        let mut changed = false;
        for (entry, gpu) in self.entries.iter_mut().enumerate() {
            let group = self.groups.get(entry).copied().unwrap_or(NO_GROUP);
            let shadows = received.get(group as usize).copied().unwrap_or_default();
            gpu.shadow.received = shadows;
            changed |= self.previous.get(entry).is_none_or(|before| before.shadow.received != shadows);
        }
        changed
    }

    /// The entry this frame already made for `character`'s character, if an earlier listing in
    /// the packet is another of its parts with the same lighting context and resolved expression materials.
    fn shared(
        &self,
        character: &CharacterInstance,
        packet: &FramePacket,
        inset: Option<u16>,
        material: &dyn Fn(u32) -> Option<u32>,
    ) -> Option<u32> {
        if !character.body.casts() {
            return None;
        }
        let mut entry = *self.by_body.get(&body_key(&character.body))?;
        while entry != 0 {
            let other = &packet.characters[self.sources[entry as usize] as usize];
            let binds = &character.drive.binds;
            if one_character(other, character)
                && self.insets[entry as usize] == inset
                && (binds.slots().is_empty()
                    || self.entries[entry as usize].drive.binds == GpuCharacterBind::pack(binds, material))
            {
                return Some(entry);
            }
            entry = self.same_body[entry as usize];
        }
        None
    }

    /// The last update's characters as its entries resolved them.
    pub(crate) fn table(&self) -> CharacterTable<'_> {
        CharacterTable {
            listed: &self.listed,
            entries: &self.next,
            insets: &self.insets,
            groups: &self.groups,
            bodies: &self.occluders,
            count: u32::try_from(self.entries.len()).expect("fewer than 2³² characters"),
            gpu: &self.entries,
        }
    }

    /// Groups the bodies of the entries an instance reads, in entry order: each body that casts
    /// goes into `occluders` once, and each entry's group into `groups`. An entry no instance
    /// reads (one made for an instance listed again in another state) belongs to no group, nor
    /// does a character nothing of which draws (dissolved or faded all the way, M5 L11 and L12),
    /// which casts nothing.
    fn group_bodies(&mut self) {
        self.read.clear();
        self.read.resize(self.entries.len(), false);
        for &slot in &self.listing {
            let entry = self.next[slot as usize] as usize;
            // Only world entries can reserve a world shadow map or occlude another character.
            self.read[entry] = self.insets[entry].is_none();
        }
        self.by_body.clear();
        self.occluders.clear();
        self.groups.clear();
        for (entry, body) in self.bodies.iter().enumerate() {
            let group = if self.read[entry] && body.casts() && !self.entries[entry].unseen() {
                let next = u32::try_from(self.occluders.len()).expect("fewer than 2³² bodies");
                let group = *self.by_body.entry(body_key(body)).or_insert(next);
                if group == next {
                    self.occluders.push(*body);
                }
                group
            } else {
                NO_GROUP
            };
            self.groups.push(group);
        }
    }

    /// Makes an entry for `character`, the packet's listing `source`, under the frame's
    /// `ambient` light and reflecting the probe `probes` picks, and returns it.
    fn push(
        &mut self,
        source: usize,
        character: &CharacterInstance,
        ambient: &AmbientLight,
        probes: Option<&ProbePicker>,
        material: &dyn Fn(u32) -> Option<u32>,
    ) -> u32 {
        let entry = u32::try_from(self.entries.len()).expect("fewer than 2³² characters");
        let mut gpu = GpuCharacter::of(character, ambient, material);
        let centre = gpu.ambient.probe;
        let centre = (centre[3] > 0.0).then(|| Vec3::new(centre[0], centre[1], centre[2]));
        gpu.reflection = GpuCharacterReflection::picked(probes, centre);
        self.entries.push(gpu);
        self.bodies.push(character.body);
        self.sources.push(u32::try_from(source).expect("fewer than 2³² listings"));
        let body = &character.body;
        let before = body.casts().then(|| self.by_body.insert(body_key(body), entry)).flatten();
        self.same_body.push(before.unwrap_or(0));
        entry
    }
}

/// The inset that names instance `id`, if one does (M3 U6).
fn inset_of(packet: &FramePacket, id: InstanceId) -> Option<&InsetView> {
    let names = |inset: &&InsetView| packet.inset_instances(inset).is_some_and(|ids| ids.contains(&id));
    packet.active_insets().find(names)
}

#[cfg(test)]
mod gpu_tests;

#[cfg(test)]
mod tests {
    use glam::Mat4;

    use super::*;
    use crate::{
        CameraData, CharacterGi, CharacterInstance, DirectionalLight, FaceExpression, HeadBasis,
        InstanceDeltas, InstanceId, MeshHandle, MeshInstance, ViewData,
    };

    fn lighting(intensity: f32) -> CharacterLighting {
        let key = DirectionalLight { intensity, ..DirectionalLight::default() };
        CharacterLighting::unstyled(key)
    }

    /// A packet with a view, listing `characters` as (instance, key intensity).
    fn packet(characters: &[(u64, f32)]) -> FramePacket {
        let camera = CameraData::look_at(Vec3::Z, Vec3::ZERO, Vec3::Y, 1.0, 1.0, 0.1);
        let characters = characters
            .iter()
            .map(|&(id, intensity)| CharacterInstance {
                id: InstanceId(id),
                lighting: lighting(intensity),
                face: CharacterFace::default(),
                body: CharacterBody::default(),
                opacity: 1.0,
                drive: MaterialDrive::NONE,
            })
            .collect();
        FramePacket { views: vec![ViewData::new(camera)], characters, ..FramePacket::default() }
    }

    fn slots(ids: std::ops::Range<u64>) -> InstanceSlots {
        let changed = ids
            .map(|id| MeshInstance {
                id: InstanceId(id),
                mesh: MeshHandle::from_raw(0),
                transform: Mat4::IDENTITY,
            })
            .collect();
        let mut slots = InstanceSlots::default();
        slots.apply(&InstanceDeltas { changed, ..InstanceDeltas::default() });
        slots
    }

    #[test]
    fn entries_pack_the_rig_for_the_shader() {
        let lighting = CharacterLighting {
            key: DirectionalLight {
                direction: Vec3::new(0.0, -2.0, 0.0),
                color: Vec3::new(1.0, 0.5, 0.25),
                intensity: 2.0,
            },
            rim: 0.5,
            local_light_ceiling: 1.5,
            gi: CharacterGi {
                head: Some(Vec3::new(1.0, 2.0, 3.0)),
                intensity: 0.8,
                camera_bias: 0.3,
                max_saturation: 0.6,
                max_value: f32::INFINITY,
                skin_tint: Vec3::new(1.1, 0.9, 0.8),
            },
            shade: CharacterShade { hue: Vec3::new(0.0, 0.0, 2.0), share: 1.5 },
            camera_rim: CameraRim { direction: Vec3::new(0.0, -3.0, 4.0), share: 0.25 },
        };
        let none = CharacterBody::default();
        let ambient = AmbientLight::default();
        let GpuCharacter { rig, face, shadow, fade, style, .. } = GpuCharacter::new(
            &lighting,
            &CharacterFace::default(),
            &none,
            &ambient,
            0.25,
            &MaterialDrive::NONE,
            &|_| None,
        );
        assert_eq!(fade.amount, [0.25, 0.0, 0.0, 0.0], "how far it has faded");
        // The shadow hue at a luminance of 1 (blue's is 0.0722), its share held to 1.
        let blue = 1.0 / 0.0722;
        assert!((style.shade[2] - blue).abs() < 1e-3 && style.shade[..2] == [0.0, 0.0], "{style:?}");
        assert_eq!(style.shade[3], 1.0);
        let black = CharacterLighting { shade: CharacterShade { hue: Vec3::ZERO, share: 0.5 }, ..lighting };
        let black = GpuCharacter::new(
            &black,
            &CharacterFace::default(),
            &none,
            &ambient,
            0.0,
            &MaterialDrive::NONE,
            &|_| None,
        )
        .style;
        assert_eq!(black.shade, [1.0, 1.0, 1.0, 0.0], "a black hue is the key light's own");
        // The camera rim toward its light, unit length, with its share.
        assert_eq!(style.camera_rim, [0.0, 0.6, -0.8, 0.25]);
        let lightless =
            CharacterLighting { camera_rim: CameraRim { direction: Vec3::ZERO, share: 1.0 }, ..lighting };
        let lightless = GpuCharacter::new(
            &lightless,
            &CharacterFace::default(),
            &none,
            &ambient,
            0.0,
            &MaterialDrive::NONE,
            &|_| None,
        )
        .style;
        assert_eq!(lightless.camera_rim, [0.0, 1.0, 0.0, 0.0], "a light without a direction is none");
        let idle = CharacterLighting { camera_rim: CameraRim { direction: Vec3::X, share: 0.0 }, ..lighting };
        let idle = GpuCharacter::new(
            &idle,
            &CharacterFace::default(),
            &none,
            &ambient,
            0.0,
            &MaterialDrive::NONE,
            &|_| None,
        )
        .style;
        assert_eq!(idle.camera_rim, [0.0, 1.0, 0.0, 0.0], "without a share, no direction either");
        let unstyled = GpuCharacter::new(
            &headless_lighting(),
            &CharacterFace::default(),
            &none,
            &ambient,
            0.0,
            &MaterialDrive::NONE,
            &|_| None,
        );
        assert_eq!(unstyled.style.shade[3], 0.0, "no shadow hue by default");
        assert_eq!(unstyled.style.camera_rim[3], 0.0, "no camera rim by default");
        assert_eq!(rig.key_direction, [0.0, 1.0, 0.0, 0.5], "toward the key, unit length; the rim");
        assert_eq!(rig.key_radiance, [2.0, 1.0, 0.5, 1.5]);
        assert_eq!(rig.head, [1.0, 2.0, 3.0, 0.8]);
        assert_eq!(rig.gi, [0.3, 0.6, f32::MAX, 1.0], "no value ceiling is the largest finite one");
        let headless = CharacterLighting { gi: CharacterGi::default(), ..lighting };
        let headless = GpuCharacter::new(
            &headless,
            &CharacterFace::default(),
            &none,
            &ambient,
            0.0,
            &MaterialDrive::NONE,
            &|_| None,
        );
        assert_eq!((headless.rig.head, headless.rig.gi[3]), ([0.0, 0.0, 0.0, 1.0], 0.0), "nothing spherizes");
        assert_eq!(rig.skin_tint, [1.1, 0.9, 0.8, 0.0]);
        assert_eq!(face.forward, [0.0, 0.0, 1.0, 0.0], "a face at rest");
        assert_eq!((face.up, face.expression), ([0.0, 1.0, 0.0, 0.0], [0.0; 4]));
        // The face pass samples around the rig's head; without one, the body's top; else nowhere.
        assert_eq!(shadow.probe, [1.0, 2.0, 3.0, HEAD_PROBE_RADIUS]);
        assert_eq!(shadow.visibility, [1.0, 0.0, 0.0, 0.0], "lit until the face pass says otherwise");
        assert_eq!(headless.shadow.probe, [0.0; 4]);
        let body = CharacterBody::capsule(Vec3::ZERO, Vec3::new(0.0, 1.5, 0.0), 0.3);
        let bodied = GpuCharacter::new(
            &headless_lighting(),
            &CharacterFace::default(),
            &body,
            &ambient,
            0.0,
            &MaterialDrive::NONE,
            &|_| None,
        );
        assert_eq!(bodied.shadow.probe, [0.0, 1.5, 0.0, HEAD_PROBE_RADIUS]);
    }

    fn headless_lighting() -> CharacterLighting {
        CharacterLighting { gi: CharacterGi::default(), ..lighting(1.0) }
    }

    #[test]
    fn entries_pack_the_face_orthonormalized() {
        let face = CharacterFace {
            head: HeadBasis { forward: Vec3::new(3.0, 0.0, 0.0), up: Vec3::new(1.0, 2.0, 0.0) },
            expression: FaceExpression { blush: 0.25, gloom: 2.0 },
        };
        let ambient = AmbientLight::default();
        let packed = GpuCharacter::new(
            &lighting(1.0),
            &face,
            &CharacterBody::default(),
            &ambient,
            0.0,
            &MaterialDrive::NONE,
            &|_| None,
        )
        .face;
        assert_eq!(packed.forward, [1.0, 0.0, 0.0, 0.0], "unit length");
        assert_eq!(packed.up, [0.0, 1.0, 0.0, 0.0], "square to forward");
        assert_eq!(packed.expression, [0.25, 2.0, 0.0, 0.0], "as given: the shader clamps");
    }

    /// M6 P3: the entry carries the rig's key in head space as `HeadLight::new` takes it, for lights all
    /// round and heads turned, the head's right being its rest right (`-X`) turned with it, the rule the
    /// face shader's `cross(forward, up)` follows.
    #[test]
    fn entries_pack_the_key_light_in_head_space() {
        use std::f32::consts::FRAC_PI_2;

        use glam::Quat;

        let ambient = AmbientLight::default();
        let turns = [
            Quat::IDENTITY,
            Quat::from_rotation_y(0.7),
            Quat::from_rotation_y(-2.4) * Quat::from_rotation_x(0.3),
            Quat::from_rotation_z(0.5) * Quat::from_rotation_y(FRAC_PI_2),
        ];
        // Each off the head's forward–up plane under every turn, so the side it lies on isn't a rounding residue.
        let lights = [
            Vec3::new(1.0, 0.0, 0.3),
            Vec3::new(-1.0, 0.5, 1.0),
            Vec3::new(0.3, 0.9, -0.6),
            Vec3::new(0.2, -0.4, 1.0),
            // Near overhead, off the pole, where `asin` turns the rounding of a turned basis into ten-thousandths.
            Vec3::new(0.1, 1.0, 0.05),
        ];
        for turn in turns {
            let face = CharacterFace { head: HeadBasis::turned(turn), ..CharacterFace::default() };
            for light in lights {
                let toward = light.normalize();
                let key =
                    DirectionalLight { direction: -toward, intensity: 1.0, ..DirectionalLight::default() };
                let packed = GpuCharacter::new(
                    &CharacterLighting::unstyled(key),
                    &face,
                    &CharacterBody::default(),
                    &ambient,
                    0.0,
                    &MaterialDrive::NONE,
                    &|_| None,
                )
                .face;
                let (right, up, forward) = (turn * -Vec3::X, turn * Vec3::Y, turn * Vec3::Z);
                let expected = HeadLight::new([toward.dot(right), toward.dot(up), toward.dot(forward)]);
                let [horizontal, vertical, side, mirrored] = packed.light;
                let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
                assert!(
                    near(horizontal, expected.horizontal)
                        && near(vertical, expected.vertical)
                        && near(side, expected.side)
                        && (mirrored == 1.0) == expected.mirrored
                        && (mirrored == 0.0) != expected.mirrored,
                    "{turn:?}, toward {toward}: packed {:?}, expected {expected:?}",
                    packed.light
                );
            }
        }
        // At rest a light from +X is on the head's left, so the map reads mirrored; from -X, on its right.
        let at_rest = |toward: Vec3| {
            let key = DirectionalLight { direction: -toward, intensity: 1.0, ..DirectionalLight::default() };
            let lighting = CharacterLighting::unstyled(key);
            let none = CharacterBody::default();
            GpuCharacter::new(
                &lighting,
                &CharacterFace::default(),
                &none,
                &ambient,
                0.0,
                &MaterialDrive::NONE,
                &|_| None,
            )
            .face
            .light
        };
        let [horizontal, vertical, side, mirrored] = at_rest(Vec3::X);
        assert!((horizontal - 0.5).abs() < 1e-6, "a quarter turn: {horizontal}");
        assert_eq!([vertical, side, mirrored], [0.0, 1.0, 1.0], "level, on the left");
        assert_eq!(at_rest(-Vec3::X)[3], 0.0, "on the right");
        // Straight overhead the yaw is undefined (`HeadLight::new`'s level guard): no horizontal angle, the
        // vertical a quarter turn, neither side.
        let [horizontal, vertical, side, mirrored] = at_rest(Vec3::Y);
        assert!((vertical - 0.5).abs() < 1e-6, "a quarter turn up: {vertical}");
        assert_eq!([horizontal, side, mirrored], [0.0, 0.0, 0.0], "overhead");
    }

    #[test]
    fn only_valid_lighting_is_drawn() {
        let valid = lighting(1.0);
        assert!(valid.is_valid());
        let key = valid.key;
        let gi = valid.gi;
        let broken = [
            CharacterLighting { rim: f32::NAN, ..valid },
            CharacterLighting { local_light_ceiling: -1.0, ..valid },
            CharacterLighting { key: DirectionalLight { direction: Vec3::ZERO, ..key }, ..valid },
            CharacterLighting { key: DirectionalLight { intensity: f32::INFINITY, ..key }, ..valid },
            CharacterLighting { gi: CharacterGi { head: Some(Vec3::splat(f32::NAN)), ..gi }, ..valid },
            CharacterLighting { gi: CharacterGi { max_value: f32::NAN, ..gi }, ..valid },
            CharacterLighting { gi: CharacterGi { skin_tint: Vec3::new(1.0, -0.1, 1.0), ..gi }, ..valid },
            CharacterLighting { shade: CharacterShade { hue: Vec3::NAN, share: 0.5 }, ..valid },
            CharacterLighting { shade: CharacterShade { hue: Vec3::ONE, share: -0.5 }, ..valid },
            CharacterLighting { camera_rim: CameraRim { direction: Vec3::NAN, share: 0.5 }, ..valid },
            CharacterLighting { camera_rim: CameraRim { direction: Vec3::X, share: f32::NAN }, ..valid },
        ];
        for lighting in broken {
            assert!(!lighting.is_valid(), "{lighting:?}");
        }
    }

    /// An inset's character keeps no head for the face pass (M6 V12): it stands where no shadow of the world
    /// reaches, the storm deck's included. The same character in the world keeps its head's probe.
    #[test]
    fn an_inset_character_has_no_head_for_the_face_pass() {
        let mut slots = slots(0..2);
        let mut world = packet(&[(1, 1.0)]);
        world.characters[0].lighting.gi.head = Some(Vec3::new(0.0, 1.6, 0.0));
        let probe = |list: &CharacterList, slots: &InstanceSlots| {
            list.entries[slots.character(slots.slot(InstanceId(1)).expect("live")) as usize].shadow.probe
        };
        let mut list = CharacterList::default();
        list.update(&world, (&mut slots, &[], &anime_family), false, None);
        assert_eq!(probe(&list, &slots), [0.0, 1.6, 0.0, HEAD_PROBE_RADIUS], "the world's keeps its head");
        let mut inset = world.clone();
        let camera = inset.views[0].camera;
        inset.push_inset(InsetView::new(1, camera, (64, 64), AmbientLight::default()), [InstanceId(1)]);
        list.update(&inset, (&mut slots, &[], &anime_family), false, None);
        assert_eq!(probe(&list, &slots), [0.0; 4], "an inset's has none");
        inset.characters[0].body = CharacterBody::capsule(Vec3::ZERO, Vec3::Y, 0.3);
        let mut outside = inset.characters[0];
        outside.id = InstanceId(0);
        inset.characters.push(outside);
        for _ in 0..2 {
            list.update(&inset, (&mut slots, &[], &anime_family), false, None);
            assert_ne!(entry_of(&slots, 0), entry_of(&slots, 1));
            assert_eq!(probe(&list, &slots), [0.0; 4]);
            inset.characters.reverse();
        }
    }

    #[test]
    fn a_world_neighbor_darkens_the_world_body_but_leaves_its_portrait_alone() {
        let mut slots = slots(0..3);
        let mut list = CharacterList::default();
        let mut frame = packet(&[(0, 1.0), (1, 1.0), (2, 1.0)]);
        let body = CharacterBody::capsule(Vec3::ZERO, Vec3::Y, 0.3);
        let offset = Vec3::X * 0.5;
        let neighbor = CharacterBody::capsule(offset, offset + Vec3::Y, 0.3);
        frame.characters[0].body = body;
        frame.characters[1].body = body;
        frame.characters[2].body = neighbor;
        let inset = InsetView::new(0, frame.views[0].camera, (64, 64), AmbientLight::default());
        frame.push_inset(inset, [InstanceId(0)]);
        let world = capsule_visibility(&body, &[neighbor]);
        assert!(world < 1.0);
        for _ in 0..2 {
            list.update(&frame, (&mut slots, &[], &anime_family), true, None);
            let visibility = |id| list.entries[entry_of(&slots, id) as usize].ambient.axis[3];
            assert_eq!(visibility(0), 1.0);
            assert_eq!(visibility(1), world);
            frame.characters.reverse();
        }
    }

    #[test]
    fn a_body_in_a_portrait_casts_only_with_its_world_parts() {
        let mut slots = slots(0..2);
        let mut list = CharacterList::default();
        let mut frame = packet(&[(0, 1.0), (1, 1.0)]);
        let body = CharacterBody::capsule(Vec3::ZERO, Vec3::Y, 0.3);
        for character in &mut frame.characters {
            character.body = body;
        }
        let inset = InsetView::new(0, frame.views[0].camera, (64, 64), AmbientLight::default());
        frame.push_inset(inset, [InstanceId(0)]);
        for _ in 0..2 {
            list.update(&frame, (&mut slots, &[], &anime_family), true, None);
            assert_ne!(entry_of(&slots, 0), entry_of(&slots, 1));
            let table = list.table();
            assert_eq!(table.bodies, &[body]);
            assert_eq!(table.body(slots.slot(InstanceId(0)).expect("portrait")), None);
            assert_eq!(table.body(slots.slot(InstanceId(1)).expect("world")), Some(0));
            frame.characters.reverse();
        }
        frame.characters.truncate(1);
        list.update(&frame, (&mut slots, &[], &anime_family), true, None);
        assert!(list.table().bodies.is_empty());
    }

    #[test]
    fn listed_instances_read_their_entries_and_the_rest_the_fallback() {
        let mut slots = slots(0..4);
        let mut list = CharacterList::default();
        let entry =
            |slots: &InstanceSlots, id: u64| slots.character(slots.slot(InstanceId(id)).expect("live"));
        // Instance 9 isn't drawn, and the second entry for 2 replaces the first.
        assert!(list.update(
            &packet(&[(1, 2.0), (9, 1.0), (2, 3.0), (2, 4.0)]),
            (&mut slots, &[], &anime_family),
            false,
            None
        ));
        assert_eq!((list.lit, list.ignored), (2, 1), "instance 2 counts once");
        assert_eq!([0, 1, 2, 3].map(|id| entry(&slots, id)), [0, 1, 3, 0]);
        let intensity = |list: &CharacterList, index: usize| list.entries[index].rig.key_radiance[0];
        assert_eq!(intensity(&list, 0), 1.0, "the fallback is the packet's key light");
        assert_eq!(intensity(&list, 3), 4.0);

        // The same list again: nothing changes, so nothing is uploaded.
        assert!(!list.update(
            &packet(&[(1, 2.0), (9, 1.0), (2, 3.0), (2, 4.0)]),
            (&mut slots, &[], &anime_family),
            false,
            None
        ));
        // Instance 1 leaves the list and 3 joins: 1 falls back, 2 and 3 move.
        assert!(list.update(&packet(&[(3, 1.0), (2, 1.0)]), (&mut slots, &[], &anime_family), false, None));
        assert_eq!([0, 1, 2, 3].map(|id| entry(&slots, id)), [0, 0, 2, 1]);
        assert_eq!(list.lit, 2);
        assert!(list.update(&packet(&[]), (&mut slots, &[], &anime_family), false, None));
        assert_eq!([0, 1, 2, 3].map(|id| entry(&slots, id)), [0; 4]);
        assert_eq!(list.entries.len(), 1, "the fallback alone");
    }

    #[test]
    fn characters_stop_at_the_prepass_ids_entries() {
        let count = ID_ENTRY_MASK as u64 + 2;
        let mut slots = slots(0..count);
        let mut list = CharacterList::default();
        let characters: Vec<(u64, f32)> = (0..count).map(|id| (id, 1.0)).collect();
        list.update(&packet(&characters), (&mut slots, &[], &anime_family), false, None);
        assert_eq!((list.lit, list.ignored), (ID_ENTRY_MASK, 2));
        assert_eq!(list.entries.len(), ID_ENTRY_MASK as usize + 1, "the fallback and the rest");
        assert_eq!(slots.character(slots.slot(InstanceId(count - 1)).expect("live")), 0, "unlit");
    }

    #[test]
    fn invalid_lighting_falls_back() {
        let mut slots = slots(0..1);
        let mut list = CharacterList::default();
        let mut frame = packet(&[(0, 1.0)]);
        frame.characters[0].lighting.rim = -1.0;
        list.update(&frame, (&mut slots, &[], &anime_family), false, None);
        assert_eq!((list.lit, list.ignored, slots.character(0)), (0, 1, 0));
    }

    #[test]
    fn an_invalid_face_falls_back_and_a_new_face_is_a_change() {
        let mut slots = slots(0..1);
        let mut list = CharacterList::default();
        let mut frame = packet(&[(0, 1.0)]);
        assert!(list.update(&frame, (&mut slots, &[], &anime_family), false, None));
        frame.characters[0].face.expression.blush = 0.5;
        assert!(list.update(&frame, (&mut slots, &[], &anime_family), false, None), "an expression moved");
        assert_eq!(list.entries[1].face.expression[0], 0.5);
        frame.characters[0].face.head = HeadBasis { forward: Vec3::ZERO, up: Vec3::Y };
        list.update(&frame, (&mut slots, &[], &anime_family), false, None);
        assert_eq!((list.lit, list.ignored, slots.character(0)), (0, 1, 0));
    }

    #[test]
    fn entries_carry_the_frame_hemisphere_and_where_to_read_the_grid() {
        let ambient =
            AmbientLight { sky: Vec3::new(0.4, 0.5, 0.6), ground: Vec3::splat(0.2), intensity: 2.0 };
        let body = CharacterBody::capsule(Vec3::ZERO, Vec3::new(0.0, 1.5, 0.0), 0.3);
        let entry = GpuCharacter::new(
            &headless_lighting(),
            &CharacterFace::default(),
            &body,
            &ambient,
            0.0,
            &MaterialDrive::NONE,
            &|_| None,
        )
        .ambient;
        // Exactly what the frame's uniforms hold, so `character_ambient_light` is `ambient_light`.
        assert_eq!(entry.sky, (ambient.sky * ambient.intensity).extend(0.0).to_array());
        assert_eq!(entry.ground, (ambient.ground * ambient.intensity).extend(0.0).to_array());
        assert_eq!(entry.axis, [0.0, 1.0, 0.0, 1.0], "up, nothing occluded");
        assert_eq!(entry.probe, [0.0, 0.75, 0.0, 1.0], "the body's center");
        // Without a body, the head; without either, nowhere.
        let head = Vec3::new(1.0, 1.6, 0.0);
        let headed = CharacterLighting {
            gi: CharacterGi { head: Some(head), ..CharacterGi::default() },
            ..lighting(1.0)
        };
        let none = CharacterBody::default();
        let entry = GpuCharacter::new(
            &headed,
            &CharacterFace::default(),
            &none,
            &ambient,
            0.0,
            &MaterialDrive::NONE,
            &|_| None,
        )
        .ambient;
        assert_eq!(entry.probe, [1.0, 1.6, 0.0, 1.0]);
        let entry = GpuCharacter::new(
            &headless_lighting(),
            &CharacterFace::default(),
            &none,
            &ambient,
            0.0,
            &MaterialDrive::NONE,
            &|_| None,
        )
        .ambient;
        assert_eq!(entry.probe, [0.0; 4]);
    }

    #[test]
    fn capsule_ao_falls_off_with_distance_and_skips_the_same_body() {
        let at = |x: f32| CharacterBody::capsule(Vec3::new(x, 0.25, 0.0), Vec3::new(x, 1.5, 0.0), 0.25);
        let me = at(0.0);
        assert_eq!(capsule_visibility(&me, &[me]), 1.0, "a character's own instances");
        assert_eq!(capsule_visibility(&me, &[CharacterBody::default()]), 1.0, "a body of radius 0");
        // Touching, a quarter of a full sphere's occlusion; it falls with distance, and is gone
        // past five radii.
        let touching = capsule_visibility(&me, &[at(0.2)]);
        assert!((touching - 0.75).abs() < 1e-6, "{touching}");
        let mut last = touching;
        for x in [0.4, 0.6, 0.8, 1.0, 1.2] {
            let visibility = capsule_visibility(&me, &[at(x)]);
            assert!(visibility > last && visibility <= 1.0, "{x}: {visibility}");
            last = visibility;
        }
        assert_eq!(capsule_visibility(&me, &[at(1.3)]), 1.0);
        // Two neighbors darken more than one.
        assert!(capsule_visibility(&me, &[at(0.5), at(-0.5)]) < capsule_visibility(&me, &[at(0.5)]));
    }

    #[test]
    fn characters_side_by_side_darken_each_others_ambient() {
        let mut slots = slots(0..2);
        let mut list = CharacterList::default();
        let mut frame = packet(&[(0, 1.0), (1, 1.0)]);
        frame.ambient = AmbientLight { sky: Vec3::ONE, ground: Vec3::ONE, intensity: 1.0 };
        frame.characters[0].body = CharacterBody::capsule(Vec3::ZERO, Vec3::Y, 0.3);
        frame.characters[1].body =
            CharacterBody::capsule(Vec3::new(0.5, 0.0, 0.0), Vec3::new(0.5, 1.0, 0.0), 0.3);
        list.update(&frame, (&mut slots, &[], &anime_family), false, None);
        assert_eq!(list.entries[1].ambient.axis[3], 1.0, "capsule AO off");
        assert!(list.update(&frame, (&mut slots, &[], &anime_family), true, None));
        let [fallback, first, second] = [0, 1, 2].map(|index| list.entries[index].ambient);
        assert_eq!(fallback.axis[3], 1.0, "the world's fallback has no body");
        assert!(first.axis[3] < 1.0 && first.axis[3] == second.axis[3], "{first:?}");
        assert_eq!(first.sky[0], first.axis[3], "the hemisphere scaled by it");
    }

    #[test]
    fn a_character_without_a_body_does_not_receive_occlusion_at_the_origin() {
        let mut slots = slots(0..2);
        let mut list = CharacterList::default();
        let mut frame = packet(&[(0, 1.0), (1, 1.0)]);
        frame.ambient = AmbientLight { sky: Vec3::ONE, ground: Vec3::ONE, intensity: 1.0 };
        frame.characters[0].body = CharacterBody::capsule(Vec3::ZERO, Vec3::Y, 0.3);
        list.update(&frame, (&mut slots, &[], &anime_family), true, None);
        assert_eq!(list.entries[2].ambient.axis[3], 1.0);
    }

    /// The entry the instance `id` reads.
    fn entry_of(slots: &InstanceSlots, id: u64) -> u32 {
        slots.character(slots.slot(InstanceId(id)).expect("live"))
    }

    #[test]
    fn parts_listed_with_one_casting_state_share_an_entry() {
        // Instances 0 to 2 are one character's parts (body, face, hair): one state, a body that
        // casts. 3 has a body of its own, 4 and 5 the default body, which casts nothing, and 6
        // the parts' body under another key light.
        let mut slots = slots(0..7);
        let mut list = CharacterList::default();
        let body = CharacterBody::capsule(Vec3::ZERO, Vec3::Y, 0.3);
        let mut frame = packet(&[(0, 1.0), (1, 1.0), (2, 1.0), (3, 1.0), (4, 1.0), (5, 1.0), (6, 2.0)]);
        for character in &mut frame.characters[..3] {
            character.body = body;
        }
        frame.characters[3].body = CharacterBody::capsule(Vec3::X, Vec3::X + Vec3::Y, 0.3);
        frame.characters[6].body = body;
        list.update(&frame, (&mut slots, &[], &anime_family), false, None);
        assert_eq!((0..7).map(|id| entry_of(&slots, id)).collect::<Vec<_>>(), [1, 1, 1, 2, 3, 4, 5]);
        assert_eq!(list.entries.len(), 6, "the fallback and five characters");
        assert_eq!(list.lit, 7, "every instance is lit by its rig");
        // A part with another face, or faded apart: an entry of its own.
        let mut apart = frame.clone();
        apart.characters[1].face.expression.blush = 0.5;
        apart.characters[2].opacity = 0.5;
        list.update(&apart, (&mut slots, &[], &anime_family), false, None);
        assert_eq!((0..3).map(|id| entry_of(&slots, id)).collect::<Vec<_>>(), [1, 2, 3]);
    }

    #[test]
    fn capsule_ao_counts_each_neighbor_once_however_many_instances_list_it() {
        // A receiver beside a neighbor whose body is listed with 1, 2, 4 and 8 instances, each
        // under its own key light (so they don't share an entry), then the same with the
        // receiver split in two: its ambient is the same every time.
        let receiver = CharacterBody::capsule(Vec3::ZERO, Vec3::Y, 0.3);
        let neighbor = CharacterBody::capsule(Vec3::new(0.5, 0.0, 0.0), Vec3::new(0.5, 1.0, 0.0), 0.3);
        let visibility = |receivers: u64, neighbors: u64| {
            let count = receivers + neighbors;
            let mut slots = slots(0..count);
            let mut list = CharacterList::default();
            let listed: Vec<(u64, f32)> = (0..count).map(|id| (id, 1.0 + id as f32)).collect();
            let mut frame = packet(&listed);
            frame.ambient = AmbientLight { sky: Vec3::ONE, ground: Vec3::ONE, intensity: 1.0 };
            for (index, character) in frame.characters.iter_mut().enumerate() {
                character.body = if (index as u64) < receivers { receiver } else { neighbor };
            }
            list.update(&frame, (&mut slots, &[], &anime_family), true, None);
            (0..receivers)
                .map(|id| list.entries[entry_of(&slots, id) as usize].ambient.axis[3])
                .collect::<Vec<_>>()
        };
        let once = visibility(1, 1)[0];
        assert!(once < 1.0, "the neighbor occludes: {once}");
        for (receivers, neighbors) in [(1, 2), (1, 4), (1, 8), (2, 1), (2, 8)] {
            let got = visibility(receivers, neighbors);
            assert!(got.iter().all(|&v| v == once), "{receivers} × {neighbors}: {got:?}, once {once}");
        }
    }

    #[test]
    fn a_body_no_instance_keeps_occludes_nothing() {
        // Instance 1 is listed beside the receiver, then again far away: it reads its second
        // entry, so its first body is no one's and darkens nothing.
        let mut slots = slots(0..2);
        let mut list = CharacterList::default();
        let mut frame = packet(&[(0, 1.0), (1, 1.0), (1, 2.0)]);
        frame.ambient = AmbientLight { sky: Vec3::ONE, ground: Vec3::ONE, intensity: 1.0 };
        frame.characters[0].body = CharacterBody::capsule(Vec3::ZERO, Vec3::Y, 0.3);
        frame.characters[1].body =
            CharacterBody::capsule(Vec3::new(0.5, 0.0, 0.0), Vec3::new(0.5, 1.0, 0.0), 0.3);
        frame.characters[2].body =
            CharacterBody::capsule(Vec3::new(9.0, 0.0, 0.0), Vec3::new(9.0, 1.0, 0.0), 0.3);
        list.update(&frame, (&mut slots, &[], &anime_family), true, None);
        assert_eq!(entry_of(&slots, 1), 3, "its last entry");
        assert_eq!(list.entries[1].ambient.axis[3], 1.0, "nothing near the receiver");
    }

    #[test]
    fn a_drive_packs_into_the_entry_and_a_character_gone_casts_nothing() {
        // M5 L11: the drive packed, clamped where the shaders rely on its range.
        let drive = MaterialDrive {
            dissolve: 1.5,
            emission: 2.0,
            flash: Vec3::new(0.5, 0.0, 1.0),
            ..MaterialDrive::NONE
        };
        let packed = GpuCharacterDrive::new(&drive, &|_| None);
        assert_eq!(packed.levels, [1.0, 2.0, 0.0, 0.0]);
        assert_eq!(packed.flash, [0.5, 0.0, 1.0, 1.0], "flashing");
        assert_eq!(GpuCharacterDrive::new(&MaterialDrive::NONE, &|_| None).flash, [0.0; 4], "no flash");
        assert!(
            !CharacterInstance {
                drive: MaterialDrive { emission: -1.0, ..drive },
                ..packet(&[(0, 1.0)]).characters[0]
            }
            .is_valid()
        );
        assert!(
            !CharacterInstance {
                drive: MaterialDrive { dissolve: f32::NAN, ..drive },
                ..packet(&[(0, 1.0)]).characters[0]
            }
            .is_valid()
        );

        // Two characters side by side: dissolving partway, the first still casts and occludes, and
        // its instance is cut; gone, it belongs to no group, so it casts no shadow nor capsule AO.
        let mut slots = slots(0..2);
        let mut list = CharacterList::default();
        let mut frame = packet(&[(0, 1.0), (1, 1.0)]);
        frame.ambient = AmbientLight { sky: Vec3::ONE, ground: Vec3::ONE, intensity: 1.0 };
        frame.characters[0].body = CharacterBody::capsule(Vec3::ZERO, Vec3::Y, 0.3);
        frame.characters[1].body =
            CharacterBody::capsule(Vec3::new(0.5, 0.0, 0.0), Vec3::new(0.5, 1.0, 0.0), 0.3);
        frame.characters[0].drive = MaterialDrive { dissolve: 0.5, ..MaterialDrive::NONE };
        list.update(&frame, (&mut slots, &[], &anime_family), true, None);
        assert_eq!(list.cut_changed, [0], "it started being cut");
        assert!(slots.cut(slots.slot(InstanceId(0)).expect("live")));
        assert_eq!((list.table().body(0), list.occluders.len(), list.faded), (Some(0), 2, 1));
        assert!(list.entries[entry_of(&slots, 1) as usize].ambient.axis[3] < 1.0, "occluded by it");
        frame.characters[0].drive.dissolve = 1.0;
        list.update(&frame, (&mut slots, &[], &anime_family), true, None);
        assert!(list.cut_changed.is_empty(), "still cut");
        assert_eq!((list.table().body(0), list.occluders.len()), (None, 1), "gone: no shadow");
        assert_eq!(list.entries[entry_of(&slots, 1) as usize].ambient.axis[3], 1.0, "nor capsule AO");
        frame.characters[0].drive = MaterialDrive::NONE;
        list.update(&frame, (&mut slots, &[], &anime_family), true, None);
        assert!(list.cut_changed == [0] && !slots.cut(0), "whole again");
        // M5 L12: faded all the way, it casts nothing either.
        frame.characters[0].opacity = 0.0;
        list.update(&frame, (&mut slots, &[], &anime_family), true, None);
        assert_eq!((list.table().body(0), list.occluders.len()), (None, 1), "faded out: no shadow");
    }

    #[test]
    fn the_weather_packs_into_the_drive_and_its_characters_are_counted() {
        // M6 W9: the shares held to 0 to 1, the waterline as it is with its flag; dry is all zeros, which the
        // shader's branch skips.
        let weather = CharacterWeather { wetness: 1.5, dusting: 0.25, waterline: Some(-2.0) };
        let drive = MaterialDrive { weather, ..MaterialDrive::NONE };
        assert_eq!(GpuCharacterDrive::new(&drive, &|_| None).weather, [1.0, 0.25, -2.0, 1.0]);
        let dry = GpuCharacterDrive::new(&MaterialDrive::NONE, &|_| None);
        assert_eq!(dry.weather, [0.0; 4]);
        assert!(!dry.weathered());
        let line_at_zero = CharacterWeather { waterline: Some(0.0), ..CharacterWeather::DRY };
        let drawn = GpuCharacterDrive::new(&MaterialDrive { weather: line_at_zero, ..drive }, &|_| None);
        assert!(drawn.weathered(), "a waterline at 0 is a waterline");
        for bad in [
            CharacterWeather { wetness: f32::NAN, ..weather },
            CharacterWeather { dusting: f32::INFINITY, ..weather },
            CharacterWeather { waterline: Some(f32::NAN), ..weather },
        ] {
            let character = CharacterInstance {
                drive: MaterialDrive { weather: bad, ..MaterialDrive::NONE },
                ..packet(&[(0, 1.0)]).characters[0]
            };
            assert!(!character.is_valid(), "{bad:?}");
        }
        // Two characters, one wet: counted once, and the weather is part of what makes one character.
        let mut slots = slots(0..2);
        let mut list = CharacterList::default();
        let mut frame = packet(&[(0, 1.0), (1, 1.0)]);
        list.update(&frame, (&mut slots, &[], &anime_family), false, None);
        assert_eq!(list.weathered, 0);
        frame.characters[1].drive.weather = CharacterWeather { wetness: 0.5, ..CharacterWeather::DRY };
        assert!(list.update(&frame, (&mut slots, &[], &anime_family), false, None), "its entry changed");
        assert_eq!(list.weathered, 1);
        let wet = &list.entries[entry_of(&slots, 1) as usize];
        assert_eq!(wet.drive.weather, [0.5, 0.0, 0.0, 0.0]);
        assert_eq!(list.entries[entry_of(&slots, 0) as usize].drive.weather, [0.0; 4]);
        frame.characters[1].id = InstanceId(0);
        list.update(&frame, (&mut slots, &[], &anime_family), false, None);
        assert_eq!((list.lit, list.weathered), (1, 1), "the last listing is wet");
        frame.characters.reverse();
        list.update(&frame, (&mut slots, &[], &anime_family), false, None);
        assert_eq!((list.lit, list.weathered), (1, 0), "the last listing is dry");
    }

    #[test]
    fn entries_take_the_shadows_their_group_receives_and_say_when_they_change() {
        // M5 L12: two bodies and a bodiless instance. Each body's entry takes its group's slots, the
        // bodiless one none; the same slots again are no change, other slots are, and an update
        // that leaves the slots alone is none either.
        let mut slots = slots(0..3);
        let mut list = CharacterList::default();
        let mut frame = packet(&[(0, 1.0), (1, 1.0), (2, 1.0)]);
        frame.characters[0].body = CharacterBody::capsule(Vec3::ZERO, Vec3::Y, 0.3);
        frame.characters[1].body = CharacterBody::capsule(Vec3::X, Vec3::X + Vec3::Y, 0.3);
        list.update(&frame, (&mut slots, &[], &anime_family), false, None);
        let takes = |caster: u32| GpuReceived { casters: [caster, 0, 0, 0], weights: [0.5, 0.0, 0.0, 0.0] };
        let received = [takes(1), takes(RECEIVED_CAPSULE)];
        assert!(list.receive(&received), "new slots");
        let entry = |list: &CharacterList, slots: &InstanceSlots, id| {
            list.entries[entry_of(slots, id) as usize].shadow.received
        };
        let each = [0, 1, 2].map(|id| entry(&list, &slots, id));
        assert_eq!(each, [received[0], received[1], GpuReceived::default()]);
        assert!(
            !list.update(&frame, (&mut slots, &[], &anime_family), false, None),
            "the slots aside, nothing changed"
        );
        assert!(!list.receive(&received), "the same slots");
        list.update(&frame, (&mut slots, &[], &anime_family), false, None);
        assert!(list.receive(&[received[1], received[0]]), "other slots");
        list.update(&frame, (&mut slots, &[], &anime_family), false, None);
        assert!(list.receive(&[]), "none at all");
        assert_eq!(entry(&list, &slots, 0), GpuReceived::default());
    }

    /// A drive's binds pack onto the GPU block each slot's material draws with, in order, a slot whose
    /// mesh has no anime character material for it left out, and `NO_BIND` past the last (M6 A21).
    #[test]
    fn binds_pack_by_their_slots_material_and_skip_a_slot_with_none() {
        use sapphire_assets::rig::{MaterialColor, MaterialColorBind, TextureTransformBind};
        let blush = [MaterialColorBind { slot: 2, color: MaterialColor::Base, value: [1.0, 0.5, 0.5, 1.0] }];
        let rim = [MaterialColorBind { slot: 5, color: MaterialColor::Rim, value: [0.2, 0.4, 0.6, 1.0] }];
        let swap = [TextureTransformBind { slot: 0, scale: [0.5, 0.5], offset: [0.5, 0.0] }];
        let binds = ExpressionBinds::resolve([(&blush[..], &swap[..], 1.0), (&rim[..], &[][..], 0.5)]);
        assert_eq!(binds.slots().len(), 3);
        // Slot 0 draws with block 7 and slot 2 with block 3; slot 5 has none.
        let material = |slot: u32| match slot {
            0 => Some(7),
            2 => Some(3),
            _ => None,
        };
        let drive = GpuCharacterDrive::new(&MaterialDrive { binds, ..MaterialDrive::NONE }, &material);
        let [blushed, swapped, rest @ ..] = drive.binds;
        assert_eq!((blushed.material[0], swapped.material[0]), (3, 7), "in the order the binds were shown");
        assert_eq!(blushed.base, [1.0, 0.5, 0.5, 1.0]);
        assert_eq!(blushed.weights, [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(swapped.uv, [0.5, 0.5, 0.5, 0.0]);
        assert_eq!(swapped.weights, [0.0, 1.0, 0.0, 0.0]);
        assert!(rest.iter().all(|bind| bind.material[0] == NO_BIND), "the rim's slot has no material here");
        // No binds pack as none.
        let none = GpuCharacterDrive::new(&MaterialDrive::NONE, &material);
        assert!(none.binds.iter().all(|bind| bind.material[0] == NO_BIND));

        // The same authored binds can name different materials on two parts of a character.
        let mut frame = packet(&[(0, 1.0)]);
        let part = &mut frame.characters[0];
        part.body = CharacterBody::capsule(Vec3::ZERO, Vec3::Y, 0.3);
        part.drive.binds = binds;
        let mut list = CharacterList::default();
        let fallback = packet(&[(1, 1.0)]);
        list.push(0, &fallback.characters[0], &frame.ambient, None, &material);
        let entry = list.push(0, part, &frame.ambient, None, &material);
        list.next = vec![entry];
        assert_eq!(list.table().uv_scale(0, 7), 0.5);
        assert_eq!(list.table().uv_scale(0, 3), 1.0);
        // Halfway to a quarter-sized shape, the transform is 0.625 but the atlas reads 0.25.
        let bind = &mut list.entries[entry as usize].drive.binds[1];
        bind.uv = [0.625, 1.0, 0.0, 0.0];
        bind.weights[1] = 0.5;
        assert_eq!(list.table().uv_scale(0, 7), 0.25);
        list.entries[entry as usize].drive.binds[1] = swapped;
        let part = &frame.characters[0];
        list.insets.resize(2, None);
        assert_eq!(list.shared(part, &frame, None, &material), Some(entry));
        assert_eq!(list.shared(part, &frame, None, &|_| Some(9)), None);
        assert_eq!(list.shared(part, &frame, None, &|_| None), None);
    }
}
