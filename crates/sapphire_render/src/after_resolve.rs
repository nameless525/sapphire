//! The draws over temporal AA's resolved frame, in one render pass (M6 Y5c, spec §5.12).
//!
//! Four families draw over the resolved frame at the output's size, each against the scene prepass's depth by
//! hand, in this order: froxel fog's composite (M6 V14a), which lights the air in front of the opaque surfaces; the
//! effects (M6 F6), N8b's stateless particles among them; the rain and snow (M6 W6); and the light beams (M6 V10).
//! Each loads the frame, blends over it and stores it, and none samples it (`vfx::AfterResolveTargets`), so they
//! share **one render pass**: one load and one store of the frame (2560 by 1440 of `Rgba16Float` on Desktop-High,
//! about 29.5 MB each way) where each family's pass of its own paid both. Each family draws as it did, its
//! pipelines, groups, blend states and order the same, so the frame is the same to the bit (a load and a store are
//! exact).
//!
//! **Timings.** The graph times passes, not draws, and Apple GPUs take timestamps only at render passes' edges, so
//! the one pass is timed whole. A frame where one family draws alone names the pass for it
//! ([`AfterResolveFamily::pass`]: `vfx`, `precipitation`, `beams` or `froxels composite`), so its GPU row reads as
//! before; where several draw, the pass names them (`after resolve: effects, rain`, [`shared_pass`]). A bench row
//! for one family reads every pass it drew in ([`passes_drawing`]), so on a frame where it shared the pass it takes
//! the whole shared pass: an upper bound, never an empty reading. The bench's `gpu after resolve` row sums every
//! name ([`PASSES`]), so it reads the same work in both arms. [`AfterResolvePasses::Split`], a dev sandbox's
//! `--after-resolve-passes split`, keeps a pass a family, as before Y5c, so a timed run prices the merge and reads
//! each family's own cost alone: a probe that prices one family on frames where others draw too needs it.
//!
//! [`RenderStats::after_resolve_passes`](crate::RenderStats::after_resolve_passes) counts the render passes a frame
//! draws here (R9).

use bevy_reflect::Reflect;
use sapphire_rhi::wgpu;
use serde::{Deserialize, Serialize};

use crate::beams::BeamDraw;
use crate::counts::{Counter, PassCounts};
use crate::froxels::FroxelDraw;
use crate::graph::{FrameGraph, TextureId};
use crate::precipitation::{DrawInputs, PrecipitationDraw};
use crate::vfx::{AfterResolveTargets, VfxAfterResolve};

/// A family that draws over the resolved frame, in the order they draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterResolveFamily {
    /// Froxel fog's composite (M6 V14a).
    Composite,
    /// The effects (M6 F6).
    Effects,
    /// The rain and snow (M6 W6).
    Precipitation,
    /// The light beams (M6 V10).
    Beams,
}

impl AfterResolveFamily {
    /// Every family, in the order they draw.
    pub const ALL: [Self; 4] = [Self::Composite, Self::Effects, Self::Precipitation, Self::Beams];

    /// Its own pass's name in the frame graph, where it draws alone after the resolve (or, with
    /// [`AfterResolvePasses::Split`], always).
    pub const fn pass(self) -> &'static str {
        match self {
            Self::Composite => crate::froxels::COMPOSITE_PASS,
            Self::Effects => crate::vfx::PASS,
            Self::Precipitation => crate::precipitation::PASS,
            Self::Beams => crate::beams::PASS,
        }
    }

    /// Its bit in a mask of families.
    const fn bit(self) -> usize {
        1 << self as usize
    }
}

/// The pass's name for each mask of families that share it (bit 0 the composite, 1 the effects, 2 the rain, 3 the
/// beams); empty for a mask of fewer than two, whose pass takes the family's own name.
const SHARED: [&str; 16] = [
    "",
    "",
    "",
    "after resolve: composite, effects",
    "",
    "after resolve: composite, rain",
    "after resolve: effects, rain",
    "after resolve: composite, effects, rain",
    "",
    "after resolve: composite, beams",
    "after resolve: effects, beams",
    "after resolve: composite, effects, beams",
    "after resolve: rain, beams",
    "after resolve: composite, rain, beams",
    "after resolve: effects, rain, beams",
    "after resolve: composite, effects, rain, beams",
];

/// The name of the pass `families` share, for GPU timings; the family's own ([`AfterResolveFamily::pass`]) where one
/// draws alone.
pub fn shared_pass(families: &[AfterResolveFamily]) -> &'static str {
    match families {
        [family] => family.pass(),
        _ => SHARED[families.iter().fold(0, |mask, family| mask | family.bit())],
    }
}

/// Every name a pass after the resolve can take: each family's own, then each shared pass's.
pub const PASSES: [&str; 15] = {
    let mut names = [""; 15];
    let mut at = 0;
    while at < 4 {
        names[at] = AfterResolveFamily::ALL[at].pass();
        at += 1;
    }
    let mut mask = 0;
    while mask < 16 {
        if !SHARED[mask].is_empty() {
            names[at] = SHARED[mask];
            at += 1;
        }
        mask += 1;
    }
    names
};

/// Every name of a pass `family` draws in: its own, then the seven it can share. A frame runs one of them (one a
/// family with [`AfterResolvePasses::Split`]).
pub const fn passes_drawing(family: AfterResolveFamily) -> [&'static str; 8] {
    let mut names = [family.pass(); 8];
    let (mut mask, mut at) = (0, 1);
    while mask < 16 {
        if mask & family.bit() != 0 && !SHARED[mask].is_empty() {
            names[at] = SHARED[mask];
            at += 1;
        }
        mask += 1;
    }
    names
}

/// How the draws after the resolve lay out their render passes (M6 Y5c): [`RenderSettings::after_resolve_passes`](
/// crate::RenderSettings::after_resolve_passes), set only by a dev sandbox's `--after-resolve-passes`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum AfterResolvePasses {
    /// Every family in one render pass: every tier's.
    #[default]
    One,
    /// A render pass a family, as before Y5c: the measurement arm, which reads each family's own GPU row.
    Split,
}

/// The render passes a frame whose families after the resolve draw where `families` says (the composite, the
/// effects, the rain and the beams) lays them out in, as `passes` says: none for none, one, or one a family.
pub(crate) fn render_passes(families: [bool; 4], passes: AfterResolvePasses) -> u32 {
    let drawn = families.iter().filter(|draws| **draws).count() as u32;
    match passes {
        AfterResolvePasses::One => drawn.min(1),
        AfterResolvePasses::Split => drawn,
    }
}

/// Froxel fog's composite: its draw, the character prepass's depth and the water's rest depth where the frame
/// draws it (M6 V14b).
#[derive(Clone, Copy)]
pub(crate) struct Composite<'f> {
    pub draw: &'f FroxelDraw,
    pub characters: TextureId,
    pub water: Option<TextureId>,
}

/// The rain and snow: their draw, what it binds beside its own and froxel fog's grid on a frame that lights it.
pub(crate) struct Precipitation<'f> {
    pub draw: &'f PrecipitationDraw,
    pub inputs: DrawInputs<'f>,
    pub lookup: Option<(&'f wgpu::TextureView, &'f wgpu::Sampler)>,
}

/// What a frame draws after the resolve, in the order it draws.
#[derive(Default)]
pub(crate) struct Draws<'f> {
    pub composite: Option<Composite<'f>>,
    pub effects: Option<VfxAfterResolve<'f>>,
    pub precipitation: Option<Precipitation<'f>>,
    pub beams: Option<&'f BeamDraw>,
}

impl<'f> Draws<'f> {
    /// Adds their passes to `graph`, as `passes` lays them out, each drawing over `targets.frame`. `groups` are the
    /// world's frame group and the view's; `counter` takes what they drew.
    pub(crate) fn add(
        self,
        graph: &mut FrameGraph<'f>,
        passes: AfterResolvePasses,
        targets: AfterResolveTargets,
        groups: (&'f wgpu::BindGroup, &'f wgpu::BindGroup),
        (counter, labels): (&'f Counter, bool),
    ) {
        match passes {
            AfterResolvePasses::One => self.add_pass(graph, targets, groups, (counter, labels)),
            AfterResolvePasses::Split => {
                let Self { composite, effects, precipitation, beams } = self;
                let alone = [
                    Self { composite, ..Self::default() },
                    Self { effects, ..Self::default() },
                    Self { precipitation, ..Self::default() },
                    Self { beams, ..Self::default() },
                ];
                for draws in alone {
                    draws.add_pass(graph, targets, groups, (counter, labels));
                }
            }
        }
    }

    /// The pass's name ([`shared_pass`]): a family's own where it draws alone, so its GPU row reads as before Y5c;
    /// one naming every family where several share it.
    fn name(&self) -> &'static str {
        let held = [
            self.composite.is_some(),
            self.effects.is_some(),
            self.precipitation.is_some(),
            self.beams.is_some(),
        ];
        let mut families = [AfterResolveFamily::Composite; 4];
        let mut count = 0;
        for (family, held) in AfterResolveFamily::ALL.into_iter().zip(held) {
            if held {
                families[count] = family;
                count += 1;
            }
        }
        shared_pass(&families[..count])
    }

    /// Adds one render pass drawing every family it holds, none if it holds none.
    fn add_pass(
        self,
        graph: &mut FrameGraph<'f>,
        targets: AfterResolveTargets,
        (frame, view): (&'f wgpu::BindGroup, &'f wgpu::BindGroup),
        (counter, labels): (&'f Counter, bool),
    ) {
        let held = [
            self.composite.is_some(),
            self.effects.is_some(),
            self.precipitation.is_some(),
            self.beams.is_some(),
        ];
        if !held.contains(&true) {
            return;
        }
        let name = self.name();
        let mut add = graph.add_pass(name).read(targets.frame).read(targets.depth);
        if let Some(composite) = &self.composite {
            add = add.read(composite.characters);
            if let Some(water) = composite.water {
                add = add.read(water);
            }
        }
        add.write(targets.frame).record(move |ctx| {
            let Self { composite, mut effects, precipitation, beams } = self;
            // Every group is made before the pass begins, which holds the encoder.
            let depth = ctx.view(targets.depth);
            let composite = composite.map(|composite| {
                let water = composite.water.map(|water| ctx.view(water));
                composite.draw.composite_after(depth, ctx.view(composite.characters), water)
            });
            let effects = effects.as_mut().map(|effects| effects.bind(depth, labels));
            let precipitation =
                precipitation.map(|rain| rain.draw.bind_after(depth, &rain.inputs, rain.lookup));
            let beams = beams.map(|beams| beams.bind_after(depth));
            let timestamp_writes = ctx.timestamp_writes();
            let mut pass = ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: labels.then_some(name),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: ctx.view(targets.frame),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                timestamp_writes,
                ..Default::default()
            });
            let groups = (frame, view);
            let mut drawn = PassCounts::default();
            if let Some(composite) = composite {
                drawn = drawn.plus(&composite.draw(&mut pass, groups));
            }
            if let Some(effects) = effects {
                drawn = drawn.plus(&effects.draw(&mut pass, groups));
            }
            if let Some(precipitation) = precipitation {
                drawn = drawn.plus(&precipitation.draw(&mut pass, groups));
            }
            if let Some(beams) = beams {
                drawn = drawn.plus(&beams.draw(&mut pass, groups));
            }
            counter.add(&drawn);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_draws_after_the_resolve_take_one_pass_or_one_a_family() {
        let none = [false; 4];
        let rain = [false, false, true, false];
        let every = [true; 4];
        assert_eq!(render_passes(none, AfterResolvePasses::One), 0);
        assert_eq!(render_passes(rain, AfterResolvePasses::One), 1);
        assert_eq!(render_passes(every, AfterResolvePasses::One), 1, "however many draw");
        assert_eq!(render_passes(none, AfterResolvePasses::Split), 0);
        assert_eq!(render_passes(rain, AfterResolvePasses::Split), 1);
        assert_eq!(render_passes(every, AfterResolvePasses::Split), 4, "one a family, as before Y5c");
        assert_eq!(AfterResolvePasses::default(), AfterResolvePasses::One, "every tier's");
    }

    #[test]
    fn a_shared_pass_names_its_families_and_each_family_reads_every_pass_it_draws_in() {
        use AfterResolveFamily::*;
        assert_eq!(shared_pass(&[Effects]), crate::vfx::PASS, "alone, its own name");
        assert_eq!(shared_pass(&[Effects, Precipitation]), "after resolve: effects, rain");
        assert_eq!(shared_pass(&AfterResolveFamily::ALL), "after resolve: composite, effects, rain, beams");
        let mut names = PASSES.to_vec();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 15, "every name distinct, none empty");
        assert!(!names.contains(&""));
        for family in AfterResolveFamily::ALL {
            let drawing = passes_drawing(family);
            assert_eq!(drawing[0], family.pass());
            // Its own and every shared pass with it in, each a pass of PASSES.
            for mask in 1..16_usize {
                let families: Vec<_> =
                    AfterResolveFamily::ALL.into_iter().filter(|other| mask & other.bit() != 0).collect();
                let name = shared_pass(&families);
                assert!(PASSES.contains(&name), "{families:?}");
                assert_eq!(drawing.contains(&name), families.contains(&family), "{family:?} in {families:?}");
            }
        }
    }
}
