//! An emitter's strips (M6 N6, [`Render`]): its particles as ribbon points, which the renderer draws through the
//! ribbons' path, facing the camera along them ([`VfxRibbonPoint::half_width`]).
//!
//! A strip's cross-section is a trail's: a bright core down its middle, [`CORE_HALF_WIDTH`] of its width either side,
//! in a glow that reaches its edges, both its particle's color, so the core shows the color twice as bright. It is
//! light, as a trail is, unless its emitter's `light` is `Banded` (M6 N6b): then its color is an albedo the frame's
//! key light falls on in bands across its width ([`VfxRibbonPoint::banded`]), its core and glow its coverage.

use glam::Vec3;
use sapphire_look::VfxRibbonPoint;

use super::{Particle, Seen, Slot, seen, tinted};
use crate::budget::VfxLevel;
use crate::curve::Curve;
use crate::document::{BeamEnd, EmitterDesc, Light, Render, RibbonUv};
use crate::forces::curl;

/// Half the core's width, as a share of a strip's.
const CORE_HALF_WIDTH: f32 = 0.18;

/// How far a beam's jitter moves through the noise's lattice a segment, in cells: a kink every two segments or so.
const CELLS_A_SEGMENT: f32 = 0.5;

/// How fast a beam's jitter crawls through the lattice, cells a second of its particle's age: an arc writhes within
/// a tenth of a second, and on twos (N5's `step`) jumps to a new drawing each.
const CRAWL: f32 = 10.0;

/// The lattice cells a particle's key spreads its beams' jitter over, so two beams never share a shape.
const SEED_SPAN: f32 = 4096.0;

/// One emitter's strips in one effect, as a frame writes them.
pub(super) struct Strip<'a> {
    pub(super) emitter: &'a EmitterDesc,
    pub(super) slot: &'a mut Slot,
    /// How much of its owner's last step the frame hasn't played, which it reads back along.
    pub(super) unplayed: f32,
    /// The ribbon points the budget's cap has room for.
    pub(super) room: usize,
    pub(super) dropped: &'a mut u64,
}

impl Strip<'_> {
    /// Appends its strips of `particles` (in the order they were born) to `points`: the ribbon they join, or a beam
    /// each. Returns how many strips it drew.
    pub(super) fn write<'p>(
        &mut self,
        particles: impl ExactSizeIterator<Item = &'p Particle> + Clone,
        points: &mut Vec<VfxRibbonPoint>,
    ) -> u32 {
        match &self.emitter.render {
            Render::Sprite | Render::Mesh { .. } | Render::Bend(_) => 0,
            Render::Ribbon { width, uv } => u32::from(self.ribbon(particles, (width, *uv), points)),
            Render::Beam { to, segments, jitter } => self.beams(particles, (*to, *segments, *jitter), points),
        }
    }

    /// Where the frame sees `particle`, and the age its look is read at.
    fn seen(&self, particle: &Particle) -> Seen {
        let floor = self.emitter.collide.map(|_| self.slot.ground);
        seen(particle, self.emitter, (self.slot.age, self.unplayed * self.slot.step), floor)
    }

    /// The ribbon `particles` join, oldest first, its newest the head: as many of the newest as there's room for,
    /// counting the rest dropped. One particle is no strip. Says whether it drew.
    fn ribbon<'p>(
        &mut self,
        particles: impl ExactSizeIterator<Item = &'p Particle> + Clone,
        (width, uv): (&Curve<f32>, RibbonUv),
        points: &mut Vec<VfxRibbonPoint>,
    ) -> bool {
        let count = particles.len();
        if count < 2 {
            return false;
        }
        if self.slot.level == VfxLevel::Stopped {
            for particle in particles {
                let Seen { position, age, .. } = self.seen(particle);
                let reach = self.emitter.size.sample(age / particle.lifetime) * particle.size;
                self.slot.unseen.hold(position, reach * width_most(width));
            }
            return false;
        }
        let kept = count.min(self.room);
        if kept < 2 {
            *self.dropped += count as u64;
            return false;
        }
        *self.dropped += (count - kept) as u64;
        let particles = particles.skip(count - kept);
        // Its length from each point to the head, for a tiled one: the whole first, less each stretch passed.
        let mut to_head = match uv {
            RibbonUv::Tile(_) => length(particles.clone().map(|particle| self.seen(particle).position)),
            RibbonUv::Stretch | RibbonUv::Segment => 0.0,
        };
        let mut previous = None;
        points.reserve(kept);
        for (place, particle) in particles.enumerate() {
            let Seen { position, age, .. } = self.seen(particle);
            if let Some(previous) = previous {
                to_head -= position.distance(previous);
            }
            previous = Some(position);
            // From the head (0) to the tail (1).
            let along = (kept - 1 - place) as f32 / (kept - 1) as f32;
            let t = match uv {
                RibbonUv::Stretch => along,
                RibbonUv::Tile(length) => (to_head.max(0.0) / length).fract(),
                RibbonUv::Segment => age / particle.lifetime,
            };
            let half_width = self.emitter.size.sample(t) * particle.size * width.sample(along);
            points.push(self.point(position, half_width, t, place + 1 == kept));
        }
        true
    }

    /// A beam from each of `particles` to `to`, each whole or not at all. Returns how many it drew.
    fn beams<'p>(
        &mut self,
        particles: impl ExactSizeIterator<Item = &'p Particle> + Clone,
        (to, segments, jitter): (BeamEnd, u32, f32),
        points: &mut Vec<VfxRibbonPoint>,
    ) -> u32 {
        let placement = self.slot.placement;
        let end = match to {
            BeamEnd::Target => placement.target,
            BeamEnd::Local(point) => Some(placement.position + placement.rotation * Vec3::from(point)),
        };
        // An effect its owner gave no target draws no beam to it.
        let Some(end) = end.filter(|end| end.is_finite()) else { return 0 };
        let each = segments as usize + 1;
        let mut drawn = 0;
        for particle in particles {
            let Seen { position, age, .. } = self.seen(particle);
            let t = age / particle.lifetime;
            let half_width = self.emitter.size.sample(t) * particle.size;
            if self.slot.level == VfxLevel::Stopped {
                self.slot.unseen.hold(position, half_width);
                self.slot.unseen.hold(end, half_width + jitter);
                continue;
            }
            if self.room < each {
                *self.dropped += each as u64;
                continue;
            }
            self.room -= each;
            let seed = seed_of(particle.key);
            points.reserve(each);
            for index in 0..=segments {
                let at = beam_point((position, end), index, segments, jitter, (seed, age));
                points.push(self.point(at, half_width, t, index == segments));
            }
            drawn += 1;
        }
        drawn
    }

    /// A strip's point at `position`, `half_width` either side of it facing the camera, its look by its curves at `t`.
    fn point(&self, position: Vec3, half_width: f32, t: f32, ends: bool) -> VfxRibbonPoint {
        let emitter = self.emitter;
        let color = emitter.color.sample_vec3(t);
        VfxRibbonPoint {
            base: position,
            tip: position,
            // The glow alone takes a tint (M6 N15): its core is a line of its own colour, as a trail's is.
            color: tinted(color, emitter.tinted, self.slot.tint),
            alpha: emitter.alpha.sample(t),
            core: color,
            core_position: 0.5,
            core_half_width: CORE_HALF_WIDTH,
            glow_reach: 0.5,
            additive: emitter.additive,
            soft: emitter.soft,
            half_width,
            ends,
            banded: emitter.light == Light::Banded,
        }
    }
}

/// The widest a ribbon's `width` curve makes it, as a share of its particles' sizes: what a stopped one reaches.
fn width_most(width: &Curve<f32>) -> f32 {
    width.0.iter().map(|&(_, value)| value).fold(0.0, f32::max)
}

/// The length of the path through `positions`, in order.
fn length(mut positions: impl Iterator<Item = Vec3>) -> f32 {
    let Some(mut previous) = positions.next() else { return 0.0 };
    positions.fold(0.0, |sum, position| {
        let stretch = position.distance(previous);
        previous = position;
        sum + stretch
    })
}

/// Where a particle with `key` starts in the noise's lattice: spread by the key's bits, which are a hash already
/// (M6 N3's keys), so a beam's shape is a pure function of its particle and its clock.
fn seed_of(key: u64) -> Vec3 {
    let part = |shift: u32| ((key >> shift) & 0xFFFF) as f32 / 65536.0;
    Vec3::new(part(0), part(16), part(32)) * SEED_SPAN
}

/// Point `index` of a beam of `segments` stretches from `from` to `to`, strayed across its line by up to `jitter`
/// meters by the curl of N2's noise (`forces::curl`), from `seed` at `clock` seconds of its particle's age, most at the
/// middle and none at either end. A pure function of its arguments.
pub(crate) fn beam_point(
    (from, to): (Vec3, Vec3),
    index: u32,
    segments: u32,
    jitter: f32,
    (seed, clock): (Vec3, f32),
) -> Vec3 {
    if index == 0 {
        return from;
    }
    if index >= segments {
        return to;
    }
    let s = index as f32 / segments as f32;
    let line = to - from;
    let straight = from + line * s;
    if jitter <= 0.0 {
        return straight;
    }
    let way = line.normalize_or_zero();
    let swirl = curl(seed + Vec3::new(index as f32 * CELLS_A_SEGMENT, clock * CRAWL, 0.0), 2);
    let across = (swirl - way * way.dot(swirl)).clamp_length_max(1.0);
    straight + across * (jitter * 4.0 * s * (1.0 - s))
}
