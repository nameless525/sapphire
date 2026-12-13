//! Trenches in deep snow (M6 V8b; spec §5.12 "Snow, sand and ice", m6-plan §3 "Snow, sand and ice"): deep snow's press
//! ([`snow_press`](crate::snow_press), M6 V8a) read where the weather's snow lies, so a body moving through it leaves
//! a trench with its surface lowered, a side the key light reaches, a side it doesn't, and a rim pushed up.
//!
//! # The buffer
//!
//! No mesh family has a texture slot left in its fragment stage, so the press is read as a storage buffer
//! ([`TrenchBuffer`]) at [`FRAME_BINDING`] of the world's frame group: where the square lies ([`TrenchHeader`]), then
//! the press's texels, two a word. `SnowPress` copies them from its texture after a refill, so a frame that changes
//! nothing copies nothing, and a frame lost loses the copy with the refill it copies. Half a mebibyte on the desktops
//! and an eighth on Mobile-High, in the press's bytes; where there is no press (a zone with no cover, Mobile-Low,
//! `--snow-press off`) the group binds a stand-in whose square holds no texels, which reads as untouched snow.
//!
//! # What draws
//!
//! `shaders/trench.wgsl`, in the environment's and terrain's cover pipelines of a tier with a press
//! ([`SnowPressSettings::trench_constant`](crate::SnowPressSettings)) and in the footprints' stamps:
//!
//! - **The press and its slope** at a point of the ground ([`press_at`] is the twin), by a 3 × 3 quadratic B-spline of
//!   the texels, faded to nothing over the square's last [`FADE`] metres. Where nothing is pressed it is exactly 0 and
//!   the cover draws as it did before trenches.
//! - **The surface** ([`lift`]): down by the press times the snow's depth ([`DEPTH`] under the weather's whole snow, by
//!   the frame's share and the cover's patches, so a trench thins out where the snow does), but for a rim where the
//!   press is light. Its slope bends the normal the surface is lit by: the light draws the trench, nothing is painted.
//! - **The floor:** pressed snow, a little darker and cooler, without glints, worn through to the ground where the
//!   snow is thin.
//! - **The relief:** the sight carried down into the trench over a few more reads, so it hides its near wall.
//! - **Prints in a trench** (M6 V7) take the darker of their shade and the floor's, never both.
//!
//! # What it can't do
//!
//! The press is a map from above with no height of its own, so a body under a snowed bridge presses the bridge's
//! snow too. Nothing moves a vertex, so a trench has no silhouette, and what stands in it stands on the ground the
//! simulation has, at the untouched snow's surface. Snow painted into a terrain's layers isn't the cover's and takes
//! none. The depth, the prepass's normals and ambient occlusion are the untouched ground's.
//!
//! # Counters (R9)
//!
//! In [`SnowPressStats`](crate::SnowPressStats): the bytes the frame copied, and the square metres of ground with a
//! trench in them that the main view looks at ([`TrenchMarks`]), counted on the CPU from the bodies that pressed
//! them: what says a walk had trenches to draw.

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3};
use sapphire_math::Frustum;
use sapphire_rhi::wgpu;

use crate::grass_trail::GrassTrailSettings;
use crate::snow_press::{PRESS_UNITS, PressUniforms};

/// Group 0's binding of the press in the world's frame group (`trench.wgsl`'s `snow_trench`).
pub(crate) const FRAME_BINDING: u32 = 26;
/// The shaders' trenches constant: the most reads of the press a pixel takes, 0 where the tier has no press.
pub(crate) const CONSTANT: &str = "COVER_TRENCHES";
/// Metres inside the square's edge over which trenches fade to nothing (`trench.wgsl`'s `TRENCH_FADE`).
pub const FADE: f32 = 2.0;
/// How deep the weather's whole snow lies, in metres (`trench.wgsl`'s `TRENCH_DEPTH`).
pub const DEPTH: f32 = 0.2;
/// The press under which a trench's edge is a rim (`trench.wgsl`'s `TRENCH_RIM`).
pub const RIM: f32 = 0.3;
/// How high the rim stands, in shares of the snow's depth (`trench.wgsl`'s `TRENCH_RIM_LIFT`).
pub const RIM_LIFT: f32 = 0.16;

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
    /// To the texels' offset, which every backend copies a texture to.
    unused: [u32; 124],
}

/// Where the texels start: the alignment D3D12 copies a texture to a buffer at.
const TEXELS_OFFSET: u64 = size_of::<TrenchHeader>() as u64;
const _: () = assert!(TEXELS_OFFSET == 512);
/// The least a binding holds: the header and the first words, to the block's alignment.
pub(crate) const MIN_BYTES: u64 = TEXELS_OFFSET + 16;

impl TrenchHeader {
    fn of(uniforms: &PressUniforms) -> Self {
        Self {
            origin: [uniforms.origin[0], uniforms.origin[1]],
            texel: uniforms.grid[0],
            texels: uniforms.counts[0],
            unused: [0; 124],
        }
    }
}

/// The press as the cover's pipelines read it: the header and the texels the last refill left.
pub(crate) struct TrenchBuffer {
    buffer: wgpu::Buffer,
    texels: u32,
}

impl TrenchBuffer {
    /// A buffer for `texels` a side, at rest: no press's stand-in for 0.
    pub(crate) fn new(device: &wgpu::Device, texels: u32) -> Self {
        // A new buffer holds zeros: a square of no texels until its header is written.
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("snow trenches"),
            size: MIN_BYTES.max(Self::bytes(texels)),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        Self { buffer, texels }
    }

    /// The bytes of a press of `texels` a side: 0 for none.
    pub(crate) fn bytes(texels: u32) -> u64 {
        if texels == 0 { 0 } else { TEXELS_OFFSET + Self::texel_bytes(texels) }
    }

    fn texel_bytes(texels: u32) -> u64 {
        2 * u64::from(texels) * u64::from(texels)
    }

    /// What group 0 binds.
    pub(crate) fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    /// Writes where the square lies.
    pub(crate) fn place(&self, queue: &wgpu::Queue, uniforms: &PressUniforms) {
        queue.write_buffer(&self.buffer, 0, bytemuck::bytes_of(&TrenchHeader::of(uniforms)));
    }

    /// Copies the press's texels from `press`, after its refill; returns nothing to a stand-in.
    pub(crate) fn record(&self, encoder: &mut wgpu::CommandEncoder, press: &wgpu::Texture) {
        if self.texels == 0 {
            return;
        }
        encoder.copy_texture_to_buffer(
            press.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &self.buffer, layout: self.layout() },
            wgpu::Extent3d { width: self.texels, height: self.texels, depth_or_array_layers: 1 },
        );
    }

    /// The bytes a refill's copy moves.
    pub(crate) fn copied(&self) -> u64 {
        Self::texel_bytes(self.texels)
    }

    /// A row is a multiple of the 256 bytes a copy needs, since a press has 128 texels a side or more
    /// ([`SnowPressSettings::validate`](crate::SnowPressSettings::validate)).
    fn layout(&self) -> wgpu::TexelCopyBufferLayout {
        wgpu::TexelCopyBufferLayout {
            offset: TEXELS_OFFSET,
            bytes_per_row: Some(2 * self.texels),
            rows_per_image: None,
        }
    }

    /// The texels as the work submitted left them, row by row. For tests.
    pub(crate) fn read(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<u16> {
        let size = self.copied();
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
        bytes.as_chunks::<2>().0.iter().copied().map(u16::from_le_bytes).collect()
    }
}

/// The press at `ground` (world x, z), 0 to 1, and its slope a metre, over a square of `texels` laid as `uniforms` say:
/// `trench.wgsl`'s `trench_press` on the CPU.
pub fn press_at(texels: &[u16], uniforms: &PressUniforms, ground: Vec2) -> (f32, Vec2) {
    let (side, size) = (uniforms.counts[0], uniforms.grid[0]);
    if side == 0 {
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
            let held = f32::from(texels[(z * side as i32 + x) as usize]) / f32::from(PRESS_UNITS);
            press += held * across[column] * along[row];
            slope += held * Vec2::new(across_slope[column] * along[row], across[column] * along_slope[row]);
        }
    }
    (fade * press, fade * slope / size)
}

/// The snow's surface over the untouched snow's at `press`, in shares of the snow's depth, and how that changes with
/// the press: `trench.wgsl`'s `trench_lift` on the CPU.
pub fn lift(press: f32) -> (f32, f32) {
    let t = (press / RIM).clamp(0.0, 1.0);
    let side = 4.0 * t * (1.0 - t);
    let rising = 32.0 * t * (1.0 - t) * (1.0 - 2.0 * t) / RIM;
    (RIM_LIFT * side * side - press, RIM_LIFT * rising - 1.0)
}

/// Where bodies have pressed the square, by the metre: what a frame's trenches in view are counted from. It holds what
/// was asked of the press, not what the GPU wrote: a lost frame's marks stay, which the next frame's bodies press
/// again.
#[derive(Clone, Debug, Default)]
pub struct TrenchMarks {
    marks: Vec<Mark>,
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
        if uniforms.counts[2] != 0 {
            self.marks.clear();
        }
        let fill = uniforms.fill[0];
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

    /// A walk of 3 m east along z = 0.1, 60 frames a second, pressed on the CPU into a square of 128 texels about an
    /// eye at x = `eye`: its texels and the last frame's uniforms.
    fn walked(eye: f32) -> (Vec<u16>, PressUniforms) {
        let grid = SnowPressSettings { texels: 128, relief: 0 }.grid(&GrassTrailSettings::default());
        let mut frames = PressFrames::default();
        let mut texels = vec![0; 128 * 128];
        let mut uniforms = PressUniforms::default();
        for step in 0..=60u32 {
            let base = Vec3::new(eye - 1.5 + 0.05 * step as f32, 0.0, 0.1);
            let body = CharacterBody::capsule(base, base + Vec3::Y * 1.4, 0.3);
            let time = 1.0 + f64::from(step) / 60.0;
            uniforms = frames.frame(&grid, time, Vec3::new(eye, 1.6, 0.0), &[body], 0.0).uniforms;
            texels = (0..128 * 128)
                .map(|i| press_texel(texels[i as usize], [i % 128, i / 128], &uniforms))
                .collect();
        }
        (texels, uniforms)
    }

    #[test]
    fn untouched_snow_is_the_identity() {
        let (_, uniforms) = walked(0.0);
        let rest = vec![0; 128 * 128];
        for at in [Vec2::ZERO, Vec2::new(3.3, -7.1), Vec2::new(15.9, 15.9), Vec2::splat(400.0)] {
            assert_eq!(press_at(&rest, &uniforms, at), (0.0, Vec2::ZERO), "{at}");
        }
        assert_eq!(press_at(&rest, &PressUniforms::default(), Vec2::ZERO), (0.0, Vec2::ZERO), "no press");
        assert_eq!(lift(0.0).0, 0.0);
    }

    #[test]
    fn a_trench_is_lowered_with_a_rim_along_it_and_fades_at_the_squares_edge() {
        let (texels, uniforms) = walked(0.0);
        let at = |x: f32, z: f32| press_at(&texels, &uniforms, Vec2::new(x, z)).0;
        let floor = at(0.0, 0.1);
        assert!(floor > 0.4, "{floor}");
        assert!(lift(floor).0 < -0.4, "lowered");
        // Crossing it, the surface rises over the untouched snow's on either side before it falls.
        for side in [-1.0, 1.0] {
            let highest =
                (0..60).map(|i| lift(at(0.0, 0.1 + side * 0.01 * i as f32)).0).fold(f32::MIN, f32::max);
            assert!(highest > 0.02, "a rim {highest} high on side {side}");
        }
        // The slope is the press's own, a centimetre either way.
        let (_, slope) = press_at(&texels, &uniforms, Vec2::new(0.0, -0.1));
        let measured = (at(0.0, -0.09) - at(0.0, -0.11)) / 0.02;
        assert!((slope.y - measured).abs() < 0.05 * measured.abs(), "{slope} against {measured}");

        // A square pressed whole: whole in the middle, half at a metre and two texels from the edge, nothing at it.
        let whole = vec![u16::MAX; 128 * 128];
        let edge = |from: f32| press_at(&whole, &uniforms, Vec2::new(16.0 - from, 0.0)).0;
        assert_eq!((edge(16.0), edge(0.4)), (1.0, 0.0));
        assert!((edge(1.5) - 0.5).abs() < 1e-4, "{}", edge(1.5));
    }

    #[test]
    fn marks_are_the_metres_pressed_in_view() {
        let (_, uniforms) = walked(0.0);
        let grid = SnowPressSettings { texels: 128, relief: 0 }.grid(&GrassTrailSettings::default());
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

    /// `trench.wgsl` as the library's GPU evaluator runs it: the press's buffer a private one of 128 texels a side that
    /// holds `texels`, over frame.wgsl's one function cover.wgsl reads.
    fn program(texels: &[u16], uniforms: &PressUniforms) -> String {
        let words = texels.as_chunks::<2>().0.iter();
        let words: Vec<String> =
            words.map(|pair| format!("{}u", u32::from(pair[0]) | (u32::from(pair[1]) << 16))).collect();
        let source = crate::shaders::ShaderFile::Trench.compiled_in();
        let held = format!(
            "var<private> snow_trench: SnowTrench = SnowTrench(vec2<i32>({}, {}), {:?}, {}u, \
             array<vec4<u32>, 31>(), array<u32, {}>({}));",
            uniforms.origin[0],
            uniforms.origin[1],
            uniforms.grid[0],
            uniforms.counts[0],
            words.len(),
            words.join(", ")
        );
        let bound = "@group(0) @binding(26) var<storage, read> snow_trench: SnowTrench;";
        assert!(source.contains(bound) && source.contains("words: array<u32>,"));
        let source = source
            .replace(bound, &held)
            .replace("words: array<u32>,", &format!("words: array<u32, {}>,", words.len()));
        format!(
            "fn shelter_height(map: texture_2d<u32>, shelter: vec4<f32>, xz: vec2<f32>) -> f32 {{ return -1.0e30; }}\n\
             {}\n{source}",
            crate::shaders::ShaderFile::Cover.compiled_in()
        )
    }

    /// The include's press, its slope and the snow's lift match the CPU's, on a trench, beside it, at the square's
    /// edge, and where the trench runs across the texels' wrap.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_includes_press_matches_the_cpus() {
        // About x = 0 the texels wrap at x = 0 itself (cell 0 is texel 0); about x = 21.3, at x = 32 and off the
        // trench, so both a wrapped and a whole trench are read.
        for eye in [0.0, 21.3] {
            let (texels, uniforms) = walked(eye);
            assert!(texels.iter().any(|&texel| texel > 0));
            let mut inputs = Vec::new();
            for i in 0..24 {
                for j in 0..12 {
                    inputs.push([eye - 1.9 + 0.17 * i as f32, -0.5 + 0.103 * j as f32, 0.0, 0.0]);
                }
            }
            inputs.extend((0..40).map(|i| [eye + 13.0 + 0.1 * i as f32, 0.1, 0.0, 0.0]));
            let results = crate::shaders::evaluate_on_gpu(
                &program(&texels, &uniforms),
                None,
                "vec4<f32>(trench_press(input.xy), trench_lift(trench_press(input.xy).x).x)",
                &inputs,
            );
            let mut pressed = 0;
            for (input, result) in inputs.iter().zip(&results) {
                let (press, slope) = press_at(&texels, &uniforms, Vec2::new(input[0], input[1]));
                pressed += u32::from(press > 0.0);
                let expected = [press, slope.x, slope.y, lift(press).0];
                for (lane, (gpu, cpu)) in result.iter().zip(expected).enumerate() {
                    assert!((gpu - cpu).abs() < 2e-3, "lane {lane} at {input:?}: {gpu} against {cpu}");
                }
            }
            assert!(pressed > 100, "{pressed} points on the trench");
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
        ] {
            let line = format!("const {name}: f32 = {value:?};");
            assert!(include.contains(&line), "trench.wgsl has {line}");
        }
    }
}
