//! Trenches in deep snow (M6 V8b; spec §5.12 "Snow, sand and ice", m6-plan §3 "Snow, sand and ice"): deep snow's press
//! ([`snow_press`](crate::snow_press), M6 V8a) read where the weather's snow lies, so a body moving through it leaves
//! a trench with its surface lowered, a side the key light reaches, a side it doesn't, and a rim pushed up.
//!
//! # The buffer
//!
//! No mesh family has a texture slot left in its fragment stage, so the press is read as a storage buffer
//! (`TrenchBuffer`) at `FRAME_BINDING` of the world's frame group: where the square lies and the bounds of what is
//! pressed in it (`TrenchHeader`), then the press's texels, two a word, and the heights they were pressed at. The
//! press lives there: `SnowPress`'s refill takes the texels in place (M6 V8c), so a frame that changes nothing writes
//! nothing, and a frame lost never ran its refill. A mebibyte on the desktops and a quarter on Mobile-High, the
//! press's bytes; where there is no press (a zone with no cover, Mobile-Low, `--snow-press off`) the group binds a
//! stand-in whose square holds no texels, which reads as untouched snow. After the texels it holds the cover patches'
//! lattice window (M6 V5e, [`cover_surfaces::lattice`](crate::cover_surfaces::lattice), a quarter of a mebibyte) where
//! the zone may lay a cover and the tier reads it, with the press or alone; its place is in the header
//! (`TrenchHeader::lattice`).
//!
//! # What draws
//!
//! `shaders/trench.wgsl`, in the environment's and terrain's cover pipelines of a tier with a press
//! ([`SnowPressSettings::trench_constant`](crate::SnowPressSettings)) and in the footprints' stamps:
//!
//! - **The press and its slope** at a point of a surface ([`press_at`] is the twin), by a 3 × 3 quadratic B-spline of
//!   the texels, those pressed on another surface over or under it left out
//!   ([`same_surface`]), faded to nothing over the square's last [`FADE`] metres.
//!   Where nothing is pressed it is exactly 0 and the cover draws as it did before trenches; past the bounds of what
//!   is pressed ([`TrenchMarks::bounds`]) it is 0 with no texel read, so snow no body has crossed pays the header
//!   alone.
//! - **The surface** ([`lift`]): down by the press times the snow's depth ([`DEPTH`] under the weather's whole snow, by
//!   the frame's share and the cover's patches, so a trench thins out where the snow does), but for a rim where the
//!   press is light. Its slope bends the normal the surface is lit by: the light draws the trench, nothing is painted.
//! - **The floor:** pressed snow, a little darker and cooler, without glints, worn through to the ground where the
//!   snow is thin, and in snow's own cool shade: it loses most of the key light and some of the sky's, as the snow in
//!   a cast shadow does, so the furrow reads at noon too, when no wall turns from the sun.
//! - **The relief:** the sight carried down into the trench over a few more reads, so it hides its near wall.
//! - **Prints in a trench** (M6 V7) take the darker of their shade and the floor's, never both.
//!
//! # What it can't do
//!
//! The press is a map from above that holds one surface's press a place, so a body crossing a snowed bridge takes the
//! trench under it, and one passing under takes the bridge's. Nothing moves a vertex, so a trench has no silhouette,
//! and what stands in it stands on the ground the simulation has, at the untouched snow's surface. Snow painted into a
//! terrain's layers isn't the cover's and takes none. The depth, the prepass's normals and ambient occlusion are the
//! untouched ground's.
//!
//! # Counters (R9)
//!
//! In [`SnowPressStats`](crate::SnowPressStats): the square metres of ground with a trench in them that the main view
//! looks at ([`TrenchMarks`]), counted on the CPU from the bodies that pressed them: what says a walk had trenches to
//! draw.

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3, Vec3Swizzles};
use sapphire_math::Frustum;
use sapphire_rhi::wgpu;

use crate::cover_surfaces::lattice::{LatticeWindow, WINDOW_CELLS};
use crate::grass_trail::GrassTrailSettings;
use crate::snow_press::{PRESS_UNITS, PressTexel, PressUniforms, press_height, same_surface};

/// Group 0's binding of the press in the world's frame group (`trench.wgsl`'s `snow_trench`).
pub(crate) const FRAME_BINDING: u32 = 26;
/// The shaders' trenches constant: the most reads of the press a pixel takes, 0 where the tier has no press.
pub(crate) const CONSTANT: &str = "COVER_TRENCHES";
/// Metres inside the square's edge over which trenches fade to nothing (`trench.wgsl`'s `TRENCH_FADE`).
pub const FADE: f32 = 2.0;
/// How deep the weather's whole snow lies, in metres (`trench.wgsl`'s `TRENCH_DEPTH`).
pub const DEPTH: f32 = 0.3;
/// The press under which a trench's edge is a rim (`trench.wgsl`'s `TRENCH_RIM`).
pub const RIM: f32 = 0.3;
/// How high the rim stands, in shares of the snow's depth (`trench.wgsl`'s `TRENCH_RIM_LIFT`).
pub const RIM_LIFT: f32 = 0.1;
/// The slope a metre over which the rim comes in, so only a wall has one (`trench.wgsl`'s `TRENCH_RIM_SLOPE`).
pub const RIM_SLOPE: f32 = 0.5;
/// Bounds that hold no point: nothing pressed.
pub const NOWHERE: [f32; 4] = [1.0, 1.0, 0.0, 0.0];

/// Where the square lies (`trench.wgsl`'s `SnowTrench`, before its words).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct TrenchHeader {
    /// The square's first cell (x, z).
    origin: [i32; 2],
    /// Metres a texel.
    texel: f32,
    /// Texels a side: 0 for no press.
    texels: u32,
    /// Where anything is pressed, world (min x, min z, max x, max z): [`TrenchMarks::bounds`].
    bounds: [f32; 4],
    /// The cover patches' window (M6 V5e, `LatticeWindow::header`): its first cell (x, z), cells a side (0 for none)
    /// and the word of the texels' words its slots start at.
    lattice: [i32; 4],
    /// To the texels' offset (`snow_press.wgsl`'s `PRESS_HEADER_WORDS`).
    unused: [u32; 116],
}

/// Where the texels start: the alignment D3D12 copied a texture to a buffer at, when the press was a texture (until
/// M6 V8c).
const TEXELS_OFFSET: u64 = size_of::<TrenchHeader>() as u64;
const _: () = assert!(TEXELS_OFFSET == 512);
/// The least a binding holds: the header and the first words, to the block's alignment.
pub(crate) const MIN_BYTES: u64 = TEXELS_OFFSET + 16;

impl TrenchHeader {
    pub(crate) fn of(uniforms: &PressUniforms, bounds: [f32; 4], lattice: [i32; 4]) -> Self {
        Self {
            origin: [uniforms.origin[0], uniforms.origin[1]],
            texel: uniforms.grid[0],
            texels: uniforms.counts[0],
            bounds,
            lattice,
            unused: [0; 116],
        }
    }
}

/// The press as its refill leaves it and the cover's pipelines read it: the header and the texels, then the cover
/// patches' window where it holds one (M6 V5e).
pub(crate) struct TrenchBuffer {
    buffer: wgpu::Buffer,
    texels: u32,
}

impl TrenchBuffer {
    /// A buffer for `texels` a side, at rest, with room for the cover patches' window after them where `lattice`: no
    /// press's stand-in for 0 texels and no window.
    pub(crate) fn new(device: &wgpu::Device, texels: u32, lattice: bool) -> Self {
        // A new buffer holds zeros: a square of no texels and no window until its header is written.
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("snow trenches"),
            size: MIN_BYTES.max(Self::bytes(texels, lattice)),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        Self { buffer, texels }
    }

    /// The bytes of a press of `texels` a side and the cover patches' window where `lattice`: 0 for neither.
    pub(crate) fn bytes(texels: u32, lattice: bool) -> u64 {
        if texels == 0 && !lattice {
            return 0;
        }
        let window = if lattice { LatticeWindow::bytes() } else { 0 };
        TEXELS_OFFSET + Self::texel_bytes(texels) + window
    }

    /// The word of the texels' words the window's slots start at, after a press of `texels` a side and its heights.
    pub(crate) fn lattice_word(texels: u32) -> u32 {
        texels * texels
    }

    /// Writes the window's slot rows `rows` from `window`'s words, after the press's texels and heights.
    pub(crate) fn write_lattice(
        &self,
        queue: &wgpu::Queue,
        rows: std::ops::Range<u32>,
        window: &LatticeWindow,
    ) {
        let row_words = (WINDOW_CELLS * 4) as usize;
        let words = &window.words()[rows.start as usize * row_words..rows.end as usize * row_words];
        let offset =
            TEXELS_OFFSET + Self::texel_bytes(self.texels) + u64::from(rows.start) * row_words as u64 * 4;
        queue.write_buffer(&self.buffer, offset, bytemuck::cast_slice(words));
    }

    /// The texels' bytes, two each, and as many of their heights after them.
    fn texel_bytes(texels: u32) -> u64 {
        4 * u64::from(texels) * u64::from(texels)
    }

    /// What group 0 binds.
    pub(crate) fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    /// Writes where the square and the window lie.
    pub(crate) fn place(
        &self,
        queue: &wgpu::Queue,
        uniforms: &PressUniforms,
        bounds: [f32; 4],
        lattice: [i32; 4],
    ) {
        queue.write_buffer(&self.buffer, 0, bytemuck::bytes_of(&TrenchHeader::of(uniforms, bounds, lattice)));
    }

    /// The texels as the work submitted left them, row by row. For tests.
    pub(crate) fn read(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<PressTexel> {
        let size = Self::texel_bytes(self.texels);
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("snow trenches read back"),
            size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_buffer_to_buffer(&self.buffer, TEXELS_OFFSET, &read, 0, size);
        queue.submit([encoder.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |result| result.expect("the read back maps"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("the read back completes");
        let bytes = read.slice(..).get_mapped_range().expect("the read back is mapped");
        let values = bytes.as_chunks::<2>().0;
        let (units, heights) = values.split_at(values.len() / 2);
        let held = |(units, height): (&[u8; 2], &[u8; 2])| PressTexel {
            units: u16::from_le_bytes(*units),
            height: u16::from_le_bytes(*height),
        };
        units.iter().zip(heights).map(held).collect()
    }
}

/// The press at `position` of a surface, 0 to 1, and its slope a metre, over a square of `texels` laid as `uniforms`
/// say, pressed only inside `bounds`: `trench.wgsl`'s `trench_press` on the CPU.
pub fn press_at(
    texels: &[PressTexel],
    uniforms: &PressUniforms,
    bounds: [f32; 4],
    position: Vec3,
) -> (f32, Vec2) {
    let (ground, height) = (position.xz(), press_height(position.y));
    let (side, size) = (uniforms.counts[0], uniforms.grid[0]);
    let outside =
        ground.x < bounds[0] || ground.y < bounds[1] || ground.x > bounds[2] || ground.y > bounds[3];
    let square = (side as usize).checked_mul(side as usize);
    if side == 0 || outside || square.is_none_or(|area| area > texels.len()) {
        return (0.0, Vec2::ZERO);
    }
    let at = ground / size;
    let inside = at - Vec2::new(uniforms.origin[0] as f32, uniforms.origin[1] as f32);
    let edge = inside.min_element().min(side as f32 - inside.max_element());
    let fade = ((edge - 2.0) * size / FADE).clamp(0.0, 1.0);
    if fade <= 0.0 {
        return (0.0, Vec2::ZERO);
    }
    let cell = at.floor();
    let t = at - cell - 0.5;
    let weights = |t: f32| [0.5 * (0.5 - t) * (0.5 - t), 0.75 - t * t, 0.5 * (0.5 + t) * (0.5 + t)];
    let slopes = |t: f32| [t - 0.5, -2.0 * t, t + 0.5];
    let (across, along) = (weights(t.x), weights(t.y));
    let (across_slope, along_slope) = (slopes(t.x), slopes(t.y));
    let wrap = side as i32 - 1;
    let (mut press, mut slope) = (0.0, Vec2::ZERO);
    for row in 0..3 {
        for column in 0..3 {
            let x = (cell.x as i32 - 1 + column as i32) & wrap;
            let z = (cell.y as i32 - 1 + row as i32) & wrap;
            let texel = texels[z as usize * side as usize + x as usize];
            if !same_surface(texel.height, height) {
                continue;
            }
            let held = f32::from(texel.units) / f32::from(PRESS_UNITS);
            press += held * across[column] * along[row];
            slope += held * Vec2::new(across_slope[column] * along[row], across[column] * along_slope[row]);
        }
    }
    (fade * press, fade * slope / size)
}

/// The snow's surface over the untouched snow's at `press`, in shares of the snow's depth, and how that changes with
/// the press, where the press's slope is `slope` a metre (the rim stands only on a wall): `trench.wgsl`'s
/// `trench_lift` on the CPU.
pub fn lift(press: f32, slope: Vec2) -> (f32, f32) {
    let t = (press / RIM).clamp(0.0, 1.0);
    let gate = (slope.length() * RIM_SLOPE).clamp(0.0, 1.0);
    let side = 4.0 * t * (1.0 - t);
    let rising = 32.0 * t * (1.0 - t) * (1.0 - 2.0 * t) / RIM;
    (RIM_LIFT * side * side * gate - press, RIM_LIFT * rising * gate - 1.0)
}

/// Where bodies have pressed the square, by the metre: what a frame's trenches in view are counted from. It holds what
/// was asked of the press, not what the GPU wrote: a lost frame's marks stay, which the next frame's bodies press
/// again.
#[derive(Clone, Debug, Default)]
pub struct TrenchMarks {
    marks: Vec<Mark>,
    /// What each frame's bodies swept, by the metre they stood in, with the most units they left there: every
    /// pressed texel's centre lies in one with units left, since a texel fills as its box does. Kept past the square's
    /// faded edge, so the bounds hold whatever the square holds, and dropped once wholly past the square itself, whose
    /// move set those cells at rest.
    boxes: Vec<Swept>,
    /// The marks and boxes before the last frame, for a frame that never ran ([`Self::frame_lost`]).
    before: (Vec<Mark>, Vec<Swept>),
    /// Whether the last frame taken is not yet known to have run or been lost: only such a frame can be lost. A held
    /// frame prepares no press, so its loss leaves the frame before it, which ran, as it was.
    pending: bool,
}

/// Ground a body swept over in a metre's frames: (min x, min z, max x, max z), the metre and the units left.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Swept {
    rect: [f32; 4],
    metre: [i32; 2],
    units: u32,
}

/// A square metre a body pressed: its least corner's metre, the height the body stood at and the units left there.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Mark {
    metre: [i32; 2],
    height: f32,
    units: u32,
}

impl TrenchMarks {
    /// Takes a frame's press: what `uniforms` say its bodies press, its fill and where its square lies now.
    pub(crate) fn frame(&mut self, uniforms: &PressUniforms, grid: &GrassTrailSettings) {
        self.before.0.clone_from(&self.marks);
        self.before.1.clone_from(&self.boxes);
        self.pending = true;
        if uniforms.counts[2] != 0 {
            self.marks.clear();
            self.boxes.clear();
        }
        let fill = uniforms.fill[0];
        // The square, out by the spline's reach: a box wholly past it lies on cells the square's move set at rest.
        let size = uniforms.grid[0];
        let margin = 2.0 * size;
        let square = [
            uniforms.origin[0] as f32 * size - margin,
            uniforms.origin[1] as f32 * size - margin,
            (uniforms.origin[0] as f32 + uniforms.counts[0] as f32) * size + margin,
            (uniforms.origin[1] as f32 + uniforms.counts[0] as f32) * size + margin,
        ];
        self.boxes.retain_mut(|swept| {
            swept.units = swept.units.saturating_sub(fill);
            let overlaps = swept.rect[0] <= square[2]
                && swept.rect[1] <= square[3]
                && swept.rect[2] >= square[0]
                && swept.rect[3] >= square[1];
            swept.units > 0 && overlaps
        });
        for body in &uniforms.bodies[..uniforms.counts[1] as usize] {
            // As `snow_press.wgsl`'s `press_body`: from where it stood, out to 1.1 radii; a unit over, for rounding.
            let units = (body.motion[2] * f32::from(PRESS_UNITS)).ceil() as u32 + 1;
            if body.motion[2] <= 0.0 {
                continue;
            }
            let reach = 1.1 * body.base[3];
            let (now, was) = (
                [body.base[0], body.base[2]],
                [
                    body.base[0] - body.motion[0] * uniforms.grid[1],
                    body.base[2] - body.motion[1] * uniforms.grid[1],
                ],
            );
            let rect = [
                now[0].min(was[0]) - reach,
                now[1].min(was[1]) - reach,
                now[0].max(was[0]) + reach,
                now[1].max(was[1]) + reach,
            ];
            let metre = [now[0].floor() as i32, now[1].floor() as i32];
            match self.boxes.iter_mut().find(|swept| swept.metre == metre) {
                Some(swept) => {
                    swept.rect = [
                        swept.rect[0].min(rect[0]),
                        swept.rect[1].min(rect[1]),
                        swept.rect[2].max(rect[2]),
                        swept.rect[3].max(rect[3]),
                    ];
                    swept.units = swept.units.max(units);
                }
                None => self.boxes.push(Swept { rect, metre, units }),
            }
        }
        // Each metre still whole inside the square's faded edge.
        let first = [uniforms.origin[0], uniforms.origin[1]].map(|cell| cell as f32 * uniforms.grid[0]);
        let last = grid.extent as f32;
        self.marks.retain_mut(|mark| {
            mark.units = mark.units.saturating_sub(fill);
            let inside = (0..2).all(|axis| {
                let from = mark.metre[axis] as f32 - first[axis];
                from >= FADE && from + 1.0 <= last - FADE
            });
            mark.units > 0 && inside
        });
        for body in &uniforms.bodies[..uniforms.counts[1] as usize] {
            let metre = [body.base[0].floor() as i32, body.base[2].floor() as i32];
            let units = (body.motion[2] * f32::from(PRESS_UNITS)) as u32;
            if units == 0 {
                continue;
            }
            match self.marks.iter_mut().find(|mark| mark.metre == metre) {
                Some(mark) => (mark.units, mark.height) = (mark.units.max(units), body.base[1]),
                None => self.marks.push(Mark { metre, height: body.base[1], units }),
            }
        }
    }

    pub(crate) fn clear(&mut self) {
        self.marks.clear();
        self.boxes.clear();
        self.pending = false;
    }

    /// The last frame taken ran: what it pressed is in the texels.
    pub(crate) fn frame_ran(&mut self) {
        self.pending = false;
    }

    /// The last frame prepared never ran: if it took a press, its press and fill never reached the texels; if it took
    /// none (a held frame), nothing changes.
    pub(crate) fn frame_lost(&mut self) {
        if std::mem::take(&mut self.pending) {
            std::mem::swap(&mut self.marks, &mut self.before.0);
            std::mem::swap(&mut self.boxes, &mut self.before.1);
        }
    }

    /// Where anything is pressed, world (min x, min z, max x, max z), past which every texel the press's spline reads
    /// is at rest: the boxes with units left, out by two texels of `texel` metres (the spline reads a texel and a
    /// half about a point). [`NOWHERE`] where nothing is.
    pub fn bounds(&self, texel: f32) -> [f32; 4] {
        let margin = 2.0 * texel;
        self.boxes.iter().fold(NOWHERE, |bounds, swept| {
            let rect = [
                swept.rect[0] - margin,
                swept.rect[1] - margin,
                swept.rect[2] + margin,
                swept.rect[3] + margin,
            ];
            if bounds[0] > bounds[2] {
                rect
            } else {
                [
                    bounds[0].min(rect[0]),
                    bounds[1].min(rect[1]),
                    bounds[2].max(rect[2]),
                    bounds[3].max(rect[3]),
                ]
            }
        })
    }

    /// How many of them `frustum` looks at.
    pub(crate) fn in_view(&self, frustum: &Frustum) -> u32 {
        let seen = |mark: &&Mark| {
            let middle = Vec3::new(mark.metre[0] as f32 + 0.5, mark.height, mark.metre[1] as f32 + 0.5);
            frustum.contains_point(middle)
        };
        self.marks.iter().filter(seen).count() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snow_press::{PressFrames, SnowPressSettings, press_texel};
    use crate::{CharacterBody, GrassTrailSettings};

    /// `snow_press.wgsl` finds the texels past the header by its own count of words (M6 V8c): the two agree.
    #[test]
    fn the_press_shader_skips_the_header_the_buffer_lays_out() {
        let words: u64 = include_str!("../shaders/snow_press.wgsl")
            .lines()
            .find_map(|line| {
                line.strip_prefix("const PRESS_HEADER_WORDS: u32 = ")?.strip_suffix("u;")?.parse().ok()
            })
            .expect("snow_press.wgsl declares PRESS_HEADER_WORDS");
        assert_eq!(words * 4, TEXELS_OFFSET);
    }

    /// A walk of 3 m east along z = 0.1, 60 frames a second, pressed on the CPU into a square of 128 texels about an
    /// eye at x = `eye`: its texels, the last frame's uniforms and the bounds of what's pressed.
    fn walked(eye: f32) -> (Vec<PressTexel>, PressUniforms, [f32; 4]) {
        let grid =
            SnowPressSettings { texels: 128, ..SnowPressSettings::OFF }.grid(&GrassTrailSettings::default());
        let mut frames = PressFrames::default();
        let mut texels = vec![PressTexel::default(); 128 * 128];
        let mut uniforms = PressUniforms::default();
        let mut marks = TrenchMarks::default();
        for step in 0..=60u32 {
            let base = Vec3::new(eye - 1.5 + 0.05 * step as f32, 0.0, 0.1);
            let body = CharacterBody::capsule(base, base + Vec3::Y * 1.4, 0.3);
            let time = 1.0 + f64::from(step) / 60.0;
            uniforms = frames.frame(&grid, time, Vec3::new(eye, 1.6, 0.0), &[body], 0.0).uniforms;
            texels = (0..128 * 128)
                .map(|i| press_texel(texels[i as usize], [i % 128, i / 128], &uniforms))
                .collect();
            marks.frame(&uniforms, &grid);
        }
        (texels, uniforms, marks.bounds(uniforms.grid[0]))
    }

    #[test]
    fn untouched_snow_is_the_identity() {
        let (_, uniforms, _) = walked(0.0);
        let rest = vec![PressTexel::default(); 128 * 128];
        let everywhere = [f32::MIN, f32::MIN, f32::MAX, f32::MAX];
        let full = vec![PressTexel { units: PRESS_UNITS, height: 0 }; rest.len()];
        assert_eq!(press_at(&full, &uniforms, everywhere, Vec3::ZERO).0, 1.0);
        assert_eq!(press_at(&full[..12], &uniforms, everywhere, Vec3::ZERO), (0.0, Vec2::ZERO));
        for at in [Vec3::ZERO, Vec3::new(3.3, 0.0, -7.1), Vec3::new(15.9, 0.0, 15.9), Vec3::splat(400.0)] {
            assert_eq!(press_at(&rest, &uniforms, everywhere, at), (0.0, Vec2::ZERO), "{at}");
        }
        assert_eq!(
            press_at(&rest, &PressUniforms::default(), NOWHERE, Vec3::ZERO),
            (0.0, Vec2::ZERO),
            "no press"
        );
        assert_eq!(lift(0.0, Vec2::ZERO).0, 0.0);
    }

    #[test]
    fn a_trench_is_lowered_with_a_rim_along_it_and_fades_at_the_squares_edge() {
        let (texels, uniforms, bounds) = walked(0.0);
        let read = |x: f32, z: f32| press_at(&texels, &uniforms, bounds, Vec3::new(x, 0.0, z));
        let at = |x: f32, z: f32| read(x, z).0;
        let floor = at(0.0, 0.1);
        assert!(floor > 0.4, "{floor}");
        assert!(lift(floor, read(0.0, 0.1).1).0 < -0.4, "lowered");
        // Crossing it, the walls stand over the bare press on either side, a rim of loose snow; its middle has none.
        for side in [-1.0, 1.0] {
            let rim = (0..60)
                .map(|i| {
                    let (press, slope) = read(0.0, 0.1 + side * 0.01 * i as f32);
                    lift(press, slope).0 + press
                })
                .fold(f32::MIN, f32::max);
            assert!(rim > 0.01, "a rim {rim} high on side {side}");
        }
        let (press, slope) = read(0.0, 0.1);
        assert!(lift(press, slope).0 + press < 1e-3, "no rim in the middle");
        // The slope is the press's own, a centimetre either way.
        let (_, slope) = press_at(&texels, &uniforms, bounds, Vec3::new(0.0, 0.0, -0.1));
        let measured = (at(0.0, -0.09) - at(0.0, -0.11)) / 0.02;
        assert!((slope.y - measured).abs() < 0.05 * measured.abs(), "{slope} against {measured}");

        // A square pressed whole: whole in the middle, half at a metre and two texels from the edge, nothing at it.
        let whole = vec![PressTexel { units: PRESS_UNITS, height: 0 }; 128 * 128];
        let everywhere = [f32::MIN, f32::MIN, f32::MAX, f32::MAX];
        let edge = |from: f32| press_at(&whole, &uniforms, everywhere, Vec3::new(16.0 - from, 0.0, 0.0)).0;
        assert_eq!((edge(16.0), edge(0.4)), (1.0, 0.0));
        assert!((edge(1.5) - 0.5).abs() < 1e-4, "{}", edge(1.5));
    }

    /// After its second review: as snowfall fills a trench back, by the same units everywhere, its surface along the
    /// centre-line never rises above the untouched snow's, from a fresh walk's press down to the last of it.
    #[test]
    fn a_filling_trench_never_stands_above_the_snow() {
        let (texels, uniforms, bounds) = walked(0.0);
        let peak = texels.iter().map(|texel| texel.units).max().expect("texels");
        assert!(f32::from(peak) / f32::from(PRESS_UNITS) > 0.45, "a fresh walk's press");
        let mut fills = 0;
        for fill in (0..u32::from(peak)).step_by(500) {
            let filled: Vec<PressTexel> = texels
                .iter()
                .map(|&texel| PressTexel {
                    units: u32::from(texel.units).saturating_sub(fill) as u16,
                    ..texel
                })
                .collect();
            for x in [-0.8, -0.3, 0.0, 0.4, 0.9] {
                let (press, slope) = press_at(&filled, &uniforms, bounds, Vec3::new(x, 0.0, 0.1));
                if press < 0.05 {
                    continue;
                }
                fills += 1;
                let height = lift(press, slope).0;
                assert!(height <= 0.0, "{height} at x = {x}, press {press}, filled by {fill} units");
            }
        }
        assert!(fills > 200, "{fills} points checked");
    }

    /// Every texel pressed, and every texel the spline reads about a pressed point, is inside the bounds; past them
    /// the press reads 0 with no texel read at all (an empty square would panic on one).
    #[test]
    fn past_the_bounds_the_press_reads_nothing() {
        for eye in [0.0, 21.3] {
            let (texels, uniforms, bounds) = walked(eye);
            assert!(
                bounds[0] < bounds[2] && bounds[2] - bounds[0] < 5.0 && bounds[3] - bounds[1] < 2.0,
                "{bounds:?}"
            );
            let everywhere = [f32::MIN, f32::MIN, f32::MAX, f32::MAX];
            let mut pressed = 0;
            for i in 0..400 {
                for j in 0..80 {
                    let ground = Vec2::new(eye - 10.0 + 0.05 * i as f32, -2.0 + 0.05 * j as f32);
                    let inside = ground.x >= bounds[0]
                        && ground.y >= bounds[1]
                        && ground.x <= bounds[2]
                        && ground.y <= bounds[3];
                    let whole = press_at(&texels, &uniforms, everywhere, Vec3::new(ground.x, 0.0, ground.y));
                    pressed += u32::from(whole.0 > 0.0);
                    assert!(inside || whole == (0.0, Vec2::ZERO), "{ground} pressed outside {bounds:?}");
                    if !inside {
                        let read = press_at(&[], &uniforms, bounds, Vec3::new(ground.x, 0.0, ground.y));
                        assert_eq!(read, (0.0, Vec2::ZERO), "{ground}");
                    }
                }
            }
            assert!(pressed > 200, "{pressed}");
        }
        // Filled back whole, the bounds are empty.
        let grid =
            SnowPressSettings { texels: 128, ..SnowPressSettings::OFF }.grid(&GrassTrailSettings::default());
        let (_, uniforms, _) = walked(0.0);
        let mut marks = TrenchMarks::default();
        marks.frame(&uniforms, &grid);
        assert!(marks.bounds(0.25)[0] < marks.bounds(0.25)[2]);
        let mut filled = uniforms;
        (filled.counts[1], filled.fill[0]) = (0, u32::from(PRESS_UNITS));
        marks.frame(&filled, &grid);
        assert_eq!(marks.bounds(0.25), NOWHERE);
        // A frame that never ran gives back the bounds before it.
        marks.frame_lost();
        assert!(marks.bounds(0.25)[0] < marks.bounds(0.25)[2]);
    }

    /// After its second review: a frame that ran keeps its box when a later frame that took no press (a held frame) is
    /// lost; a frame lost itself gives its box back.
    #[test]
    fn a_held_frame_lost_keeps_the_frame_before_it() {
        let grid =
            SnowPressSettings { texels: 128, ..SnowPressSettings::OFF }.grid(&GrassTrailSettings::default());
        let (_, walk, _) = walked(0.0);
        let at = |x: f32| {
            let mut frame = walk;
            (frame.counts[2], frame.fill[0], frame.grid[1]) = (0, 0, 0.0);
            frame.bodies[0].base[0] = x;
            frame
        };
        let mut marks = TrenchMarks::default();
        marks.frame(&at(0.0), &grid);
        marks.frame_ran();
        marks.frame(&at(2.0), &grid);
        marks.frame_ran();
        let both = marks.bounds(0.25);
        assert!(both[2] > 2.0, "{both:?}");
        // A held frame, never prepared, lost: B's box stays.
        marks.frame_lost();
        assert_eq!(marks.bounds(0.25), both);
        // A frame lost itself: its box is given back, once.
        marks.frame(&at(4.0), &grid);
        marks.frame_lost();
        assert_eq!(marks.bounds(0.25), both, "the lost frame's box is given back");
        marks.frame_lost();
        assert_eq!(marks.bounds(0.25), both, "and only once");
    }

    /// After its second review: in clear weather nothing fills a trench back, so boxes leave as the square moves off
    /// them: a long walk keeps a bounded list, and bounds no wider than the square.
    #[test]
    fn a_long_walk_in_clear_weather_keeps_its_boxes_bounded() {
        let grid =
            SnowPressSettings { texels: 128, ..SnowPressSettings::OFF }.grid(&GrassTrailSettings::default());
        let mut frames = PressFrames::default();
        let mut marks = TrenchMarks::default();
        let mut most = 0;
        for step in 0..6000u32 {
            let x = 0.05 * step as f32;
            let base = Vec3::new(x, 0.0, 0.1);
            let body = CharacterBody::capsule(base, base + Vec3::Y * 1.4, 0.3);
            let time = 1.0 + f64::from(step) / 60.0;
            let uniforms = frames.frame(&grid, time, Vec3::new(x, 1.6, 0.0), &[body], 0.0).uniforms;
            assert_eq!(uniforms.fill[0], 0, "clear weather");
            marks.frame(&uniforms, &grid);
            marks.frame_ran();
            most = most.max(marks.boxes.len());
        }
        // 300 m walked; the square is 32 m, so about 34 metres' boxes at most.
        assert!(most <= 40, "{most} boxes");
        let bounds = marks.bounds(0.25);
        assert!(bounds[2] - bounds[0] < 40.0, "{bounds:?}");
    }

    #[test]
    fn marks_are_the_metres_pressed_in_view() {
        let (_, uniforms, _) = walked(0.0);
        let grid =
            SnowPressSettings { texels: 128, ..SnowPressSettings::OFF }.grid(&GrassTrailSettings::default());
        let mut marks = TrenchMarks::default();
        for step in 0..=60u32 {
            let mut frame = uniforms;
            frame.counts[2] = u32::from(step == 0);
            frame.bodies[0].base[0] = -1.5 + 0.05 * step as f32;
            marks.frame(&frame, &grid);
        }
        let looking = |toward: Vec3| {
            let camera = crate::CameraData::look_at(Vec3::new(0.0, 1.6, 4.0), toward, Vec3::Y, 1.0, 1.0, 0.1);
            marks.in_view(&Frustum::from_view_proj(&(camera.proj * camera.view)))
        };
        assert_eq!(looking(Vec3::ZERO), 4, "x from -1.5 to 1.5: four metres");
        assert_eq!(looking(Vec3::new(0.0, 1.6, 9.0)), 0, "behind the eye");
        // Filled back, none is left.
        let mut filled = uniforms;
        (filled.counts[1], filled.fill[0]) = (0, u32::from(PRESS_UNITS));
        let mut after = marks.clone();
        after.frame(&filled, &grid);
        assert!(after.marks.is_empty());
    }

    /// `trench.wgsl` as the library's GPU evaluator runs it, and the evaluator's uniform bytes: the press's header a
    /// private value and its words, 128 texels a side, read from the evaluator's group 0 buffer as storage, over
    /// frame.wgsl's one function cover.wgsl reads. Not literals in the source: D3D12's FXC refuses more than 4,096
    /// indexable literal values in a shader, and 128 a side is 8,192 words (X4600, on WARP's GPU tests).
    fn program(texels: &[PressTexel], uniforms: &PressUniforms, bounds: [f32; 4]) -> (String, Vec<u8>) {
        let packed = |of: fn(&PressTexel) -> u16| {
            let pairs = texels.as_chunks::<2>().0.iter();
            pairs.map(move |[low, high]| u32::from(of(low)) | (u32::from(of(high)) << 16))
        };
        let words: Vec<u32> = packed(|texel| texel.units).chain(packed(|texel| texel.height)).collect();
        let source = crate::shaders::ShaderFile::Trench.compiled_in();
        let held = format!(
            "var<private> snow_trench: SnowTrench = SnowTrench(vec2<i32>({}, {}), {:?}, {}u, \
             vec4<f32>({:?}, {:?}, {:?}, {:?}), vec4<i32>(0), array<vec4<u32>, 29>());\n\
             @group(0) @binding(0) var<storage, read> trench_words: array<u32, {}>;",
            uniforms.origin[0],
            uniforms.origin[1],
            uniforms.grid[0],
            uniforms.counts[0],
            bounds[0],
            bounds[1],
            bounds[2],
            bounds[3],
            words.len(),
        );
        let bound = "@group(0) @binding(26) var<storage, read> snow_trench: SnowTrench;";
        assert!(source.contains(bound) && source.contains("    words: array<u32>,\n"));
        assert_eq!(source.matches("snow_trench.words[").count(), 1, "one function reads the words");
        let source = source
            .replace(bound, &held)
            .replace("    words: array<u32>,\n", "")
            .replace("snow_trench.words[", "trench_words[");
        let program = format!(
            "fn shelter_open(map: texture_2d<u32>, shelter: vec4<f32>, probe: vec3<f32>) -> f32 {{ return 1.0; }}\n\
             {}\n{source}",
            crate::shaders::ShaderFile::Cover.compiled_in()
        );
        (program, words.iter().flat_map(|word| word.to_le_bytes()).collect())
    }

    /// The include's press, its slope and the snow's lift match the CPU's, on a trench, beside it, at the square's
    /// edge, and where the trench runs across the texels' wrap.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_includes_press_matches_the_cpus() {
        // About x = 0 the texels wrap at x = 0 itself (cell 0 is texel 0); about x = 21.3, at x = 32 and off the
        // trench, so both a wrapped and a whole trench are read.
        for eye in [0.0, 21.3] {
            let (texels, uniforms, bounds) = walked(eye);
            assert!(texels.iter().any(|texel| texel.units > 0));
            let mut inputs = Vec::new();
            for i in 0..24 {
                for j in 0..12 {
                    inputs.push([eye - 1.9 + 0.17 * i as f32, 0.0, -0.5 + 0.103 * j as f32, 0.0]);
                }
            }
            inputs.extend((0..40).map(|i| [eye + 13.0 + 0.1 * i as f32, 0.0, 0.1, 0.0]));
            // Along the trench on surfaces over and under it, near enough to be the ground it's in or not.
            inputs.extend((0..80).map(|i| [eye, 0.05 * i as f32 - 2.0, 0.1, 0.0]));
            let (source, words) = program(&texels, &uniforms, bounds);
            let results = crate::shaders::evaluate_on_gpu(
                &source,
                Some(&words),
                "vec4<f32>(trench_press(input.xyz), trench_lift(trench_press(input.xyz).x, trench_press(input.xyz).yz).x)",
                &inputs,
            );
            let mut pressed = 0;
            for (input, result) in inputs.iter().zip(&results) {
                let (press, slope) = press_at(&texels, &uniforms, bounds, Vec3::from_slice(input));
                pressed += u32::from(press > 0.0);
                let expected = [press, slope.x, slope.y, lift(press, slope).0];
                for (lane, (gpu, cpu)) in result.iter().zip(expected).enumerate() {
                    assert!((gpu - cpu).abs() < 2e-3, "lane {lane} at {input:?}: {gpu} against {cpu}");
                }
            }
            assert!(pressed > 100, "{pressed} points on the trench");
            // Every texel pressed whole: inside the bounds the press reads it, past them nothing is read.
            let poisoned = vec![PressTexel { units: PRESS_UNITS, height: 0 }; texels.len()];
            let (source, words) = program(&poisoned, &uniforms, bounds);
            let results = crate::shaders::evaluate_on_gpu(
                &source,
                Some(&words),
                "vec4<f32>(trench_press(vec3<f32>(input.x, 0.0, input.z)), 0.0)",
                &inputs,
            );
            let mut outside = 0;
            for (input, result) in inputs.iter().zip(&results) {
                let ground = Vec2::new(input[0], input[2]);
                let inside = ground.cmpge(Vec2::new(bounds[0], bounds[1])).all()
                    && ground.cmple(Vec2::new(bounds[2], bounds[3])).all();
                outside += u32::from(!inside);
                assert!(inside == (result[0] > 0.0), "at {input:?}: {result:?}, inside {inside}");
            }
            assert!(outside >= 40, "{outside} points past the bounds");
        }
    }

    #[test]
    fn the_twin_keeps_the_includes_numbers() {
        let include = crate::shaders::ShaderFile::Trench.compiled_in();
        for (name, value) in [
            ("TRENCH_FADE", FADE),
            ("TRENCH_DEPTH", DEPTH),
            ("TRENCH_RIM", RIM),
            ("TRENCH_RIM_LIFT", RIM_LIFT),
            ("TRENCH_RIM_SLOPE", RIM_SLOPE),
        ] {
            let line = format!("const {name}: f32 = {value:?};");
            assert!(include.contains(&line), "trench.wgsl has {line}");
        }
    }
}
