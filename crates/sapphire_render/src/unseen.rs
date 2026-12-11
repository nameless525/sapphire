//! What the eye can't see (M6 J7): of the main view's draws, those no sample of which survives the frame's
//! finished depth, counted on the GPU and read back a few frames late ([`UnseenDraws`]), so m6-plan J7 can
//! price what an occlusion test (a Hi-Z pass, render clusters) could take from a frame. A measurement, never a
//! look: built only where [`RenderSettings::measure_occlusion`](crate::RenderSettings::measure_occlusion) asks,
//! which only a dev sandbox's `--measure-occlusion` sets, so no tier's frame has its pass.
//!
//! - **The pass** ([`UnseenCounter::add_pass`]) runs after the main pass, over the depth the main pass finished
//!   with (its own, or the scene prepass's that it tested `Equal` against), loaded read-only. It draws each
//!   depth-writing surface draw the main view's list holds again, at the level the list draws it, inside an
//!   occlusion query of its own, through a depth-only pipeline per vertex layout that writes nothing: the
//!   shadow casters' vertex stage (`shadows.wgsl`'s `vs_shadow_caster`, positions alone, so no new WGSL), bound
//!   to the main view, testing `GreaterEqual` with a small bias toward the camera. A draw whose query passed no
//!   sample is unseen: every one of its samples was behind what the frame kept.
//! - **Covered at all:** before that, a pass of the same draws asks the opposite, whether a sample lies behind
//!   the finished depth (`Less`, by the same bias), so each covered sample passes exactly one of the two tests.
//!   An unseen draw none of whose samples was behind either covers none at all ([`UnseenDraws::uncovered`]):
//!   wholly off screen inside the view test's padding, or small enough to fall between the samples, which no
//!   occlusion test takes and a coarser level, an impostor or a cluster's size test does. Never a pass with no
//!   depth test: with no fragment stage and no target either, such a pipeline has no output at all, and WARP
//!   (D3D12) reported no sample passed, so every unseen draw read as uncovered there.
//! - **Conservative:** what it calls unseen is. The bias lets a draw's own surface pass against itself however
//!   the two vertex stages round, and draws whose surfaces the main pass cut (alpha-tested, dissolving) are
//!   tested whole, so a draw hidden only behind a cutout's holes counts as seen.
//! - **Not tested:** outline hulls, eyes through hair, transparent draws and fog cards (no depth of their own
//!   in the frame), and foliage, whose vertex stage moves its cards by the wind and turns them to the view, which
//!   the casters' stage doesn't: its draws count as [`UnseenDraws::untested`]. So do draws past a frame's
//!   [`QUERIES`].
//! - **Read back** as the character pixel's counters are (the `measure` module): resolved and copied in the
//!   frame, mapped once the frame is known to have been submitted, read at a later frame's
//!   [`UnseenCounter::begin`], which keeps the newest frame's. Each readback keeps its frame's list of draws
//!   (their triangles and their distance band, `view_cull`'s), so a reading splits the unseen by distance as
//!   the frame's far counts are split ([`PAST_64_M`]).

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use sapphire_assets::mesh::PositionFormat;
use sapphire_rhi::wgpu;

use crate::counts::PAST_64_M;
use crate::draw::{Bound, ListedDraw, MeshDraws, Source};
use crate::graph::{FrameGraph, TextureId};
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::pipelines::{Layouts, MeshPass, SurfaceVariant, format_index};
use crate::shader_builds::Step;
use crate::shaders::{self, Program, ShaderSources};

/// The pass's name.
pub(crate) const UNSEEN_PASS: &str = "count unseen";

/// The most draws a frame tests: wgpu's largest query set. The rest count as untested.
pub(crate) const QUERIES: u32 = wgpu::QUERY_SET_MAX_QUERIES;

/// How far toward the camera each tested draw is moved, in the depth's own steps and by its slope (reverse-Z:
/// positive is nearer), so its own surface passes against itself.
const BIAS: wgpu::DepthBiasState = wgpu::DepthBiasState { constant: 4, slope_scale: 2.0, clamp: 0.0 };

/// A query's result's bytes.
const QUERY_SIZE: usize = wgpu::QUERY_SIZE as usize;

/// Readbacks in flight at most; a frame finding none free goes uncounted.
const READBACKS: usize = 3;

/// A readback's states, as the `measure` module's.
const FREE: u8 = 0;
/// A frame's pass copied the results into it; mapped once that frame is known to have been submitted.
const COPIED: u8 = 1;
const MAPPING: u8 = 2;
const MAPPED: u8 = 3;

/// What the unseen draws' pass counted in one frame (M6 J7, [`RenderSettings::measure_occlusion`]), read back a
/// few frames late. All zero before the first reading and wherever the pass isn't built.
///
/// [`RenderSettings::measure_occlusion`]: crate::RenderSettings::measure_occlusion
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UnseenDraws {
    /// The frame counted, numbered from 1 by the counter itself; 0 before any reading.
    pub frame: u64,
    /// The main view's depth-writing surface draws it tested, and their triangles.
    pub tested: u32,
    pub tested_triangles: u64,
    /// Of those, the ones no sample of which survived the finished depth, and their triangles.
    pub unseen: u32,
    pub unseen_triangles: u64,
    /// Of the unseen, those whose instance lies wholly past 64 m from the camera (`counts::FAR_METERS`), and
    /// their triangles.
    pub unseen_far: u32,
    pub unseen_far_triangles: u64,
    /// Of the unseen, those that covered no sample at all, depth aside (wholly off screen inside the view test's
    /// padding, or between the samples), and their triangles: the rest of the unseen were hidden.
    pub uncovered: u32,
    pub uncovered_triangles: u64,
    /// The main view's surface draws it didn't test: foliage's, and any past [`QUERIES`].
    pub untested: u32,
}

/// The pass's pipelines: the casters' vertex stage for each position format and no writes, by [`Ask`]: each
/// testing the finished depth, the two tests each other's complement.
#[derive(Debug)]
pub(crate) struct UnseenPipelines {
    asks: [[wgpu::RenderPipeline; PositionFormat::ALL.len()]; Ask::ALL.len()],
}

impl UnseenPipelines {
    /// Pipelines per set, for hot reload's count.
    pub(crate) const COUNT: u32 = (Ask::ALL.len() * PositionFormat::ALL.len()) as u32;
}

/// What a draw's query asks, each in a pass and a query set of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    /// Whether a sample lies behind the finished depth: with [`Self::Survives`], whether it covers one at all.
    Behind,
    /// Whether a sample survives the finished depth.
    Survives,
}

impl Ask {
    /// In their passes' order, which is their results' in a readback.
    const ALL: [Self; 2] = [Self::Behind, Self::Survives];

    fn index(self) -> usize {
        self as usize
    }
}

/// One ask's results in a readback: a query's 8 bytes for each of a frame's most draws.
const ASK_BYTES: u64 = QUERIES as u64 * wgpu::QUERY_SIZE as u64;

#[derive(Debug)]
struct Readback {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    frame: u64,
    /// The frame's tested draws, in their queries' order.
    draws: Vec<ListedDraw>,
    /// Each one's distance band (`view_cull`'s), as `draws`.
    bands: Vec<u8>,
    untested: u32,
}

/// The unseen draws' counter (M6 J7): a depth-only pass after the main pass with an occlusion query a draw, built
/// with the renderer where [`RenderSettings::measure_occlusion`](crate::RenderSettings::measure_occlusion) asks,
/// and nowhere else (see the module docs).
#[derive(Debug)]
pub(crate) struct UnseenCounter {
    pipelines: UnseenPipelines,
    /// Kept to build the pipelines again from new shader sources.
    layout: wgpu::PipelineLayout,
    builds: PipelineBuilds,
    /// The main pass's depth: its format and sample count, which the pipelines are built for.
    depth: (wgpu::TextureFormat, u32),
    /// A query set for each [`Ask`].
    queries: [wgpu::QuerySet; Ask::ALL.len()],
    resolved: wgpu::Buffer,
    readbacks: Vec<Readback>,
    /// The readback this frame copies into, if one was free.
    current: Option<usize>,
    frames: u64,
    latest: UnseenDraws,
}

impl UnseenCounter {
    /// The counter for a main pass whose depth is `depth` (its format and sample count), on `layouts`, built
    /// from `sources`.
    pub(crate) fn new(
        device: &wgpu::Device,
        layouts: &Layouts,
        depth: (wgpu::TextureFormat, u32),
        builds: &PipelineBuilds,
        sources: &ShaderSources,
    ) -> Self {
        let bytes = ASK_BYTES * Ask::ALL.len() as u64;
        let queries = Ask::ALL.map(|_| {
            device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some(UNSEEN_PASS),
                ty: wgpu::QueryType::Occlusion,
                count: QUERIES,
            })
        });
        let resolved = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("unseen draws"),
            size: bytes,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        // As the shadow casters' layout: group 0 left out, the view at 1, the instances in the anime character
        // family's scene group at 2, which the prepasses bind for every family's draws.
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(UNSEEN_PASS),
            bind_group_layouts: &[None, Some(&layouts.view), Some(&layouts.scene[0])],
            immediate_size: 0,
        });
        let readbacks = (0..READBACKS)
            .map(|_| Readback {
                buffer: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("unseen draws readback"),
                    size: bytes,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                state: Arc::new(AtomicU8::new(FREE)),
                frame: 0,
                draws: Vec::new(),
                bands: Vec::new(),
                untested: 0,
            })
            .collect();
        let pipelines = build(device, &layout, depth, builds, sources);
        Self {
            pipelines,
            layout,
            builds: builds.clone(),
            depth,
            queries,
            resolved,
            readbacks,
            current: None,
            frames: 0,
            latest: UnseenDraws::default(),
        }
    }

    /// The pipelines, to build from new sources instead (off the frame thread: `shader_builds`), for
    /// [`Self::set_pipelines`] (shader hot reload).
    pub(crate) fn rebuild(&self, device: &wgpu::Device) -> Step<UnseenPipelines> {
        let (device, layout, depth, builds) =
            (device.clone(), self.layout.clone(), self.depth, self.builds.clone());
        Box::new(move |sources, _| build(&device, &layout, depth, &builds, sources))
    }

    pub(crate) fn set_pipelines(&mut self, pipelines: UnseenPipelines) {
        self.pipelines = pipelines;
    }

    /// At the start of a prepared frame: whether the frame before ran (`ran`), so a readback it copied into is
    /// mapped, now that it was submitted.
    pub(crate) fn settle(&mut self, ran: bool) {
        for readback in &self.readbacks {
            if readback.state.load(Ordering::Acquire) != COPIED {
                continue;
            }
            if !ran {
                readback.state.store(FREE, Ordering::Release);
                continue;
            }
            readback.state.store(MAPPING, Ordering::Release);
            let state = Arc::clone(&readback.state);
            readback.buffer.map_async(wgpu::MapMode::Read, .., move |result| {
                // A failed map (device lost, buffer dropped) frees the readback with nothing read.
                state.store(if result.is_ok() { MAPPED } else { FREE }, Ordering::Release);
            });
        }
    }

    /// Reads every mapped readback, keeping the newest frame's, and takes a free one for the frame about to be
    /// recorded, listing the draws its pass tests from `main`, the main view's mesh draws.
    pub(crate) fn begin(&mut self, main: &MeshDraws<'_>) {
        for readback in &mut self.readbacks {
            if readback.state.load(Ordering::Acquire) != MAPPED {
                continue;
            }
            if readback.frame > self.latest.frame {
                // The buffer mapped successfully, so the range is available.
                if let Ok(bytes) = readback.buffer.get_mapped_range(..) {
                    self.latest = read(readback, &bytes);
                }
            }
            readback.buffer.unmap();
            readback.state.store(FREE, Ordering::Release);
        }
        self.frames += 1;
        self.current =
            self.readbacks.iter().position(|readback| readback.state.load(Ordering::Acquire) == FREE);
        let Some(index) = self.current else { return };
        let readback = &mut self.readbacks[index];
        readback.frame = self.frames;
        readback.draws.clear();
        readback.bands.clear();
        // Static meshes by format, then what deforms, each through its own pipeline.
        let sources = PositionFormat::ALL.map(Source::Static).into_iter().chain([Source::Deformed]);
        for source in sources {
            for variant in SurfaceVariant::SHARED_DEPTH {
                readback.draws.extend(main.listed_surfaces(source, variant));
            }
        }
        let untested = PositionFormat::ALL
            .into_iter()
            .flat_map(|format| SurfaceVariant::FOLIAGE.map(|variant| (format, variant)))
            .map(|(format, variant)| main.listed_surfaces(Source::Static(format), variant).count())
            .sum::<usize>();
        let over = readback.draws.len().saturating_sub(QUERIES as usize);
        readback.draws.truncate(QUERIES as usize);
        let band = |slot| main.levels.map_or(0, |levels| levels.band(slot));
        readback.bands.extend(readback.draws.iter().map(|draw| band(draw.slot)));
        readback.untested = (untested + over) as u32;
    }

    /// The newest frame read back.
    pub(crate) fn latest(&self) -> UnseenDraws {
        self.latest
    }

    /// Adds the pass to `graph`, if a readback was free for the frame: the main view's draws `main` (its mesh
    /// draws, the main view bound through `view_group` and the instances through `scene_group`), each tested
    /// against `depth`, the depth the main pass finished with.
    pub(crate) fn add_pass<'f>(
        &'f self,
        graph: &mut FrameGraph<'f>,
        main: MeshDraws<'f>,
        (view_group, scene_group): (&'f wgpu::BindGroup, &'f wgpu::BindGroup),
        depth: TextureId,
        labels: bool,
    ) {
        let Some(index) = self.current else { return };
        let readback = &self.readbacks[index];
        graph.add_pass(UNSEEN_PASS).read(depth).side_effect().record(move |ctx| {
            let count = readback.draws.len() as u32;
            for ask in Ask::ALL {
                let mut pass = ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: labels.then_some(UNSEEN_PASS),
                    color_attachments: &[],
                    // Read-only, as the main pass left it: its depth, and F5's tie stencil where it has one, so
                    // the view holds both aspects (an imported prepass depth's sampled view holds depth alone).
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: ctx.attachment_view(depth),
                        depth_ops: None,
                        stencil_ops: None,
                    }),
                    occlusion_query_set: Some(&self.queries[ask.index()]),
                    // The graph pass's one pair of timestamps goes to its first render pass: it is never timed.
                    timestamp_writes: if ask == Ask::Behind { ctx.timestamp_writes() } else { None },
                    ..Default::default()
                });
                pass.set_bind_group(1, view_group, &[0]);
                pass.set_bind_group(2, scene_group, &[]);
                pass.set_index_buffer(main.meshes.index_buffer().slice(..), wgpu::IndexFormat::Uint32);
                let mut bound = Bound::default();
                let mut set = None;
                for (query, draw) in (0..).zip(&readback.draws) {
                    let format = match draw.source {
                        Source::Static(format) => format,
                        Source::Deformed => PositionFormat::Float32,
                    };
                    if set != Some(format) {
                        pass.set_pipeline(&self.pipelines.asks[ask.index()][format_index(format)]);
                        set = Some(format);
                    }
                    pass.begin_occlusion_query(query);
                    main.draw_listed(&mut pass, MeshPass::Shadow, draw, &mut bound);
                    pass.end_occlusion_query();
                }
            }
            if count > 0 {
                let bytes = u64::from(count) * u64::from(wgpu::QUERY_SIZE);
                for (ask, queries) in Ask::ALL.iter().zip(&self.queries) {
                    let at = ASK_BYTES * ask.index() as u64;
                    ctx.encoder.resolve_query_set(queries, 0..count, &self.resolved, at);
                    ctx.encoder.copy_buffer_to_buffer(&self.resolved, at, &readback.buffer, at, bytes);
                }
            }
            readback.state.store(COPIED, Ordering::Release);
        });
    }
}

/// What `readback` counted, from its mapped `bytes`.
fn read(readback: &Readback, bytes: &[u8]) -> UnseenDraws {
    count(readback.frame, readback.untested, &readback.draws, &readback.bands, bytes)
}

/// What frame `frame`'s pass counted from the results `bytes` of its tests of `draws` (in `bands`, their
/// distance bands), with `untested` draws it left: each [`Ask`]'s results in turn, [`ASK_BYTES`] apart, a
/// query's 8 bytes, all zero where no sample passed (Metal's and D3D12's result is a boolean, Vulkan's nonzero
/// where any sample passed). An unseen draw none of whose samples was behind either covered none.
fn count(frame: u64, untested: u32, draws: &[ListedDraw], bands: &[u8], bytes: &[u8]) -> UnseenDraws {
    let mut counted = UnseenDraws { frame, untested, ..UnseenDraws::default() };
    let (behind, survives) = bytes.split_at(bytes.len().min(ASK_BYTES as usize));
    let none = |result: &[u8; QUERY_SIZE]| result.iter().all(|&byte| byte == 0);
    let results = behind.as_chunks::<QUERY_SIZE>().0.iter().zip(survives.as_chunks::<QUERY_SIZE>().0);
    for ((draw, &band), (behind, survives)) in draws.iter().zip(bands).zip(results) {
        let triangles = u64::from(draw.triangles);
        counted.tested += 1;
        counted.tested_triangles += triangles;
        if none(survives) {
            counted.unseen += 1;
            counted.unseen_triangles += triangles;
            if usize::from(band) > PAST_64_M {
                counted.unseen_far += 1;
                counted.unseen_far_triangles += triangles;
            }
            if none(behind) {
                counted.uncovered += 1;
                counted.uncovered_triangles += triangles;
            }
        }
    }
    counted
}

/// The pass's pipelines on `layout` for a depth of `depth` (format, samples), from the shadows program in
/// `sources`.
fn build(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    (format, samples): (wgpu::TextureFormat, u32),
    builds: &PipelineBuilds,
    sources: &ShaderSources,
) -> UnseenPipelines {
    let module = shaders::module(device, Program::Shadows, sources);
    let pipeline = |ask: Ask, position| {
        // Both test the depth from the same little nearer, with complementary tests: a covered sample passes
        // exactly one of them. An `Always` test would leave the pipeline with no output, which WARP doesn't count.
        let compare = match ask {
            Ask::Behind => wgpu::CompareFunction::Less,
            Ask::Survives => wgpu::CompareFunction::GreaterEqual,
        };
        builds.render(
            device,
            PipelineFamily::Debug,
            &wgpu::RenderPipelineDescriptor {
                label: Some(UNSEEN_PASS),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_shadow_caster"),
                    compilation_options: Default::default(),
                    buffers: &MeshPass::Shadow.buffers(position),
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Ccw,
                    // Either side: a back face the main pass culled is behind its own front.
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(compare),
                    stencil: Default::default(),
                    bias: BIAS,
                }),
                multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
                fragment: None,
                multiview_mask: None,
                cache: builds.cache(),
            },
        )
    };
    UnseenPipelines { asks: Ask::ALL.map(|ask| PositionFormat::ALL.map(|position| pipeline(ask, position))) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::Entry;

    /// A reading counts a draw unseen where its surviving query's eight bytes are all zero (Metal's and
    /// D3D12's are a boolean, Vulkan's nonzero where any sample passed), splits the unseen past 64 m by the bands kept beside the draws and by
    /// whether any sample was behind (covered at all), and carries the untested.
    #[test]
    fn a_reading_counts_the_draws_whose_queries_passed_nothing() {
        let draw = |triangles| ListedDraw {
            source: Source::Static(PositionFormat::Unorm16),
            variant: SurfaceVariant::OPAQUE,
            entry: Entry::default(),
            slot: 0,
            triangles,
        };
        let bytes = |results: [u64; 5]| results.into_iter().flat_map(u64::to_le_bytes).collect::<Vec<u8>>();
        let mut results = bytes([1, 0, 1, 12, 1]);
        results.resize(ASK_BYTES as usize, 0);
        results.extend(bytes([1, 0, 0, 12, 0]));
        let draws = vec![draw(10), draw(20), draw(40), draw(80), draw(160)];
        let bands = vec![0, 1, 2, 3, 3];
        let counted = count(7, 3, &draws, &bands, &results);
        assert_eq!(
            counted,
            UnseenDraws {
                frame: 7,
                tested: 5,
                tested_triangles: 310,
                unseen: 3,
                unseen_triangles: 220,
                unseen_far: 2,
                unseen_far_triangles: 200,
                uncovered: 1,
                uncovered_triangles: 20,
                untested: 3,
            }
        );
    }
}
