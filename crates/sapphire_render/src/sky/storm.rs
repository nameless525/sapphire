//! The storm's sky (M6 Y4; the [`sky`](super) module's layer 7): what the storm deck and its cells draw from,
//! folded into the sky's uniforms, the noise the deck is painted from and the deck's drift.
//!
//! - **The noise** ([`noise`]): one tiling texture of [`NOISE_SIZE`]² RGBA8 with its levels, made on the CPU
//!   once a process from integer hashing and IEEE arithmetic, so every backend draws the same deck. R is the
//!   deck's body (value noise of four octaves, its contrast stretched so a deck has cores and gaps), G its
//!   detail (finer octaves, read a second time on a tier that takes it), B the cells' billows. It is bound in
//!   the sky's group 2 from the first time a storm is declared or drawn; before, a grey texel stands in, which
//!   no variant without the storm reads. 87 KiB with its levels.
//! - **The drift** ([`DeckDrift`]): the deck moves with the wind ([`StormSky::drift`]), accumulated
//!   frame by frame in `f64` tiles, so a change of the wind's strength through a transition never jumps it.
//!   A step longer than [`MAX_DRIFT_STEP`] (a load, a clock set) moves it nothing.

use std::sync::LazyLock;

use bytemuck::Zeroable;
use glam::Vec2;
use sapphire_rhi::{GpuContext, wgpu};
use wgpu::util::DeviceExt;

use super::SkyUniforms;
use crate::StormSky;

/// Maximum base height of a storm tower before the shader lifts its billowed crown.
pub(crate) const MAX_CELL_HEIGHT: f32 = 0.2;
/// Texels along each edge of the noise's largest level.
pub(crate) const NOISE_SIZE: u32 = 128;
/// Noise tiles a metre of the deck's plane: one tile is 2.4 km of deck, its body's coarsest shapes 600 m.
pub(crate) const TILES_PER_METRE: f32 = 1.0 / 2_400.0;
/// The tiles after which the deck's drift wraps: the fewest that hold a whole number of its detail's repeats too, which
/// `sky.wgsl` reads `DECK_DETAIL` (3.7) times finer, so neither its body nor its detail jumps there.
pub(crate) const DRIFT_WRAP: f64 = 10.0;
/// The longest the frame's clock may step and still drift the deck, in seconds.
pub(crate) const MAX_DRIFT_STEP: f64 = 1.0;
/// The deck's base is held within these, in metres, as the weather document holds it.
const BASE: (f32, f32) = (100.0, 5_000.0);
/// The deck's body's seed and its contrast's stretch (the noise's R), which the cloud shadows read too
/// (M6 V12, `shadows::clouds`).
pub(crate) const BODY_SEED: u32 = 0x5EED_0001;
pub(crate) const BODY_STRETCH: f32 = 2.2;

/// The noise's levels, largest first, each RGBA8 rows (see the [module docs](self)). Made once a process.
pub(crate) fn noise() -> &'static [Vec<u8>] {
    static NOISE: LazyLock<Vec<Vec<u8>>> = LazyLock::new(make_noise);
    &NOISE
}

fn make_noise() -> Vec<Vec<u8>> {
    let size = NOISE_SIZE as usize;
    let mut top = vec![0u8; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let at = ((x as f32 + 0.5) / size as f32, (y as f32 + 0.5) / size as f32);
            let body = stretch(fbm(at, 4, 4, BODY_SEED), BODY_STRETCH);
            let detail = stretch(fbm(at, 16, 3, 0x5EED_0002), 1.8);
            let billows = stretch(fbm(at, 8, 3, 0x5EED_0003), 1.6);
            let texel = &mut top[(y * size + x) * 4..][..4];
            texel.copy_from_slice(&[unorm(body), unorm(detail), unorm(billows), 255]);
        }
    }
    let mut levels = vec![top];
    let mut edge = size;
    while edge > 1 {
        let half = edge / 2;
        let above = levels.last().expect("the top level");
        let mut level = vec![0u8; half * half * 4];
        for y in 0..half {
            for x in 0..half {
                for channel in 0..4 {
                    let at = |dx: usize, dy: usize| {
                        u32::from(above[((2 * y + dy) * edge + 2 * x + dx) * 4 + channel])
                    };
                    let sum = at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1);
                    level[(y * half + x) * 4 + channel] = ((sum + 2) / 4) as u8;
                }
            }
        }
        levels.push(level);
        edge = half;
    }
    levels
}

/// Value noise of `octaves` octaves at `at` (0 to 1 across the tile), the first `period` cells across it, each
/// next twice as fine at half the weight: tiling, 0 to 1.
fn fbm(at: (f32, f32), period: u32, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut weight, mut total) = (0.0, 1.0, 0.0);
    for octave in 0..octaves {
        sum += value_noise(at, period << octave, seed.wrapping_add(octave)) * weight;
        total += weight;
        weight *= 0.5;
    }
    sum / total
}

/// Smoothly interpolated hashed values on a lattice of `period` cells across the tile, wrapping.
pub(crate) fn value_noise((x, y): (f32, f32), period: u32, seed: u32) -> f32 {
    let (fx, fy) = (x * period as f32, y * period as f32);
    let (cx, cy) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - cx, fy - cy);
    let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let (cx, cy) = (cx as u32, cy as u32);
    let corner = |dx: u32, dy: u32| {
        (hash((cx + dx) % period, (cy + dy) % period, seed) >> 8) as f32 / (1u32 << 24) as f32
    };
    let bottom = corner(0, 0) + (corner(1, 0) - corner(0, 0)) * sx;
    let top = corner(0, 1) + (corner(1, 1) - corner(0, 1)) * sx;
    bottom + (top - bottom) * sy
}

/// A well-mixed 32-bit hash of a lattice point and a seed.
pub(crate) fn hash(x: u32, y: u32, seed: u32) -> u32 {
    let mut h = x.wrapping_mul(0x8DA6_B343) ^ y.wrapping_mul(0xD816_3841) ^ seed.wrapping_mul(0xCB1A_B31F);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^ (h >> 15)
}

/// `value`'s contrast about a half stretched `by` times, within 0 to 1.
fn stretch(value: f32, by: f32) -> f32 {
    ((value - 0.5) * by + 0.5).clamp(0.0, 1.0)
}

fn unorm(value: f32) -> u8 {
    (value * 255.0 + 0.5) as u8
}

/// What the sky's group 2 binds for the storm (see the [module docs](self)).
#[derive(Debug)]
pub(crate) struct StormBinding {
    /// The noise, or the grey texel standing in for it.
    view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    queue: wgpu::Queue,
    made: bool,
}

/// The deck's drift (see the [module docs](self)).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct DeckDrift {
    /// So far, in tiles (0 to [`DRIFT_WRAP`]), and the clock it was last moved at.
    drift: [f64; 2],
    clock: Option<f64>,
}

impl StormBinding {
    /// The grey texel standing in for the noise, and the noise's sampler.
    pub(crate) fn new(gpu: &GpuContext) -> Self {
        let device = gpu.device();
        let view = texture(device, gpu.queue(), 1, &[128, 128, 128, 255]);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("storm noise"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        Self { view, sampler, queue: gpu.queue().clone(), made: false }
    }

    /// Whether the noise is made and bound.
    pub(crate) fn made(&self) -> bool {
        self.made
    }

    /// Makes the noise's texture, for [`Self::bind_group`] to bind from now on.
    pub(crate) fn make(&mut self, device: &wgpu::Device) {
        let levels = noise();
        self.view = texture(device, &self.queue, levels.len() as u32, &levels.concat());
        self.made = true;
    }

    /// The sky's group 2: `uniforms`, the noise (or its stand-in) and its sampler, by `layout`.
    pub(crate) fn bind_group(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniforms: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sky"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: super::UNIFORMS_BINDING,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: super::STORM_NOISE_BINDING,
                    resource: wgpu::BindingResource::TextureView(&self.view),
                },
                wgpu::BindGroupEntry {
                    binding: super::STORM_SAMPLER_BINDING,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }
}

impl DeckDrift {
    /// The deck's drift at `seconds` on the frame's clock, moving at `velocity` (metres a second over the
    /// ground) since the last frame while `on`: in tiles, 0 to [`DRIFT_WRAP`], the noise read that far upwind.
    pub(crate) fn advance(&mut self, seconds: f64, velocity: Vec2, on: bool) -> [f32; 2] {
        let last = self.clock.replace(seconds);
        if let Some(step) = last.map(|last| seconds - last)
            && on
            && step > 0.0
            && step <= MAX_DRIFT_STEP
            && velocity.is_finite()
        {
            let metres = f64::from(TILES_PER_METRE) * step;
            for (drift, speed) in self.drift.iter_mut().zip(velocity.to_array()) {
                *drift = (*drift - f64::from(speed) * metres).rem_euclid(DRIFT_WRAP);
            }
        }
        self.drift.map(|drift| drift as f32)
    }
}

/// A 2D RGBA8 texture `size` texels a side with `levels` levels holding `texels` (every level's, largest first),
/// sampled through the returned view.
fn texture(device: &wgpu::Device, queue: &wgpu::Queue, levels: u32, texels: &[u8]) -> wgpu::TextureView {
    let size = 1 << (levels - 1);
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("storm noise"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        texels,
    );
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// The deck's `base` made safe, in metres: held within what the weather document holds.
pub(crate) fn deck_base(base: f32) -> f32 {
    if base.is_finite() { base.clamp(BASE.0, BASE.1) } else { BASE.0 }
}

/// How far over a camera `height` metres up the sky paints a deck whose `base` is over the world's origin (M6
/// V12 r2, where its cloud shadows cast it): at least the document's least base, so a camera at or over the
/// deck still sees it overhead.
pub(crate) fn over_camera(base: f32, height: f32) -> f32 {
    let over = deck_base(base) - height;
    if over.is_finite() { over.max(BASE.0) } else { BASE.0 }
}

/// The storm's part of the sky's uniforms for `storm`, every other field zero: none without a cover, and every
/// value made safe for the shader to branch on. The same on every tier: how many cells a tier draws and whether
/// its deck takes its detail are `SKY_STORM_CELLS` and `SKY_STORM_DETAIL` (M6 Z3, pillar 15).
pub(crate) fn uniforms(storm: &StormSky) -> SkyUniforms {
    let mut uniforms = SkyUniforms::zeroed();
    let deck = storm.deck;
    let cover = if deck.cover.is_finite() { deck.cover.clamp(0.0, 1.0) } else { 0.0 };
    if cover <= 0.0 {
        return uniforms;
    }
    let base = deck_base(deck.base);
    let darkness = if deck.darkness.is_finite() { deck.darkness.clamp(0.0, 1.0) } else { 0.0 };
    uniforms.storm = [cover, darkness, base, 0.0];
    uniforms.storm_drift = [0.0, 0.0, TILES_PER_METRE, 0.0];
    let toward = storm.flash_toward.normalize_or_zero();
    if storm.flash.is_finite() && storm.flash > 0.0 && toward != glam::Vec3::ZERO {
        uniforms.storm_flash = toward.extend(storm.flash).to_array();
    }
    for (slot, cell) in uniforms.storm_cells.iter_mut().zip(&storm.cells) {
        let values = [cell.azimuth, cell.half_width, cell.height, cell.glow];
        if values.iter().all(|value| value.is_finite()) && cell.height > 0.0 && cell.half_width > 0.0 {
            *slot = [
                cell.azimuth.rem_euclid(std::f32::consts::TAU),
                cell.half_width.min(0.5),
                cell.height.min(MAX_CELL_HEIGHT),
                cell.glow.clamp(0.0, 4.0),
            ];
        }
    }
    uniforms
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{StormCell, StormDeck};

    /// The noise tiles, spans its range, and its levels are its box filter down to one texel.
    #[test]
    fn the_noise_tiles_and_fills_its_range() {
        let levels = noise();
        assert_eq!(levels.len(), 8, "128 down to 1");
        assert_eq!(levels[0].len(), (NOISE_SIZE * NOISE_SIZE * 4) as usize);
        assert_eq!(levels.last().expect("1×1").len(), 4);
        let size = NOISE_SIZE as usize;
        let texel = |x: usize, y: usize, channel: usize| i32::from(levels[0][(y * size + x) * 4 + channel]);
        for channel in 0..3 {
            let (low, high) = (0..size * size).fold((255, 0), |(low, high), index| {
                let value = texel(index % size, index / size, channel);
                (low.min(value), high.max(value))
            });
            assert!(low < 40 && high > 215, "channel {channel}: {low}..{high}");
            // Across the wrap, neighbours differ no more than neighbours inside.
            let inside = (0..size).map(|y| (texel(1, y, channel) - texel(0, y, channel)).abs()).max();
            let across = (0..size).map(|y| (texel(0, y, channel) - texel(size - 1, y, channel)).abs()).max();
            assert!(across <= inside.map(|inside| inside * 2 + 4), "channel {channel} tiles");
        }
        assert_eq!(make_noise(), levels, "the same every time");
    }

    /// No cover, no storm; values the shader branches on are made safe. The tier's cells and detail are the
    /// pipeline's constants (M6 Z3, pillar 15): the uniforms carry every cell and no tier.
    #[test]
    fn the_storms_uniforms_are_safe_and_carry_no_tier() {
        let calm = uniforms(&StormSky::default());
        assert_eq!((calm.storm, calm.storm_drift, calm.storm_cells), ([0.0; 4], [0.0; 4], [[0.0; 4]; 4]));
        let cell = StormCell { azimuth: 7.0, half_width: 0.05, height: 0.1, glow: 0.3 };
        let storm = StormSky {
            deck: StormDeck { cover: 2.0, base: 50.0, darkness: f32::NAN, drift: 1.0 },
            flash: 0.5,
            flash_toward: glam::Vec3::new(0.0, 2.0, 0.0),
            cells: [cell, StormCell { height: f32::NAN, ..cell }, StormCell::default(), cell],
            ..StormSky::default()
        };
        let drawn = uniforms(&storm);
        assert_eq!(drawn.storm, [1.0, 0.0, 100.0, 0.0], "cover clamped, base held, NaN darkness none");
        assert_eq!(drawn.storm_drift[2..], [TILES_PER_METRE, 0.0]);
        assert_eq!(drawn.storm_flash, [0.0, 1.0, 0.0, 0.5]);
        assert!((drawn.storm_cells[0][0] - (7.0 - std::f32::consts::TAU)).abs() < 1e-6);
        assert_eq!(drawn.storm_cells[1], [0.0; 4], "a cell that isn't finite stands nowhere");
        assert!(drawn.storm_cells[3][2] > 0.0, "every cell packed, whatever the tier draws");
    }

    /// The drift moves upwind by the wind's metres in tiles, holds across a long step and while off, and
    /// wraps.
    #[test]
    fn the_deck_drifts_with_the_wind_by_steps() {
        let mut binding = DeckDrift::default();
        let wind = Vec2::new(12.0, 0.0);
        assert_eq!(binding.advance(10.0, wind, true), [0.0, 0.0], "the first frame has no step");
        let moved = binding.advance(10.5, wind, true);
        assert!((f64::from(moved[0]) - (DRIFT_WRAP - 6.0 / 2_400.0)).abs() < 1e-6, "{moved:?}");
        assert_eq!(binding.advance(20.0, wind, true), moved, "a leap moves nothing");
        assert_eq!(binding.advance(20.5, wind, false), moved, "no deck, no drift");
        let mut last = moved[0];
        for step in 1..=400 {
            let now = binding.advance(20.5 + f64::from(step), wind, true)[0];
            assert!((0.0..DRIFT_WRAP as f32).contains(&now));
            let change = (last - now).rem_euclid(1.0);
            assert!((change - 12.0 / 2_400.0).abs() < 1e-5, "{change}");
            last = now;
        }
    }

    /// The deck reads its noise twice, its detail `DECK_DETAIL` times finer (`sky.wgsl`'s `storm_deck`): both move on
    /// by a step's metres every step the wind drifts the deck and the camera walks, where the drift wraps too.
    #[test]
    fn neither_the_decks_body_nor_its_detail_jumps_where_its_drift_wraps() {
        let sky = crate::shaders::ShaderFile::Sky.compiled_in();
        let line =
            sky.lines().find(|line| line.starts_with("const DECK_DETAIL:")).expect("the detail's scale");
        let detail = line.split_once('=').expect("a value").1.trim().trim_end_matches(';');
        let detail: f32 = detail.parse().expect("a number");
        let wind = Vec2::new(12.0, -7.0);
        let mut binding = DeckDrift::default();
        let mut at = |step: u16| {
            let camera = glam::Vec3::new(f32::from(step) - 50.0, 0.0, 50.0 - f32::from(step));
            crate::sky::anchored(binding.advance(f64::from(step), wind, true), camera)
        };
        let mut last = at(0);
        // Over twenty tiles of wind and a walk through the world's origin.
        for step in 1..=5_000 {
            let now = at(step);
            for (last, now) in last.into_iter().zip(now) {
                for scale in [1.0, detail] {
                    let moved = (now - last) * scale;
                    // The noise repeats every tile.
                    let moved = (moved - moved.round()).abs();
                    assert!(
                        moved < 0.03,
                        "step {step}: {last} to {now} moves the read at {scale} by {moved}"
                    );
                }
            }
            last = now;
        }
    }
}
