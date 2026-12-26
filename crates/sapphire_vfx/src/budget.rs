//! Per-tier caps: a plain table, since this crate has no edge to the renderer's quality tiers. An
//! app picks a row from its active tier; `tiers.ron`'s `max_particles` is §3.4's count of GPU
//! particles, which are a later package, and far above what the CPU path should simulate.
//!
//! Each row also holds its tier's levels by distance ([`VfxLevels`], M6 N10): how far from the eye an effect's
//! particles thin and then stop drawing. Every cap of N0's world limits is here now: mesh particles' (256 / 192 /
//! 96 / 48) came with them (M6 N7), and effect lights' (4 / 4 / 2 / 0) with theirs (M6 N13).

/// How much effects may hold at once. Everything is sized from it when a [`VfxWorld`](crate::VfxWorld)
/// starts: past a cap the simulation counts what it dropped and keeps drawing, never growing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VfxBudget {
    /// Live particles, and so the most births a step does: what doesn't fit is only counted.
    pub max_particles: u32,
    /// Ribbon points a frame, after smoothing. A ribbon over the cap loses its oldest points.
    pub max_ribbon_points: u32,
    /// Effects playing.
    pub max_effects: u32,
    /// Trails recording at once. A sword trail takes one per blade.
    pub max_trails: u32,
    /// The smoothed points between two socket samples: 1 draws the samples as they are.
    pub trail_subdivisions: u32,
    /// Effect meshes a frame draws (M5 L5). Past it the lowest priority aren't drawn that frame, and are
    /// counted: a mesh is a whole draw, so this caps the effects' draws, not their pixels.
    pub max_meshes: u32,
    /// Mesh particles a frame draws (M6 N7, `Render::Mesh`): live particles drawn as generated shapes, apart from
    /// the mesh layers' cap. An effect draws all of its or none, for its whole life: at its first frame drawn, in the
    /// order the effects started, it's admitted if the most its mesh emitters keep alive fits in what the cap leaves
    /// after the effects admitted before it, and otherwise draws none, counted each frame.
    pub max_mesh_particles: u32,
    /// Ground decals a frame draws (M5 L7). Past it the lowest priority aren't drawn that frame, and are
    /// counted: a telegraph should outrank a scorch, so a crowded frame keeps its warnings.
    pub max_decals: u32,
    /// Effect meshes bending the picture a frame draws (M5 L6). Past it the lowest priority bend nothing that
    /// frame, and are counted. 0 writes none, so the renderer makes nothing of them: Mobile-Low's.
    pub max_distortions: u32,
    /// Whether a decal's edge is broken by its noise: off, a scorch draws a clean edge.
    pub decal_noise: bool,
    /// What a decal's fixed life is multiplied by, 0 to 1: under 1, scorches go sooner. A telegraph's life,
    /// till its strike, is never shortened. Worlds take a non-finite multiplier as 1.
    pub decal_life: f32,
    /// Whether a noise force runs only every other step of its owner's clock, over both steps' time (M6 N2's
    /// switch, should its measure find noise too dear at a tier's cap): its swirl then turns on twos, as an
    /// anime drawing does. Off on every row.
    pub noise_on_alternate_steps: bool,
    /// Events a step fires (M6 N3, [`ParticleEvent`](crate::ParticleEvent)): births, deaths and first meetings
    /// with the ground that start a sub-emitter's burst. Past it they're dropped and counted, never kept for a
    /// later step, so a step's cost has a bound however many particles die in it.
    pub max_events: u32,
    /// Stateless instances a frame writes (M6 N8b): playing copies of stateless emitters, whose particles the GPU
    /// draws from their seeds and ages. Past it the effects that started last write none that frame, counted. The
    /// renderer caps the particles they draw by its tier (`tiers.ron`'s `stateless_particles`).
    pub max_stateless: u32,
    /// Lights effects cast a frame (M6 N13, [`EffectLight`](crate::EffectLight)): N0's world limit, 4 / 4 / 2 / 0,
    /// on both worlds together, combat's first. Past it the dimmest and farthest from the eye cast none that frame,
    /// counted (`VfxStats::refused_lights`). 0 writes none: Mobile-Low's.
    pub max_lights: u32,
    /// Particles bending the picture a frame draws (M6 N13, [`Render::Bend`](crate::Render::Bend)), on both worlds
    /// together, combat's first: each a quad in the bends' pass, counted against "Particles, distortion". An effect
    /// holds its places whole, its most bending particles alive at once ([`Effect::most_bending`](crate::Effect)),
    /// from when it's admitted until it ends or has no bend left to fire or draw, in the order effects started, so
    /// its bends never pop out mid-life, but for one of the world's that an effect combat starts pushes out, whole,
    /// until there's room again (combat takes its places first). One with no room bends nothing, counted, until
    /// there's room for it whole: one holding more places than its tier's cap never bends there, and a smaller one
    /// that started later can take the room ahead of a bigger one waiting (first fit). The shipped library's bending
    /// effects each fit Mobile-High's 32. 0 writes none, so the renderer makes nothing of them: Mobile-Low's, as its
    /// mesh bends'.
    pub max_sprite_bends: u32,
    /// How far from the eye an effect's particles thin, then stop drawing (M6 N10), once its world is told where
    /// the eye is ([`VfxWorld::set_eye`](crate::VfxWorld::set_eye)).
    pub levels: VfxLevels,
}

/// How much of an effect's particles play, by its distance from the eye (M6 N10, [`VfxLevels`]): farther is greater.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VfxLevel {
    /// Every particle.
    #[default]
    Whole,
    /// Every second CPU birth, and every second stateless slot.
    Thinned,
    /// No CPU birth, no sub-emitter burst from its live particles, and no particle drawn.
    Stopped,
}

/// How far from the eye an effect's particles thin and then stop (M6 N10), measured from the nearest point of the
/// effect's bound (M6 E1's, [`VfxBound`](sapphire_look::VfxBound)) to the eye, in metres. Past `thin` an effect's CPU
/// emitters fire every second particle and its stateless instances draw every second slot; past `stop` its emitters
/// fire none and its particles, CPU and stateless, draw nothing. Coming back it takes its level again only
/// `hysteresis` metres inside each distance, so an effect on a line doesn't flicker between two. This includes particles
/// forming ribbons and beams, mesh particles and sprite bends. Weapon trails, independent mesh layers and their
/// distortion, and decals draw at every level under their own caps, so a telegraph remains visible. Presentation
/// alone: no simulation reads an effect's particles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VfxLevels {
    pub thin: f32,
    pub stop: f32,
    pub hysteresis: f32,
}

impl VfxLevels {
    /// Every effect whole, however far: a world's levels before its eye is set are these, whatever its row's.
    pub const WHOLE: Self = Self { thin: f32::INFINITY, stop: f32::INFINITY, hysteresis: 0.0 };

    /// The level an effect at `distance` from the eye plays at, coming from `level`: past a distance it goes
    /// farther at once; inside one by the hysteresis it comes back. A distance that isn't a number is near.
    #[must_use]
    pub fn next(&self, level: VfxLevel, distance: f32) -> VfxLevel {
        let distance = if distance.is_nan() { 0.0 } else { distance };
        let at = |distance: f32| {
            if distance > self.stop {
                VfxLevel::Stopped
            } else if distance > self.thin {
                VfxLevel::Thinned
            } else {
                VfxLevel::Whole
            }
        };
        let farther = at(distance);
        let nearer = at(distance + self.hysteresis);
        if farther > level {
            farther
        } else if nearer < level {
            nearer
        } else {
            level
        }
    }

    /// The level an effect starting at `distance` from the eye takes, with no level to come back from.
    #[must_use]
    pub fn first(&self, distance: f32) -> VfxLevel {
        self.next(VfxLevel::Whole, distance)
    }
}

impl VfxBudget {
    pub(crate) fn for_world(mut self) -> Self {
        self.decal_life = if self.decal_life.is_finite() { self.decal_life.clamp(0.0, 1.0) } else { 1.0 };
        self
    }

    /// A duel's worst moment (two sword trails, 200 sparks and 50 dust particles) fits every row,
    /// with room for a second hit landing on top of it. Combat's levels lie past a fight's framing (M6 N10): a far
    /// enemy's skills thin; effects on the party's own clocks never do ([`VfxWorld::set_eye`](crate::VfxWorld::set_eye)).
    pub const DESKTOP_HIGH: Self = Self {
        max_particles: 4096,
        max_ribbon_points: 2048,
        max_effects: 128,
        max_trails: 16,
        trail_subdivisions: 4,
        max_meshes: 32,
        max_mesh_particles: 256,
        max_decals: 24,
        max_distortions: 8,
        decal_noise: true,
        decal_life: 1.0,
        noise_on_alternate_steps: false,
        max_events: 64,
        max_stateless: 64,
        max_lights: 4,
        max_sprite_bends: 64,
        levels: VfxLevels { thin: 60.0, stop: 100.0, hysteresis: 4.0 },
    };
    pub const DESKTOP_LOW: Self = Self {
        max_particles: 2048,
        max_ribbon_points: 1024,
        max_effects: 96,
        max_trails: 12,
        trail_subdivisions: 3,
        max_meshes: 24,
        max_mesh_particles: 192,
        max_decals: 16,
        max_distortions: 8,
        decal_noise: true,
        decal_life: 1.0,
        noise_on_alternate_steps: false,
        max_events: 48,
        max_stateless: 48,
        max_lights: 4,
        max_sprite_bends: 64,
        levels: VfxLevels { thin: 50.0, stop: 80.0, hysteresis: 4.0 },
    };
    pub const MOBILE_HIGH: Self = Self {
        max_particles: 1024,
        max_ribbon_points: 768,
        max_effects: 64,
        max_trails: 8,
        trail_subdivisions: 3,
        max_meshes: 16,
        max_mesh_particles: 96,
        max_decals: 12,
        max_distortions: 4,
        decal_noise: true,
        decal_life: 1.0,
        noise_on_alternate_steps: false,
        max_events: 32,
        max_stateless: 32,
        max_lights: 2,
        max_sprite_bends: 32,
        levels: VfxLevels { thin: 40.0, stop: 65.0, hysteresis: 3.0 },
    };
    pub const MOBILE_LOW: Self = Self {
        max_particles: 512,
        max_ribbon_points: 384,
        max_effects: 48,
        max_trails: 6,
        trail_subdivisions: 2,
        max_meshes: 8,
        max_mesh_particles: 48,
        max_decals: 8,
        max_distortions: 0,
        decal_noise: false,
        decal_life: 0.6,
        noise_on_alternate_steps: false,
        max_events: 16,
        max_stateless: 16,
        max_lights: 0,
        max_sprite_bends: 0,
        levels: VfxLevels { thin: 30.0, stop: 50.0, hysteresis: 3.0 },
    };
}

/// The world's own effects' rows (M6 N9): a second [`VfxWorld`](crate::VfxWorld), on
/// [`OwnerId::WORLD`](crate::OwnerId::WORLD)'s clock, apart from combat's, with N0's proposed limits on its effects,
/// its CPU particles, its events a step and its stateless instances (M6 N8b: 128 / 96 / 64 / 32, twice combat's,
/// since ambience, weather and motes are the path's main readers); its other caps are the tier's combat row's. Its
/// levels by distance (M6 N10) are its own: a placed effect is scenery seen across a zone, so it thins farther out
/// than a far enemy's skill on the desktop tiers and as near on the phones, whose CPU particles are fewest.
impl VfxBudget {
    pub const WORLD_DESKTOP_HIGH: Self = Self {
        max_particles: 1024,
        max_effects: 64,
        max_events: 64,
        max_stateless: 128,
        levels: VfxLevels { thin: 80.0, stop: 140.0, hysteresis: 5.0 },
        ..Self::DESKTOP_HIGH
    };
    pub const WORLD_DESKTOP_LOW: Self = Self {
        max_particles: 768,
        max_effects: 48,
        max_events: 48,
        max_stateless: 96,
        levels: VfxLevels { thin: 60.0, stop: 110.0, hysteresis: 5.0 },
        ..Self::DESKTOP_LOW
    };
    pub const WORLD_MOBILE_HIGH: Self = Self {
        max_particles: 512,
        max_effects: 32,
        max_events: 32,
        max_stateless: 64,
        levels: VfxLevels { thin: 40.0, stop: 75.0, hysteresis: 4.0 },
        ..Self::MOBILE_HIGH
    };
    pub const WORLD_MOBILE_LOW: Self = Self {
        max_particles: 256,
        max_effects: 24,
        max_events: 16,
        max_stateless: 32,
        levels: VfxLevels { thin: 30.0, stop: 55.0, hysteresis: 3.0 },
        ..Self::MOBILE_LOW
    };
}

impl Default for VfxBudget {
    fn default() -> Self {
        Self::DESKTOP_LOW
    }
}
