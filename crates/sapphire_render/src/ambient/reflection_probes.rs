//! Reflection probes' runtime (M5 L3): a zone's baked local cubes (`.sreflect`, M5 L2) on the GPU, composed
//! by the hour and read by the environment and by characters (`reflections.wgsl`).
//!
//! # What lives where
//!
//! [`ProbeSets`] holds every uploaded set: each probe's every baked key, one `Rgba16Float` 2D array a probe
//! (six layers a key, at the cook's size), uploaded once from the bytes the asset server hands over and
//! then drops (`AssetKind::keeps_bytes` is false for the kind). One set at a time is shown
//! ([`ActiveProbes`]): its composed texture, six layers a probe at the tier's size with the roughness
//! chain down to 8 texels, read as a cube array or as faces ([`ProbeRead`]); the environment's cell
//! table; the probes' boxes as the environment and the characters' picker read them; and the bind
//! groups that compose each probe.
//!
//! Every key stays on the GPU, rather than the two in play: the asset keeps no bytes, so only a streamer
//! (out of M5's scope) could bring a key back as the hour moves, and 42 probes of ten keys come to 315 MiB on
//! the desktop tiers and 79 MiB on the phones', inside L2's pools of 384 and 96 (spec §5.12, "Reflections",
//! has the arithmetic). Mobile-Low holds each key at the 32 it composes at, averaged on the CPU as the
//! composition would average it, 20 MiB; a set it uploaded composes no larger on a larger tier until it's
//! uploaded again ([`ProbeSet::new`]).
//!
//! # Composing
//!
//! A probe's cube is its keys blended by the frame's weights ([`FramePacket::reflection_keys`], the same
//! blend as the probe grid's), plus the live sky toward each texel times the texel's baked sky share, at the
//! ambient's scale (`cs_compose`), then prefiltered level by level (`cs_prefilter`, the reflection cube's).
//! A probe is out of date when the keys' weights change, when the authored sky jumps or settles, and while the sky
//! cube redraws its faces after a jump, until it has caught up ([`ComposeSchedule`]; a jump of the ambient's
//! sky alone, which the cube doesn't draw, has it caught up at once, M6 line 51); one is composed a frame, the
//! oldest first and the nearest the camera among equals, so after a jump the nearest goes first and a slowly
//! moving hour turns through them all. A probe composed while a face of the sky cube still showed the sky
//! from before a jump, as a trip's set that comes in with its zone's sky, is out of date once no face does
//! ([`ComposeSchedule::follow_cube`]). Nothing is dispatched while every probe is current. Mobile-Low composes each probe
//! once at the tier's 32 from its nearest key and again only when the hour or the sky jumps, or the weather's share
//! of the key light crosses a sixteenth ([`ProbeMode::CharactersOnce`], `FROZEN_SHARE_STEPS`).
//!
//! # Showing a set
//!
//! No probe is ever read before it's whole. A show nothing covers composes all of it in its first frame: a stand's
//! (the first frame drawn with a zone stood up), a tier's new renderer and a new version, each whole on the frame
//! it first draws, at about 115 µs a 128² probe (B4's district's 24 on `ci`, 120 dispatches, about 2.8 ms
//! on Desktop-High; `budget`'s 40 about 4.6 ms). One shown under a cover (M6 E4: a trip's arrival under its wipe,
//! [`Renderer::set_reflection_probes_covered`]) is made over frames instead, the tier's bound a frame
//! ([`ProbeMode::spread`]: four, one on Mobile-Low), the nearest the camera first, and until the frame that makes
//! it whole it reads as no set, the sky's reflection alone, as a zone without probes does; the cover waits for it
//! ([`Renderer::reflection_probes_whole`]). So that district's 24 take six frames of 20. A capture composes every
//! probe due at once either way
//! ([`ComposeSchedule::finish`]), so no golden depends on the spread or the rotation.
//!
//! [`FramePacket::reflection_keys`]: crate::FramePacket::reflection_keys
//! [`Renderer::set_reflection_probes_covered`]: crate::Renderer::set_reflection_probes_covered
//! [`Renderer::reflection_probes_whole`]: crate::Renderer::reflection_probes_whole

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use sapphire_assets::reflections::ArchivedReflectionProbes;
use sapphire_rhi::wgpu;

use super::{KEY_JUMP, ProbeKeys, SKY_JUMP, STORAGE_FORMAT, keys_change};
use crate::RenderError;
use crate::environment::EnvironmentSpecular;
use crate::shaders::ProbeRead;

/// The most probes a set holds (`sapphire_assets::reflections::MAX_PROBES`): one texture of the device
/// floor's 256 layers holds 42 cubes.
pub(crate) const MAX_PROBES: usize = sapphire_assets::reflections::MAX_PROBES;

/// A character entry with no probe (WGSL `NO_CHARACTER_PROBE`): it reflects the sky's cube alone.
pub(crate) const NO_PROBE: u32 = u32::MAX;

/// A cell with no probe (WGSL `NO_CELL_PROBE`).
pub(crate) const NO_CELL_PROBE: u8 = 255;
/// The cell table's texels: a cell's two probes.
pub(crate) const CELL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg8Uint;

/// The cell table's side at its finest, metres; it doubles until the zone's probes fit [`MAX_CELLS`].
const CELL_SIDE: f32 = 1.0;
/// The most cells the table holds: 512 KiB of `Rg8Uint`.
const MAX_CELLS: usize = 1 << 18;

/// How far past its box's faces a probe's cube reaches, fading out: a quarter of the box's least side, at
/// most this.
const MAX_FADE: f32 = 0.5;

/// The composed cubes' last level, texels a side, as the reflection cube's.
const MIN_COMPOSED: u32 = 8;

/// The sky cube's faces, which redraw one at a time after the sky jumps.
const SKY_FACES: u32 = 6;

/// How a tier reads probes, from its environment specular (`tiers.ron` needs nothing new).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProbeMode {
    /// Characters only, from cubes composed once (Mobile-Low, which has no environment specular).
    CharactersOnce,
    /// The environment along the plain reflected ray, and characters (Mobile-High).
    Plain,
    /// The environment with box parallax, and characters (the desktop tiers).
    Parallax,
}

impl ProbeMode {
    pub(crate) fn of(specular: EnvironmentSpecular) -> Self {
        match specular {
            EnvironmentSpecular::Off => Self::CharactersOnce,
            EnvironmentSpecular::Approximate => Self::Plain,
            EnvironmentSpecular::Full => Self::Parallax,
        }
    }

    /// The environment's `REFLECTION_PROBES` constant, or none where it reads no probes.
    pub(crate) fn constant(self) -> Option<f64> {
        match self {
            Self::CharactersOnce => None,
            Self::Plain => Some(1.0),
            Self::Parallax => Some(2.0),
        }
    }

    /// Probes a frame composes while a set shown under a cover is made (M6 E4, [`ComposeSchedule::spread`]): four
    /// where the environment reads probes (the desktops and Mobile-High: about 0.46 ms at L3's 115 µs a 128²
    /// probe), one on Mobile-Low, whose composition at 32 is a single dispatch chain a probe.
    pub(crate) fn spread(self) -> usize {
        match self {
            Self::CharactersOnce => 1,
            Self::Plain | Self::Parallax => 4,
        }
    }
}

/// A set of reflection probes uploaded to the renderer ([`Renderer::upload_reflection_probes`]).
///
/// [`Renderer::upload_reflection_probes`]: crate::Renderer::upload_reflection_probes
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ReflectionProbesHandle(u32);

/// A probe's box and where it was baked from, world space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ProbeBox {
    pub position: Vec3,
    pub min: Vec3,
    pub max: Vec3,
}

impl ProbeBox {
    /// How far past the box's faces its cube reaches, fading out.
    pub(crate) fn fade(&self) -> f32 {
        (0.25 * (self.max - self.min).min_element()).min(MAX_FADE)
    }

    /// Whether the probe reaches into the cell from `low` to `low + side`: its box grown by [`Self::fade`]
    /// overlaps it.
    fn reaches_cell(&self, low: Vec3, side: f32) -> bool {
        let fade = Vec3::splat(self.fade());
        (low + side).cmpgt(self.min - fade).all() && low.cmplt(self.max + fade).all()
    }

    /// The largest weight it has anywhere in the cell from `low` to `low + side` ([`Self::weight`] at the
    /// cell's point nearest the box): 1 where the box meets the cell.
    fn weight_in_cell(&self, low: Vec3, side: f32) -> f32 {
        let outside = (self.min - (low + side)).max(low - self.max).max(Vec3::ZERO).length();
        (1.0 - outside / self.fade()).clamp(0.0, 1.0)
    }

    /// How much of its cube a point takes: 1 inside the box and on its faces, since a box is the room its
    /// probe stands in and its walls lie on them, falling to 0 over [`Self::fade`] past them (WGSL
    /// `probe_weight`).
    pub(crate) fn weight(&self, point: Vec3) -> f32 {
        let outside = (self.min - point).max(point - self.max).max(Vec3::ZERO).length();
        (1.0 - outside / self.fade()).clamp(0.0, 1.0)
    }
}

/// The environment's table of which probes each cell of the zone reads: cells of [`CELL_SIDE`] (doubled
/// until they fit [`MAX_CELLS`] and each axis the device's 3D textures, review F4) over the union of the
/// probes' reaches (each box grown by its fade), each naming the two probes that reach into it with the
/// largest weight anywhere in it, the one baked nearer its centre first where they tie, or
/// [`NO_CELL_PROBE`]. A pixel takes the one of its cell's two whose weight at it is larger, the first where
/// they tie (`probe_at`, WGSL `environment_reflection`). A cell any of a probe reaches names one, so a
/// pixel's weight, which the shader takes from the box itself, falls to 0 before the table's cells can
/// stop naming its probe. A pixel inside a box reads it whole wherever no more than two boxes meet its
/// cell: the box meets the cell, so it is one of the two, and its weight there is 1 (review F3,
/// 2026-11-15: one probe a cell, the one baked nearest, gave a strip inside a box by a wall it shares the
/// neighbour's fade).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CellTable {
    pub origin: Vec3,
    pub side: f32,
    pub dims: [u32; 3],
    /// x fastest, then y, then z: per cell, its first probe and its second.
    pub cells: Vec<[u8; 2]>,
}

impl CellTable {
    /// The table of `boxes` whose sides are each at most `max_side` cells (the device's
    /// `max_texture_dimension_3d`), or `None` if none can be: their reaches aren't finite.
    pub(crate) fn build(boxes: &[ProbeBox], max_side: u32) -> Option<Self> {
        debug_assert!(!boxes.is_empty() && boxes.len() <= MAX_PROBES);
        let min = boxes.iter().fold(Vec3::splat(f32::MAX), |min, probe| min.min(probe.min - probe.fade()));
        let max = boxes.iter().fold(Vec3::splat(f32::MIN), |max, probe| max.max(probe.max + probe.fade()));
        let extent = max - min;
        if !extent.is_finite() {
            return None;
        }
        let mut side = CELL_SIDE;
        let dims = loop {
            let dims = (extent / side).ceil().max(Vec3::ONE).as_uvec3();
            if dims.max_element() <= max_side
                && dims
                    .to_array()
                    .into_iter()
                    .try_fold(1u32, u32::checked_mul)
                    .is_some_and(|cells| cells as usize <= MAX_CELLS)
            {
                break dims;
            }
            if dims == glam::UVec3::ONE {
                return None;
            }
            side *= 2.0;
        };
        let mut cells = Vec::with_capacity((dims.x * dims.y * dims.z) as usize);
        let mut reaching = Vec::with_capacity(boxes.len());
        for z in 0..dims.z {
            for y in 0..dims.y {
                for x in 0..dims.x {
                    let low = min + Vec3::new(x as f32, y as f32, z as f32) * side;
                    let centre = low + 0.5 * side;
                    // The probes reaching in, by their largest weight in the cell, then by how near
                    // their baked position is to its centre, then by index.
                    reaching.clear();
                    for (index, probe) in boxes.iter().enumerate() {
                        if probe.reaches_cell(low, side) {
                            let weight = probe.weight_in_cell(low, side);
                            reaching.push((weight, probe.position.distance_squared(centre), index));
                        }
                    }
                    reaching.sort_unstable_by(|a, b| {
                        b.0.total_cmp(&a.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2))
                    });
                    let named = |rank: usize| reaching.get(rank).map_or(NO_CELL_PROBE, |probe| probe.2 as u8);
                    cells.push([named(0), named(1)]);
                }
            }
        }
        Some(Self { origin: min, side, dims: dims.to_array(), cells })
    }

    /// The probe a point at `point` reads, of `boxes` the table was built from, as the shader finds it
    /// (`environment_reflection`): of its cell's two, the one whose weight at the point is larger, the
    /// first where they tie.
    #[cfg(test)]
    fn probe_at(&self, boxes: &[ProbeBox], point: Vec3) -> Option<usize> {
        let cell = ((point - self.origin) / self.side).floor();
        let dims = Vec3::new(self.dims[0] as f32, self.dims[1] as f32, self.dims[2] as f32);
        if cell.cmplt(Vec3::ZERO).any() || cell.cmpge(dims).any() {
            return None;
        }
        let [x, y, z] = cell.as_uvec3().to_array();
        let [first, second] = self.cells[(x + self.dims[0] * (y + self.dims[1] * z)) as usize];
        let weight = |probe: u8| boxes[usize::from(probe)].weight(point);
        let probe = if second != NO_CELL_PROBE && weight(second) > weight(first) { second } else { first };
        (probe != NO_CELL_PROBE).then_some(usize::from(probe))
    }
}

/// Picks a character's probe on the CPU, from where its body's centre stands: of the probes that reach it, the
/// one weighing most there, the one baked nearest where they tie, fading out past the box's faces as the
/// environment's does.
#[derive(Clone, Debug, Default)]
pub(crate) struct ProbePicker {
    boxes: Vec<ProbeBox>,
}

impl ProbePicker {
    /// The probe a character centred at `centre` reflects, and how much of it: ([`NO_PROBE`], 0) beyond
    /// every probe's reach.
    pub(crate) fn pick(&self, centre: Vec3) -> (u32, f32) {
        // The weight first: one baked nearer can reach only its fade into the box the character stands in.
        let picked = self
            .boxes
            .iter()
            .enumerate()
            .map(|(index, probe)| (index, probe, probe.weight(centre)))
            .filter(|&(_, _, weight)| weight > 0.0)
            .min_by(|(_, a, a_weight), (_, b, b_weight)| {
                let distance = |probe: &ProbeBox| probe.position.distance_squared(centre);
                b_weight.total_cmp(a_weight).then_with(|| distance(a).total_cmp(&distance(b)))
            });
        picked.map_or((NO_PROBE, 0.0), |(index, _, weight)| (index as u32, weight))
    }
}

/// One probe as the environment reads it (WGSL `ReflectionProbe`). 48 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuProbe {
    /// xyz: the box's least corner; w: 0.
    pub box_min: [f32; 4],
    /// xyz: its greatest corner; w: how far past the box its cube reaches, fading out, metres.
    pub box_max: [f32; 4],
    /// xyz: where its cubes were baked from; w: 0.
    pub position: [f32; 4],
}

/// The environment's probes (WGSL `ReflectionUniforms`). 2,048 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct ProbeUniforms {
    /// xyz: the cell table's least corner; w: a cell's side.
    pub cells_origin: [f32; 4],
    /// xyz: cells along each axis, 0 without probes; w: probes.
    pub cells: [u32; 4],
    pub probes: [GpuProbe; MAX_PROBES],
}

/// A frame's composition (WGSL `ComposeUniforms`). 64 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct ComposeUniforms {
    /// The layer each blended key's +X face starts at (key × 6).
    pub keys: [u32; 4],
    pub weights: [f32; 4],
    /// x: the composed size; y: baked texels a composed texel averages along a side; zw: 0.
    pub size: [u32; 4],
    /// x: the weather's share of the baked scene ([`ProbeKeys::share`], M6 Z3), never of the sky share; yzw: 0.
    pub scene: [f32; 4],
}

const _: () = {
    assert!(size_of::<GpuProbe>() == 48);
    assert!(size_of::<ProbeUniforms>() == 2048);
    assert!(size_of::<ComposeUniforms>() == 64);
};

/// When a set's probes are composed: which are out of date, and which one this frame composes.
///
/// `epoch` counts changes to what composition reads; a probe composed at an earlier one is out of date.
/// Plain data, so a lost frame puts back the copy taken before it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ComposeSchedule {
    count: usize,
    epoch: u64,
    /// Per probe, the epoch it was last composed at: 0 never.
    composed: [u64; MAX_PROBES],
    /// The keys and authored sky the last frame composed against.
    keys: ProbeKeys,
    sky: Vec3,
    /// Last ambient seen, including changes too small to recompose during a fade.
    seen: Vec3,
    /// Sky cube faces still to redraw since the sky jumped, while every frame is a change: none once the cube has
    /// caught up, which a jump of the ambient's sky alone, which the cube doesn't draw, leaves it (M6 line 51).
    settling: u32,
    /// The sky cube still shows the sky from before a jump on some face ([`Self::follow_cube`]).
    turning: bool,
    /// Mobile-Low's: the hour's slow moves change nothing; only jumps do.
    frozen: bool,
    /// Compose every probe out of date in the next frame: a set just shown, or a capture's.
    finish: bool,
    /// The probes not yet composed since the set was shown, as bits (M6 E4): while any is, the set is being made
    /// and nothing reads it. A jump makes no probe unmade again.
    unmade: u64,
    /// Probes a frame composes while any is unmade: the whole set for one shown at once, which its first frame
    /// finishes, the tier's bound for one shown under a cover ([`Self::spread`]).
    bound: usize,
}

impl ComposeSchedule {
    /// A set of `count` probes just shown: the next frame composes them all.
    pub(crate) fn new(count: usize, frozen: bool) -> Self {
        let count = count.min(MAX_PROBES);
        Self {
            count,
            epoch: 1,
            composed: [0; MAX_PROBES],
            keys: ProbeKeys::default(),
            sky: Vec3::ZERO,
            settling: 0,
            turning: false,
            seen: Vec3::ZERO,
            frozen,
            finish: true,
            unmade: (1 << count) - 1,
            bound: MAX_PROBES,
        }
    }

    /// A set of `count` probes just shown under a cover (a trip's wipe, M6 E4): `bound` of them a frame, the
    /// nearest the camera first, until every one is made; a capture still finishes them at once
    /// ([`Self::finish`]).
    pub(crate) fn spread(count: usize, frozen: bool, bound: usize) -> Self {
        Self { finish: false, bound: bound.max(1), ..Self::new(count, frozen) }
    }

    /// Composes every probe out of date in the next frame (a capture's, which no rotation may decide).
    pub(crate) fn finish(&mut self) {
        self.finish = true;
    }

    /// Whether every probe has been composed since the set was shown.
    pub(crate) fn whole(&self) -> bool {
        self.unmade == 0
    }

    /// Whether the set is whole once the next frame has composed: every probe is made, or that frame makes the
    /// rest, since it finishes or they're within its bound. The set is read from that frame on, never before.
    pub(crate) fn whole_after_next(&self) -> bool {
        self.finish || self.unmade.count_ones() as usize <= self.bound
    }

    /// Whether any probe is out of date.
    #[cfg(test)]
    fn any_due(&self) -> bool {
        self.composed[..self.count].iter().any(|&composed| composed < self.epoch)
    }

    /// When the last old face goes, every probe already composed still holds some of the
    /// previous sky, including probes that were current throughout the turn.
    pub(crate) fn follow_cube(&mut self, turning: bool) {
        if self.turning && !turning {
            self.epoch += 1;
        }
        self.turning = turning;
    }

    /// The probes a frame composes, as bits (probe `i` at bit `i`), after [`Self::follow_cube`].
    pub(crate) fn frame(
        &mut self,
        keys: ProbeKeys,
        sky: Vec3,
        faces: u32,
        caught_up: bool,
        eye: Option<Vec3>,
        boxes: &[ProbeBox],
    ) -> u64 {
        let first = self.composed[..self.count].iter().all(|&composed| composed == 0);
        let sky_jump =
            !first && (sky - self.sky).abs().max_element() > SKY_JUMP * sky.max(self.sky).max_element();
        let jump = sky_jump || (!first && keys_change(&self.keys, &keys) > KEY_JUMP);
        if jump {
            // The nearest first: every probe is as old as every other.
            self.composed = [0; MAX_PROBES];
            self.settling = self.settling.max(u32::from(sky_jump) * SKY_FACES);
        }
        // A still cube can draw no face for an entire ambient fade. Accumulate its drift
        // against the last accepted input, then flush the remainder on a still or capture frame.
        let settled = !self.frozen && sky != self.sky && (self.seen == sky || self.finish);
        let refreshed = caught_up && faces > 0 && (!self.frozen || faces == SKY_FACES);
        if jump || settled || refreshed || self.settling > 0 || (!self.frozen && keys != self.keys) {
            self.epoch += 1;
            self.sky = sky;
        }
        // Mobile-Low freezes slow drift and reacts only to jumps between frames.
        if first || self.frozen {
            self.sky = sky;
        }
        self.settling = if caught_up { 0 } else { self.settling.saturating_sub(faces) };
        self.keys = keys;
        self.seen = sky;
        let epoch = self.epoch;
        if std::mem::take(&mut self.finish) {
            let mut bits = 0;
            for (probe, composed) in self.composed[..self.count].iter_mut().enumerate() {
                if *composed < epoch {
                    *composed = epoch;
                    bits |= 1 << probe;
                }
            }
            self.unmade &= !bits;
            return bits;
        }
        let distance = |probe: usize| {
            eye.zip(boxes.get(probe)).map_or(0.0, |(eye, probe)| eye.distance_squared(probe.position))
        };
        if self.unmade != 0 {
            // A set shown under a cover: its unmade probes, the bound's worth a frame, nearest first.
            let mut bits = 0u64;
            for _ in 0..self.bound {
                let unmade = self.unmade & !bits;
                let next = (0..self.count)
                    .filter(|&probe| unmade & (1 << probe) != 0)
                    .min_by(|&a, &b| distance(a).total_cmp(&distance(b)));
                let Some(probe) = next else { break };
                self.composed[probe] = epoch;
                bits |= 1 << probe;
            }
            self.unmade &= !bits;
            return bits;
        }
        let composed = &self.composed;
        let next = (0..self.count.min(boxes.len()))
            .filter(|&probe| composed[probe] < epoch)
            .min_by(|&a, &b| composed[a].cmp(&composed[b]).then(distance(a).total_cmp(&distance(b))));
        next.map_or(0, |probe| {
            self.composed[probe] = self.epoch;
            1 << probe
        })
    }
}

/// The keys a frame composes from: `keys` as they are, or for Mobile-Low (`frozen`) the heaviest alone, at the
/// weather's share in sixteenths ([`FROZEN_SHARE_STEPS`]); the frame's first key alone, at the clear day's share,
/// when time of day gave none.
pub(crate) fn composed_keys(keys: ProbeKeys, frozen: bool) -> ProbeKeys {
    let weighed = keys.is_valid() && keys.weights.iter().sum::<f32>() > 0.0;
    let keys = if weighed { keys } else { ProbeKeys::single(0) };
    if !frozen {
        return keys;
    }
    let heaviest =
        (0..keys.keys.len()).max_by(|&a, &b| keys.weights[a].total_cmp(&keys.weights[b])).unwrap_or(0);
    let share = (keys.share * FROZEN_SHARE_STEPS).round() / FROZEN_SHARE_STEPS;
    ProbeKeys { share, ..ProbeKeys::single(keys.keys[heaviest]) }
}

/// The steps Mobile-Low's frozen composition takes the weather's share in (M6 Z3). It composes again only on a jump
/// ([`ProbeMode::CharactersOnce`]), which a lid closing over minutes never makes a frame at a time; a sixteenth
/// is past [`KEY_JUMP`], so each step it crosses composes again. A clear day's 1 stays 1 to the bit.
const FROZEN_SHARE_STEPS: f32 = 16.0;

/// An uploaded set: every key of every probe, and what its probes are.
#[derive(Debug)]
pub(crate) struct ProbeSet {
    /// The size its keys are held at, texels a side: the cook's, or on Mobile-Low the size it composes at
    /// ([`ProbeSet::new`]'s `hold`).
    pub size: u32,
    pub keys: u32,
    pub boxes: Vec<ProbeBox>,
    /// Which probes each cell of the zone reads, sized for the device ([`CellTable::build`]).
    pub table: CellTable,
    /// Per probe, every key: six layers a key.
    pub views: Vec<wgpu::TextureView>,
    pub bytes: u64,
}

impl ProbeSet {
    /// Uploads `probes`, checked by `ReflectionProbes::read`, each key held at `hold` texels a side where
    /// that's under the cook's: Mobile-Low's, whose composition would average the cook's texels down to it
    /// anyway (`ArchivedReflectionProbes::cube_at` averages them as it would). A set held smaller composes at
    /// that size on any tier it's handed to ([`composed_size`]). Fails if the device can't hold a probe's
    /// keys in one texture, or its cell table in the device's 3D textures.
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        probes: &ArchivedReflectionProbes,
        hold: u32,
    ) -> Result<Self, RenderError> {
        let size = composed_size(probes.size(), hold);
        let keys = probes.key_hours().len() as u32;
        let count = probes.probes.len();
        let limits = device.limits();
        let too_large =
            RenderError::ReflectionProbesTooLarge { probes: count as u32, keys, size: probes.size() };
        if count == 0
            || count > MAX_PROBES
            || 6 * keys > limits.max_texture_array_layers
            || size > limits.max_texture_dimension_2d
        {
            return Err(too_large);
        }
        let boxes: Vec<ProbeBox> = probes
            .probes
            .iter()
            .map(|probe| ProbeBox {
                position: Vec3::from_array(probe.position.map(|v| v.to_native())),
                min: Vec3::from_array(probe.parallax_min.map(|v| v.to_native())),
                max: Vec3::from_array(probe.parallax_max.map(|v| v.to_native())),
            })
            .collect();
        let table = CellTable::build(&boxes, limits.max_texture_dimension_3d).ok_or(too_large)?;
        let layers = 6 * keys;
        let mut texels: Vec<u16> = Vec::with_capacity(
            sapphire_assets::reflections::ReflectionProbes::cube_len(size) * keys as usize,
        );
        let views = (0..count)
            .map(|probe| {
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("reflection probe keys"),
                    size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: layers },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: STORAGE_FORMAT,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                texels.clear();
                for key in 0..keys as usize {
                    probes.cube_at(probe, key, size, &mut texels);
                }
                queue.write_texture(
                    texture.as_image_copy(),
                    bytemuck::cast_slice(&texels),
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(size * 8),
                        rows_per_image: Some(size),
                    },
                    texture.size(),
                );
                texture.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("reflection probe keys"),
                    dimension: Some(wgpu::TextureViewDimension::D2Array),
                    ..Default::default()
                })
            })
            .collect();
        let bytes = count as u64 * u64::from(layers) * u64::from(size) * u64::from(size) * 8;
        Ok(Self { size, keys, boxes, table, views, bytes })
    }
}

/// Every uploaded set, by handle.
#[derive(Debug, Default)]
pub(crate) struct ProbeSets {
    slots: Vec<Option<ProbeSet>>,
}

impl ProbeSets {
    pub(crate) fn insert(&mut self, set: ProbeSet) -> ReflectionProbesHandle {
        let index = self.slots.iter().position(Option::is_none).unwrap_or_else(|| {
            self.slots.push(None);
            self.slots.len() - 1
        });
        self.slots[index] = Some(set);
        ReflectionProbesHandle(index as u32)
    }

    pub(crate) fn get(&self, handle: ReflectionProbesHandle) -> Option<&ProbeSet> {
        self.slots.get(handle.0 as usize)?.as_ref()
    }

    pub(crate) fn remove(&mut self, handle: ReflectionProbesHandle) -> Option<ProbeSet> {
        self.slots.get_mut(handle.0 as usize)?.take()
    }

    /// Sets held.
    pub(crate) fn len(&self) -> u32 {
        self.slots.iter().flatten().count() as u32
    }

    /// Their keys' bytes.
    pub(crate) fn bytes(&self) -> u64 {
        self.slots.iter().flatten().map(|set| set.bytes).sum()
    }
}

/// The size a set baked at `baked` composes at on a tier whose reflection cube is `tier` a side: the
/// tier's, or the bake's where it's smaller, never under 8.
pub(crate) fn composed_size(baked: u32, tier: u32) -> u32 {
    tier.min(baked).max(MIN_COMPOSED)
}

/// Levels of a composed cube of `size`: down to 8 texels.
pub(crate) fn composed_mips(size: u32) -> u32 {
    (size / MIN_COMPOSED).max(1).ilog2() + 1
}

/// Bytes of `probes` composed cubes of `size` with their levels.
pub(crate) fn composed_bytes(probes: u32, size: u32) -> u64 {
    (0..composed_mips(size)).map(|mip| 6 * u64::from(probes) * u64::from(size >> mip).pow(2) * 8).sum()
}

/// One probe's bind groups: its composition's, then its prefilter's per level past the first.
#[derive(Debug)]
pub(crate) struct ProbeGroups {
    pub compose: wgpu::BindGroup,
    pub prefilter: Vec<wgpu::BindGroup>,
}

/// The set the renderer shows.
#[derive(Debug)]
pub(crate) struct ActiveProbes {
    pub handle: ReflectionProbesHandle,
    pub size: u32,
    pub mips: u32,
    /// Baked texels a composed texel averages along a side.
    pub step: u32,
    pub keys: u32,
    /// Group 0's binding 17: every composed cube.
    pub view: wgpu::TextureView,
    /// Group 0's binding 18.
    pub cells: wgpu::TextureView,
    pub groups: Vec<ProbeGroups>,
    pub boxes: Vec<ProbeBox>,
    pub picker: ProbePicker,
    pub schedule: ComposeSchedule,
    pub bytes: u64,
    /// The environment's view of the set (group 0's binding 19), written once the set is read (M6 E4).
    pub uniforms: ProbeUniforms,
    /// The environment and the characters read it: from the frame that makes it whole on. Until then it reads as
    /// no set, the sky's reflection alone, as a zone without probes does.
    pub read: bool,
    /// The prefilter's per-level uniforms, which its groups bind.
    _prefilter_uniforms: wgpu::Buffer,
}

/// What showing a set needs of the ambient pass.
pub(crate) struct ActiveBindings<'a> {
    pub compose: &'a wgpu::BindGroupLayout,
    pub prefilter: &'a wgpu::BindGroupLayout,
    pub sky_light: &'a wgpu::Buffer,
    pub sky_cube: &'a wgpu::TextureView,
    /// The ambient uniforms' buffer and where the composition's region starts in it.
    pub uniforms: (&'a wgpu::Buffer, u64),
}

impl ActiveProbes {
    /// Shows `set` (`handle`) at a tier's reflection size `tier` read as `read`, Mobile-Low's way where
    /// `frozen`: makes its composed texture, cell table and groups, and writes the environment's uniforms
    /// into `probe_uniforms`, or none while it's made. Its first frame composes every probe, or with `spread`
    /// (M6 E4, a show under a cover) that many a frame, the set read as none until the frame that makes it whole.
    #[expect(clippy::too_many_arguments, reason = "the set, the tier's choices and the pass's bindings")]
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        handle: ReflectionProbesHandle,
        set: &ProbeSet,
        tier: u32,
        read: ProbeRead,
        frozen: bool,
        spread: Option<usize>,
        bindings: &ActiveBindings<'_>,
        probe_uniforms: &wgpu::Buffer,
    ) -> Self {
        let count = set.boxes.len() as u32;
        let size = composed_size(set.size, tier);
        let mips = composed_mips(size);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("reflection probes"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 6 * count },
            mip_level_count: mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: STORAGE_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("reflection probes"),
            dimension: Some(read.dimension()),
            ..Default::default()
        });
        let probe_view = |probe: u32, mip: u32, dimension| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("reflection probe"),
                dimension: Some(dimension),
                base_mip_level: mip,
                mip_level_count: Some(1),
                base_array_layer: 6 * probe,
                array_layer_count: Some(6),
                ..Default::default()
            })
        };
        // Each level's prefilter: the reflection cube's lobes over this chain, its faces from the first.
        let prefilter_uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("reflection probe prefilter"),
            size: super::REGION_ALIGNMENT * u64::from(mips),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        for (mip, uniforms) in super::prefilter_values(size, mips, 0).iter().enumerate().take(mips as usize) {
            let uniforms = super::PrefilterUniforms {
                mip: [uniforms.mip[0], uniforms.mip[1], uniforms.mip[2], 0.0],
                ..*uniforms
            };
            queue.write_buffer(
                &prefilter_uniforms,
                super::REGION_ALIGNMENT * mip as u64,
                bytemuck::bytes_of(&uniforms),
            );
        }
        let (uniform_buffer, compose_region) = bindings.uniforms;
        let groups = (0..count)
            .map(|probe| {
                let target = probe_view(probe, 0, wgpu::TextureViewDimension::D2Array);
                let compose = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("reflection probe compose"),
                    layout: bindings.compose,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 2, resource: bindings.sky_light.as_entire_binding() },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::TextureView(bindings.sky_cube),
                        },
                        wgpu::BindGroupEntry {
                            binding: 7,
                            resource: wgpu::BindingResource::TextureView(&target),
                        },
                        wgpu::BindGroupEntry {
                            binding: 9,
                            resource: wgpu::BindingResource::TextureView(&set.views[probe as usize]),
                        },
                        wgpu::BindGroupEntry {
                            binding: 10,
                            resource: super::region(
                                uniform_buffer,
                                compose_region,
                                size_of::<ComposeUniforms>(),
                            ),
                        },
                    ],
                });
                let prefilter = (1..mips)
                    .map(|mip| {
                        let source = probe_view(probe, mip - 1, wgpu::TextureViewDimension::Cube);
                        let target = probe_view(probe, mip, wgpu::TextureViewDimension::D2Array);
                        device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("reflection probe prefilter"),
                            layout: bindings.prefilter,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 2,
                                    resource: bindings.sky_light.as_entire_binding(),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 4,
                                    resource: wgpu::BindingResource::TextureView(&source),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 6,
                                    resource: super::region(
                                        &prefilter_uniforms,
                                        super::REGION_ALIGNMENT * u64::from(mip),
                                        size_of::<super::PrefilterUniforms>(),
                                    ),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 7,
                                    resource: wgpu::BindingResource::TextureView(&target),
                                },
                            ],
                        })
                    })
                    .collect();
                ProbeGroups { compose, prefilter }
            })
            .collect();
        let table = &set.table;
        let cells = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("reflection probe cells"),
            size: wgpu::Extent3d {
                width: table.dims[0],
                height: table.dims[1],
                depth_or_array_layers: table.dims[2],
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: CELL_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            cells.as_image_copy(),
            table.cells.as_flattened(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(2 * table.dims[0]),
                rows_per_image: Some(table.dims[1]),
            },
            cells.size(),
        );
        let mut uniforms = ProbeUniforms::zeroed();
        uniforms.cells_origin = table.origin.extend(table.side).to_array();
        uniforms.cells = [table.dims[0], table.dims[1], table.dims[2], count];
        for (gpu, probe) in uniforms.probes.iter_mut().zip(&set.boxes) {
            *gpu = GpuProbe {
                box_min: probe.min.extend(0.0).to_array(),
                box_max: probe.max.extend(probe.fade()).to_array(),
                position: probe.position.extend(0.0).to_array(),
            };
        }
        let schedule = match spread {
            Some(bound) => ComposeSchedule::spread(count as usize, frozen, bound),
            None => ComposeSchedule::new(count as usize, frozen),
        };
        // Read from its first frame where that frame makes it whole: always, shown at once.
        let read = schedule.whole_after_next();
        let written = if read { uniforms } else { ProbeUniforms::zeroed() };
        queue.write_buffer(probe_uniforms, 0, bytemuck::bytes_of(&written));
        Self {
            handle,
            size,
            mips,
            step: (set.size / size).max(1),
            keys: set.keys,
            view,
            cells: cells.create_view(&wgpu::TextureViewDescriptor::default()),
            groups,
            boxes: set.boxes.clone(),
            picker: ProbePicker { boxes: set.boxes.clone() },
            schedule,
            bytes: composed_bytes(count, size),
            uniforms,
            read,
            _prefilter_uniforms: prefilter_uniforms,
        }
    }

    /// Before a frame lists its characters: the set is read from the frame that makes it whole (M6 E4), its
    /// uniforms written into `probe_uniforms` then, ahead of the frame's passes. Returns whether that's this frame.
    pub(crate) fn follow_read(&mut self, queue: &wgpu::Queue, probe_uniforms: &wgpu::Buffer) -> bool {
        if self.read || !self.schedule.whole_after_next() {
            return false;
        }
        self.read = true;
        queue.write_buffer(probe_uniforms, 0, bytemuck::bytes_of(&self.uniforms));
        true
    }

    /// The composition's uniforms for a frame blending `keys`.
    pub(crate) fn compose_uniforms(&self, keys: ProbeKeys) -> ComposeUniforms {
        let mut uniforms = ComposeUniforms {
            size: [self.size, self.step, 0, 0],
            scene: [keys.share, 0.0, 0.0, 0.0],
            ..ComposeUniforms::default()
        };
        for (slot, (&key, &weight)) in keys.keys.iter().zip(&keys.weights).enumerate() {
            if key < self.keys && weight > 0.0 {
                uniforms.keys[slot] = 6 * key;
                uniforms.weights[slot] = weight;
            }
        }
        uniforms
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(position: Vec3, min: Vec3, max: Vec3) -> ProbeBox {
        ProbeBox { position, min, max }
    }

    #[test]
    fn cells_name_the_probe_reaching_them_and_the_nearest_where_several_do() {
        // A hall from x = 0 to 6 and a yard from 4 to 12 that overlaps it by 2 m, both 3 m high and 2 deep:
        // each reaches 0.5 m past its box (a quarter of 2 m), so the table starts at -0.5 in 1 m cells.
        let hall = probe(Vec3::new(1.0, 1.5, 1.0), Vec3::ZERO, Vec3::new(6.0, 3.0, 2.0));
        let yard = probe(Vec3::new(10.0, 1.5, 1.0), Vec3::new(4.0, 0.0, 0.0), Vec3::new(12.0, 3.0, 2.0));
        let boxes = [hall, yard];
        let table = CellTable::build(&boxes, 2048).expect("fits");
        assert_eq!((table.origin, table.side, table.dims), (Vec3::splat(-0.5), 1.0, [13, 4, 3]));
        assert_eq!(table.probe_at(&boxes, Vec3::new(0.5, 0.5, 0.5)), Some(0));
        assert_eq!(table.probe_at(&boxes, Vec3::new(11.5, 2.5, 1.5)), Some(1));
        // A wall on the box's face, and the cell past it that the fade reaches into.
        assert_eq!(table.probe_at(&boxes, Vec3::new(-0.2, 1.0, 1.0)), Some(0));
        assert_eq!(table.probe_at(&boxes, Vec3::new(12.2, 1.0, 1.0)), Some(1));
        // Where both reach, the probe baked nearer the cell's centre: the cell from 4.5 to 5.5 is centred
        // 4 m from the hall's and 5 from the yard's.
        assert_eq!(table.probe_at(&boxes, Vec3::new(4.6, 1.5, 1.5)), Some(0));
        let boxes =
            [hall, probe(Vec3::new(7.0, 1.5, 1.0), Vec3::new(4.0, 0.0, 0.0), Vec3::new(12.0, 3.0, 2.0))];
        let table = CellTable::build(&boxes, 2048).expect("fits");
        assert_eq!(table.probe_at(&boxes, Vec3::new(4.6, 1.5, 1.5)), Some(1), "now nearer the yard's");
        // Outside the table, and a cell of the table no probe reaches.
        assert_eq!(table.probe_at(&boxes, Vec3::new(-1.0, 1.0, 1.0)), None);
        assert_eq!(table.probe_at(&boxes, Vec3::new(13.0, 1.0, 1.0)), None);
        let boxes =
            [hall, probe(Vec3::new(10.0, 1.5, 1.0), Vec3::new(8.0, 0.0, 0.0), Vec3::new(12.0, 3.0, 2.0))];
        let apart = CellTable::build(&boxes, 2048).expect("fits");
        assert_eq!(
            apart.probe_at(&boxes, Vec3::new(7.0, 1.5, 1.5)),
            None,
            "between the reaches, 6.5 and 7.5"
        );
    }

    #[test]
    fn cells_grow_until_a_large_zone_fits() {
        let huge = probe(Vec3::splat(48.0), Vec3::ZERO, Vec3::new(1000.0, 96.0, 1000.0));
        let table = CellTable::build(&[huge], 2048).expect("fits");
        let cells = table.dims.iter().map(|&d| d as usize).product::<usize>();
        assert!(cells <= MAX_CELLS && table.side == 8.0, "{table:?}");
        assert_eq!(table.cells.len(), cells);
        assert!(table.cells.iter().all(|&cell| cell == [0, NO_CELL_PROBE]));
    }

    /// Inside one box, by a wall it shares with a neighbour whose cube reaches past it, a point reads
    /// its own box's probe whole, never the neighbour's fade: the neighbour's probe baked nearer the
    /// cell's centre used to take the cell, so a strip of the hall's floor faded toward the yard's cube.
    #[test]
    fn a_point_inside_one_box_never_reads_a_neighbours_fade() {
        // A hall from x = 0 to 10 baked at 2, and a yard beside it from 10 to 14 baked by the shared
        // wall: the yard reaches 0.5 m into the hall.
        let hall = probe(Vec3::new(2.0, 1.5, 2.0), Vec3::ZERO, Vec3::new(10.0, 3.0, 4.0));
        let yard = probe(Vec3::new(10.5, 1.5, 2.0), Vec3::new(10.0, 0.0, 0.0), Vec3::new(14.0, 3.0, 4.0));
        let boxes = [hall, yard];
        let table = CellTable::build(&boxes, 2048).expect("fits");
        for step in 0..=200 {
            let x = 8.0 + 0.01 * step as f32;
            for point in [Vec3::new(x, 0.0, 2.0), Vec3::new(x, 1.3, 0.7)] {
                let read = table.probe_at(&boxes, point).map(|probe| boxes[probe].weight(point));
                assert_eq!(read, Some(1.0), "at {point}: the hall whole");
            }
            let point = Vec3::new(20.0 - x, 0.0, 2.0);
            let read = table.probe_at(&boxes, point).map(|probe| boxes[probe].weight(point));
            assert_eq!(read, Some(1.0), "at {point}: the yard whole");
        }
    }

    /// The table fits the device's 3D textures as well as its own cap (review F4): a 3 km street's cells
    /// double until every axis is within the limit (Metal's 2048, Vulkan's floor of 256), and a set no
    /// table can hold is refused.
    #[test]
    fn cells_grow_until_every_axis_fits_the_devices_3d_textures() {
        let street = probe(Vec3::new(1.0, 1.5, 1.0), Vec3::ZERO, Vec3::new(3000.0, 3.0, 2.0));
        for limit in [2048, 256] {
            let table = CellTable::build(&[street], limit).expect("fits");
            assert!(table.dims.iter().all(|&d| d <= limit), "{limit}: {table:?}");
            assert_eq!(table.cells.len(), table.dims.iter().map(|&d| d as usize).product::<usize>());
            assert_eq!(table.probe_at(&[street], Vec3::new(2999.0, 1.0, 1.0)), Some(0));
        }
        assert_eq!(CellTable::build(&[street], 4096).expect("fits").side, 1.0, "within both at 1 m");
        assert!(CellTable::build(&[street], 0).is_none());
        let vast = probe(Vec3::ZERO, Vec3::ZERO, Vec3::splat(1e12));
        let table = CellTable::build(&[vast], 256).expect("coarsens before multiplying");
        assert!(table.cells.len() <= MAX_CELLS);
        let endless = probe(Vec3::ZERO, Vec3::ZERO, Vec3::new(f32::INFINITY, 3.0, 2.0));
        assert!(CellTable::build(&[endless], 2048).is_none());
    }

    #[test]
    fn a_character_picks_the_box_it_stands_in_fading_out_past_its_faces() {
        let hall = probe(Vec3::new(1.0, 1.5, 1.0), Vec3::ZERO, Vec3::new(6.0, 3.0, 4.0));
        let picker = ProbePicker { boxes: vec![hall] };
        assert_eq!(picker.pick(Vec3::new(3.0, 1.0, 2.0)), (0, 1.0));
        assert_eq!(picker.pick(Vec3::new(6.0, 1.0, 2.0)), (0, 1.0), "on the box's face, as a wall is");
        assert_eq!(picker.pick(Vec3::new(9.0, 1.0, 2.0)), (NO_PROBE, 0.0));
        // The fade is a quarter of the least side, at most half a metre: 0.5 m here, past the face.
        let (probe, weight) = picker.pick(Vec3::new(6.25, 1.0, 2.0));
        assert_eq!(probe, 0);
        assert!((weight - 0.5).abs() < 1e-5, "{weight}");
        // Past an edge the distance is to the edge: 0.3 and 0.4 m out are 0.5 m from it.
        let (_, weight) = picker.pick(Vec3::new(6.3, 1.0, 4.4));
        assert!(weight.abs() < 1e-5, "{weight}");
        assert_eq!(picker.pick(Vec3::new(6.6, 1.0, 2.0)), (NO_PROBE, 0.0));
    }

    /// Inside one box, by a wall it shares with a neighbour whose probe was baked nearer, a character takes its
    /// own box's probe whole, as the floor under it does, never the neighbour's fade.
    #[test]
    fn a_character_inside_one_box_never_picks_a_neighbours_fade() {
        // A hall from x = 0 to 10 baked at 2, and a yard beside it from 10 to 14 baked by the shared wall.
        let hall = probe(Vec3::new(2.0, 1.5, 2.0), Vec3::ZERO, Vec3::new(10.0, 3.0, 4.0));
        let yard = probe(Vec3::new(10.5, 1.5, 2.0), Vec3::new(10.0, 0.0, 0.0), Vec3::new(14.0, 3.0, 4.0));
        for (boxes, in_hall, in_yard) in [(vec![hall, yard], 0, 1), (vec![yard, hall], 1, 0)] {
            let picker = ProbePicker { boxes };
            for x in [9.0, 9.55, 9.75, 9.95] {
                assert_eq!(picker.pick(Vec3::new(x, 1.0, 2.0)), (in_hall, 1.0), "at {x}: the hall whole");
                let x = 20.0 - x;
                assert_eq!(picker.pick(Vec3::new(x, 1.0, 2.0)), (in_yard, 1.0), "at {x}: the yard whole");
            }
        }
        // Where two boxes overlap both weigh 1: the probe baked nearer.
        let porch = probe(Vec3::new(9.0, 1.5, 2.0), Vec3::new(8.0, 0.0, 0.0), Vec3::new(12.0, 3.0, 4.0));
        let picker = ProbePicker { boxes: vec![hall, porch] };
        assert_eq!(picker.pick(Vec3::new(9.0, 1.0, 2.0)), (1, 1.0));
    }

    #[test]
    fn a_surface_on_a_box_face_takes_its_probe_whole() {
        // The shelter's floor and walls lie on its probe's box (spec §5.12): they reflect the probe, not the
        // sky.
        let shelter =
            probe(Vec3::new(-24.0, 1.6, 30.0), Vec3::new(-27.0, 0.0, 27.7), Vec3::new(-21.0, 3.5, 32.0));
        for point in [Vec3::new(-24.0, 0.0, 30.0), Vec3::new(-27.0, 1.0, 30.0), Vec3::new(-24.0, 3.5, 32.0)] {
            assert_eq!(shelter.weight(point), 1.0, "{point}");
        }
        let table = CellTable::build(&[shelter], 2048).expect("fits");
        assert_eq!(table.probe_at(&[shelter], Vec3::new(-24.0, 0.0, 30.0)), Some(0));
    }

    fn keys(a: u32, b: u32, t: f32) -> ProbeKeys {
        ProbeKeys { keys: [a, b, 0, 0], weights: [1.0 - t, t, 0.0, 0.0], share: 1.0 }
    }

    #[test]
    fn a_shown_set_composes_whole_then_one_probe_a_frame_nearest_first_and_nothing_while_current() {
        let boxes: Vec<ProbeBox> = (0..4)
            .map(|i| {
                let x = 10.0 * i as f32;
                probe(Vec3::new(x, 1.0, 0.0), Vec3::new(x - 4.0, 0.0, -4.0), Vec3::new(x + 4.0, 3.0, 4.0))
            })
            .collect();
        let eye = Some(Vec3::new(31.0, 1.0, 0.0));
        let sky = Vec3::ONE;
        let mut schedule = ComposeSchedule::new(4, false);
        assert_eq!(
            schedule.frame(keys(0, 1, 0.5), sky, 6, true, eye, &boxes),
            0b1111,
            "the whole set the first frame"
        );
        assert!(!schedule.any_due());
        assert_eq!(
            schedule.frame(keys(0, 1, 0.5), sky, 0, true, eye, &boxes),
            0,
            "nothing while nothing changes"
        );
        // The hour moves a little: one a frame, nearest the camera first, every probe once.
        let mut order = Vec::new();
        for frame in 0..4 {
            let t = 0.5 + 0.001 * (frame + 1) as f32;
            order.push(schedule.frame(keys(0, 1, t), sky, 0, true, eye, &boxes));
        }
        assert_eq!(order, [0b1000, 0b0100, 0b0010, 0b0001], "oldest first, then nearest");
        let t = 0.504;
        for _ in 0..4 {
            schedule.frame(keys(0, 1, t), sky, 0, true, eye, &boxes);
        }
        assert_eq!(
            schedule.frame(keys(0, 1, t), sky, 0, true, eye, &boxes),
            0,
            "settled: a probe a frame, one turn"
        );
        // A capture finishes every probe out of date at once.
        schedule.frame(keys(0, 1, 0.6), sky, 0, true, eye, &boxes);
        schedule.finish();
        assert_eq!(schedule.frame(keys(0, 1, 0.6), sky, 0, true, eye, &boxes), 0b0111, "the three still due");
    }

    /// A set shown under a cover (M6 E4), as B4's district shows its 24 on `ci`: the bound a frame, the nearest the
    /// camera first, each probe once, while the hour moves and even across a jump; read from the frame that makes
    /// it whole and never before; then one a frame as any shown set. A capture finishes what's left at once.
    #[test]
    fn a_set_shown_under_a_cover_composes_its_bound_a_frame_nearest_first_and_is_read_only_whole() {
        let boxes: Vec<ProbeBox> = (0..24)
            .map(|i| {
                let x = 4.0 * i as f32;
                probe(Vec3::new(x, 1.0, 0.0), Vec3::new(x - 2.0, 0.0, -2.0), Vec3::new(x + 2.0, 3.0, 2.0))
            })
            .collect();
        // Nearest the first, then each in turn.
        let eye = Some(Vec3::new(-1.0, 1.0, 0.0));
        let sky = Vec3::ONE;
        for bound in [4, 1, 5] {
            let mut schedule = ComposeSchedule::spread(24, false, bound);
            let mut frames: Vec<u64> = Vec::new();
            while !schedule.whole() {
                let frame = frames.len();
                let read = schedule.whole_after_next();
                // The hour moves every frame, and jumps at the third.
                let keys = if frame >= 2 { keys(2, 3, 0.001 * frame as f32) } else { keys(0, 1, 0.5) };
                let bits = schedule.frame(keys, sky, 1, false, eye, &boxes);
                assert_eq!(
                    read,
                    schedule.whole(),
                    "{bound}: read from the frame that makes it whole, never before"
                );
                frames.push(bits);
                assert!(frames.len() <= 24, "it never finished");
            }
            assert_eq!(frames.len(), 24usize.div_ceil(bound), "{bound}: {frames:?}");
            for (frame, &bits) in frames.iter().enumerate() {
                let (first, last) = (frame * bound, (frame * bound + bound).min(24));
                assert_eq!(
                    bits,
                    ((1 << last) - 1) & !((1 << first) - 1),
                    "{bound}: frame {frame}, nearest first"
                );
            }
            // Whole: one a frame from here, as the hour moves, the oldest first.
            let t = 0.001 * frames.len() as f32;
            assert_eq!(schedule.frame(keys(2, 3, t + 0.001), sky, 0, true, eye, &boxes).count_ones(), 1);
        }
        // A capture under the cover finishes the rest at once, and the set is read from that frame.
        let mut schedule = ComposeSchedule::spread(24, false, 4);
        assert!(!schedule.whole_after_next());
        assert_eq!(schedule.frame(keys(0, 1, 0.5), sky, 6, true, eye, &boxes), 0b1111);
        schedule.finish();
        assert!(schedule.whole_after_next());
        assert_eq!(schedule.frame(keys(0, 1, 0.5), sky, 0, true, eye, &boxes), ((1 << 24) - 1) & !0b1111);
        assert!(schedule.whole());
        // Shown at once, as before: whole after its first frame, and read from it.
        let mut schedule = ComposeSchedule::new(24, false);
        assert!(schedule.whole_after_next() && !schedule.whole());
        assert_eq!(schedule.frame(keys(0, 1, 0.5), sky, 6, true, eye, &boxes), (1 << 24) - 1);
        assert!(schedule.whole());
        // A set within its bound is read from its first frame, as one shown at once.
        assert!(ComposeSchedule::spread(4, false, 4).whole_after_next());
        assert_eq!(
            [ProbeMode::Parallax, ProbeMode::Plain, ProbeMode::CharactersOnce].map(ProbeMode::spread),
            [4, 4, 1]
        );
    }

    #[test]
    fn a_jump_starts_again_from_the_nearest_and_waits_for_the_sky_cube() {
        let boxes: Vec<ProbeBox> = (0..3)
            .map(|i| {
                probe(Vec3::new(i as f32, 1.0, 0.0), Vec3::new(-4.0, 0.0, -4.0), Vec3::new(8.0, 3.0, 4.0))
            })
            .collect();
        let mut schedule = ComposeSchedule::new(3, false);
        let eye = Some(Vec3::new(1.2, 1.0, 0.0));
        schedule.frame(keys(0, 1, 0.0), Vec3::ONE, 6, true, eye, &boxes);
        // Half way along a probe's composition, the hour jumps (a trip, a cutscene's cut): the nearest
        // first.
        schedule.frame(keys(0, 1, 0.001), Vec3::ONE, 1, false, eye, &boxes);
        assert_eq!(schedule.frame(keys(2, 3, 0.0), Vec3::ONE, 1, false, eye, &boxes), 0b010);
        // The authored sky jumps: while the sky cube redraws its six faces every frame is a change.
        assert_eq!(schedule.frame(keys(2, 3, 0.0), Vec3::splat(4.0), 1, false, eye, &boxes), 0b010);
        for _ in 0..5 {
            assert_ne!(schedule.frame(keys(2, 3, 0.0), Vec3::splat(4.0), 1, false, eye, &boxes), 0);
        }
        // The frame the last face drew composed one under the whole sky; then the other two, and nothing.
        let rest: Vec<u64> = (0..3)
            .map(|_| schedule.frame(keys(2, 3, 0.0), Vec3::splat(4.0), 1, false, eye, &boxes))
            .collect();
        assert_eq!(rest, [0b010, 0b100, 0]);
    }

    /// M6 line 51: a jump of the ambient's sky alone, which the sky cube doesn't draw, leaves a still cube caught up
    /// and drawing no face: each probe is composed once, then none, never one a frame while the sky stands still.
    #[test]
    fn a_jump_the_still_sky_cube_draws_nothing_for_composes_each_probe_once() {
        let boxes: Vec<ProbeBox> = (0..3)
            .map(|i| {
                probe(Vec3::new(i as f32, 1.0, 0.0), Vec3::new(-4.0, 0.0, -4.0), Vec3::new(8.0, 3.0, 4.0))
            })
            .collect();
        let mut schedule = ComposeSchedule::new(3, false);
        let eye = Some(Vec3::new(1.2, 1.0, 0.0));
        assert_eq!(schedule.frame(keys(0, 1, 0.0), Vec3::ONE, 6, true, eye, &boxes), 0b111);
        let frames: Vec<u64> = (0..20)
            .map(|_| schedule.frame(keys(0, 1, 0.0), Vec3::splat(1.5), 0, true, eye, &boxes))
            .collect();
        assert_eq!(&frames[..3], [0b010, 0b100, 0b001], "the nearest first, each once: {frames:?}");
        assert!(frames[3..].iter().all(|&bits| bits == 0), "then none: {frames:?}");
        assert!(!schedule.any_due() && schedule.settling == 0);
    }

    /// M6 Z3: a set shown while the sky cube still shows the last zone's sky composes each probe made too early once
    /// more, when the cube has turned, and no other; one shown under a settled sky composes each once, as ever.
    #[test]
    fn a_probe_composed_while_the_cube_turned_is_composed_again_once_it_has() {
        let boxes: Vec<ProbeBox> = (0..8)
            .map(|i| {
                let x = 4.0 * i as f32;
                probe(Vec3::new(x, 1.0, 0.0), Vec3::new(x - 2.0, 0.0, -2.0), Vec3::new(x + 2.0, 3.0, 2.0))
            })
            .collect();
        let eye = Some(Vec3::new(-1.0, 1.0, 0.0));
        // Per way to show it and the frames the cube still turns: the probes composed, in all.
        for frozen in [false, true] {
            for (turning, composed) in [(0, 8), (1, 8 + 4), (2, 8 + 8), (6, 8 + 8)] {
                let mut schedule = ComposeSchedule::spread(8, frozen, 4);
                let mut frames = Vec::new();
                for frame in 0..40 {
                    schedule.follow_cube(frame < turning);
                    frames.push(schedule.frame(keys(0, 1, 0.3), Vec3::ONE, 1, false, eye, &boxes));
                }
                let case = format!("frozen {frozen}, {turning} frames turning: {frames:?}");
                assert_eq!(&frames[..2], [0b1111, 0b1111_0000], "{case}: made as fast as ever");
                assert_eq!(frames.iter().map(|bits| bits.count_ones()).sum::<u32>(), composed, "{case}");
                assert!(frames[2..].iter().all(|bits| bits.count_ones() <= 1), "{case}: one a frame after");
                assert!(frames[2..turning.max(2)].iter().all(|&bits| bits == 0), "{case}: none too early");
                assert!(!schedule.any_due() && !schedule.turning, "{case}");
            }
        }
        // Made at once, as a capture or a stand makes it, it's the same.
        let mut schedule = ComposeSchedule::new(8, false);
        schedule.follow_cube(true);
        assert_eq!(schedule.frame(keys(0, 1, 0.3), Vec3::ONE, 1, false, eye, &boxes), 0xff);
        schedule.follow_cube(false);
        let again = (0..8).map(|_| schedule.frame(keys(0, 1, 0.3), Vec3::ONE, 1, false, eye, &boxes));
        assert_eq!(again.fold(0, |all, bits| all | bits), 0xff);
    }

    #[test]
    fn settled_probes_follow_a_new_gradient_and_a_slow_ambient_fade() {
        let boxes = [probe(Vec3::ZERO, Vec3::splat(-1.0), Vec3::ONE)];
        let keys = keys(0, 1, 0.3);
        for frozen in [false, true] {
            let mut schedule = ComposeSchedule::new(1, frozen);
            assert_eq!(schedule.frame(keys, Vec3::ONE, 6, true, None, &boxes), 1);
            schedule.follow_cube(true);
            assert_eq!(schedule.frame(keys, Vec3::ONE, 1, false, None, &boxes), 0);
            schedule.follow_cube(false);
            assert_eq!(schedule.frame(keys, Vec3::ONE, 1, false, None, &boxes), 1);
            let mut updates = 0;
            for step in 1..=14 {
                let sky = Vec3::splat(1.0 + 0.01 * step as f32);
                updates += schedule.frame(keys, sky, 0, true, None, &boxes);
            }
            assert_eq!(updates > 0, !frozen);
            let sky = Vec3::splat(1.0 + 0.01 * 14.0);
            assert_eq!(schedule.frame(keys, sky, 0, true, None, &boxes), u64::from(!frozen));
            assert_eq!(schedule.frame(keys, sky, 0, true, None, &boxes), 0);
        }
    }

    #[test]
    fn mobile_low_composes_once_from_the_nearest_key() {
        let boxes = [probe(Vec3::ZERO, Vec3::splat(-1.0), Vec3::ONE)];
        let mut schedule = ComposeSchedule::new(1, true);
        assert_eq!(schedule.frame(keys(0, 1, 0.3), Vec3::ONE, 6, true, None, &boxes), 1);
        for frame in 0..10 {
            assert_eq!(
                schedule.frame(keys(0, 1, 0.3 + 0.01 * frame as f32), Vec3::ONE, 1, false, None, &boxes),
                0
            );
        }
        assert_eq!(composed_keys(keys(4, 5, 0.3), true), ProbeKeys::single(4));
        assert_eq!(composed_keys(keys(4, 5, 0.7), true), ProbeKeys::single(5));
        assert_eq!(composed_keys(keys(4, 5, 0.7), false), keys(4, 5, 0.7));
        assert_eq!(composed_keys(ProbeKeys::default(), false), ProbeKeys::single(0), "none given: the first");
    }

    /// The weather's share of the baked scene (M6 Z3): handed to the composition as it is, and on Mobile-Low in
    /// sixteenths, so a lid closing a little a frame composes it again at each step it crosses, and never between.
    #[test]
    fn a_lids_share_reaches_the_composition_and_mobile_low_takes_it_in_steps() {
        let lidded = |share: f32| ProbeKeys { share, ..keys(4, 5, 0.3) };
        assert_eq!(composed_keys(lidded(0.17), false).share, 0.17);
        assert_eq!(composed_keys(lidded(0.17), true), ProbeKeys { share: 0.1875, ..ProbeKeys::single(4) });
        assert_eq!(composed_keys(lidded(1.0), true).share, 1.0, "a clear sky's to the bit");
        assert_eq!(
            composed_keys(ProbeKeys { share: 0.5, ..ProbeKeys::default() }, false).share,
            1.0,
            "none given"
        );

        let boxes = [probe(Vec3::ZERO, Vec3::splat(-1.0), Vec3::ONE)];
        let mut schedule = ComposeSchedule::new(1, true);
        let frozen = |share: f32| composed_keys(lidded(share), true);
        assert_eq!(schedule.frame(frozen(1.0), Vec3::ONE, 6, true, None, &boxes), 1);
        let mut composed = 0;
        for frame in 1..=100 {
            composed += schedule
                .frame(frozen(1.0 - 0.005 * frame as f32), Vec3::ONE, 1, false, None, &boxes)
                .count_ones();
        }
        assert_eq!(composed, 8, "from 1 down to a half, every sixteenth crossed");
    }

    #[test]
    fn composed_cubes_end_at_eight_texels() {
        assert_eq!(composed_size(128, 128), 128);
        assert_eq!(composed_size(64, 128), 64, "a phone's cook on a desktop tier");
        assert_eq!(composed_size(64, 32), 32, "Mobile-Low");
        assert_eq!(
            (composed_mips(128), composed_mips(64), composed_mips(32), composed_mips(8)),
            (5, 4, 3, 1)
        );
        // The numbers the spec gives: 1,023, 255 and 63 KiB a probe.
        assert_eq!(composed_bytes(1, 128), 1_047_552);
        assert_eq!(composed_bytes(1, 64), 261_120);
        assert_eq!(composed_bytes(1, 32), 64_512);
    }
}
