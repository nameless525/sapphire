//! The frame's effects as plain data (rule R4, spec §5.16): the sprites and ribbon points
//! `sapphire_vfx` resolves each frame and the renderer draws, and the shapes of the sprites' map,
//! generated in code. Beneath both, so neither depends on the other: the renderer never sees an
//! emitter, a curve or an owner's clock, and the simulation links no GPU code.
//!
//! - **Colors** are linear. A [`VfxLight::Emissive`] color is relative to the display: the renderer
//!   divides it by the frame's exposure, so 1.0 reaches post's tone curve as 1.0 at noon and at
//!   midnight, and a spark's core stays what its author set whatever the hour. A [`VfxLight::Lit`]
//!   color is an albedo the frame's ambient and key light fall on: dust is dim at night. A [`VfxLight::Banded`]
//!   one takes the key light in painted bands, with a rim where the light is behind it (M6 N5).
//! - **Blending** is premultiplied, with one number between its two ends: [`VfxSprite::additive`]
//!   is 1 for pure light over what's behind, 0 for a surface that covers it, and anything between
//!   for light with some body, which is what keeps a tinted edge readable over white plaster.
//!
//! The shapes' coverage is a pure function ([`VfxShape::coverage`]); the renderer rasterizes it
//! into a texture array at first use, so no third-party art is involved. Effect meshes ([`mesh`], M5
//! L5) are generated the same way: their shapes and patterns are functions too, and so are ground decals'
//! signed distance shapes ([`decal`], M5 L7). Stateless particles ([`stateless`], M6 N8a) are closed-form
//! functions of a seed and an age, here as the CPU reference the renderer's include mirrors. Footprints' stamps
//! ([`stamp`], M6 V7) are an atlas of shapes generated from signed distances.

pub mod decal;
pub mod mesh;
pub mod sheet;
pub mod stamp;
pub mod stateless;

use std::time::Duration;

use glam::{Vec2, Vec3};

pub use decal::VfxDecal;
pub use mesh::{VfxBend, VfxDistortion, VfxMesh, VfxMeshParticle};
pub use sheet::{DRAWINGS_PER_SECOND, VfxAtlasId, VfxSheet, VfxSheetFrame, VfxSheetTiming, drawing_time};
use stateless::{StatelessEmitter, StatelessInstance};

/// What a sprite shows: a layer of the generated map (see the module docs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VfxShape {
    /// A round dot, soft to its edge: dust, motes.
    #[default]
    SoftDot,
    /// A thin stroke along the quad's length, a point at its tail and a rounded head: sparks.
    Streak,
    /// A four-pointed star with concave sides and a crisp outline: a hit's flash.
    Star,
    /// A thin ring, crisp outside and soft inside: a hit's shock.
    Ring,
    /// A thick chevron pointing down the quad's length (to `v` = 0), crisp all round: a foe's blow on
    /// its way, over its head (M4 A5's cue marks).
    Chevron,
    /// A diamond's outline, crisp: a boss's phase turning (M4 A5's cue marks).
    Diamond,
    /// A leaf along the quad's length, its stalk toward `v` = 0, broad below its middle and pointed at its tip, a
    /// hairline down its middle: a leaf falling from a canopy (M6 G5).
    Leaf,
}

/// The share of their outlines under which two shapes read apart (M4 A5, [`VfxShape::overlap`]): less
/// than half, a judgement, so most of what either covers the other doesn't.
pub const SHAPES_APART: f32 = 0.5;

impl VfxShape {
    pub const ALL: [Self; 7] =
        [Self::SoftDot, Self::Streak, Self::Star, Self::Ring, Self::Chevron, Self::Diamond, Self::Leaf];

    /// Its layer of the map.
    pub const fn layer(self) -> u32 {
        self as u32
    }

    /// How much of their outlines two shapes share, from 0 to 1: the quad's points both cover over the
    /// points either does (each covering past half), on a 64 by 64 grid. Under
    /// [`SHAPES_APART`], two marks read apart by shape alone (M4 A5).
    #[must_use]
    pub fn overlap(self, other: Self) -> f32 {
        const SIDE: u32 = 64;
        let covers = |shape: Self, i: u32, j: u32| {
            shape.coverage((i as f32 + 0.5) / SIDE as f32, (j as f32 + 0.5) / SIDE as f32) > 0.5
        };
        let (mut both, mut either) = (0_u32, 0_u32);
        for j in 0..SIDE {
            for i in 0..SIDE {
                let (a, b) = (covers(self, i, j), covers(other, i, j));
                both += u32::from(a && b);
                either += u32::from(a || b);
            }
        }
        if either == 0 { 1.0 } else { both as f32 / either as f32 }
    }

    /// How much of the quad the shape covers at `(u, v)` in 0 to 1, a quad's whole width and
    /// length, its length along `v`: 0 at the quad's edges, so no quad shows its border.
    pub fn coverage(self, u: f32, v: f32) -> f32 {
        let (x, y) = (2.0 * u - 1.0, 2.0 * v - 1.0);
        let r = (x * x + y * y).sqrt();
        match self {
            Self::SoftDot => {
                let falloff = (1.0 - r * r).max(0.0);
                falloff * falloff
            }
            Self::Streak => {
                let across = (1.0 - x * x).max(0.0);
                // A long point toward the tail (v = 0), and a short round head.
                across * across * smoothstep(0.0, 0.8, v) * (1.0 - smoothstep(0.9, 1.0, v))
            }
            Self::Star => {
                // An astroid: √|x| + √|y| = 1, whose sides curve in to four sharp points. Its
                // outline is crisp, with a small glow at the center that bloom picks up.
                let astroid = x.abs().sqrt() + y.abs().sqrt();
                let body = 1.0 - smoothstep(0.82, 1.0, astroid);
                let center = (1.0 - (r / 0.45).powi(2)).max(0.0);
                body.max(center * center) * (1.0 - smoothstep(0.92, 1.0, r))
            }
            // A crisp outer edge, and a short fall inside it.
            Self::Ring => smoothstep(0.66, 0.9, r) * (1.0 - smoothstep(0.9, 0.95, r)),
            // Two strokes meeting at the bottom, as far from their line as the stroke's half width.
            Self::Chevron => {
                let reach = segment_distance((x.abs(), y), (0.0, -0.5), (0.72, 0.42));
                1.0 - smoothstep(0.16, 0.22, reach)
            }
            Self::Diamond => 1.0 - smoothstep(0.08, 0.14, (x.abs() + y.abs() - 0.72).abs()),
            Self::Leaf => {
                // Half its width along its length: none at either end, widest a little toward the stalk.
                let along = (1.0 - y * y).max(0.0);
                let half = 0.46 * along.sqrt() * (1.0 - 0.3 * y);
                let blade = 1.0 - smoothstep(half - 0.07, half, x.abs());
                let ends = 1.0 - smoothstep(0.84, 0.93, y.abs());
                let midrib = 1.0 - 0.3 * (1.0 - smoothstep(0.0, 0.04, x.abs())) * along;
                blade * ends * midrib
            }
        }
    }
}

/// How far `point` is from the segment from `a` to `b`.
fn segment_distance(point: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (along_x, along_y) = (b.0 - a.0, b.1 - a.1);
    let (to_x, to_y) = (point.0 - a.0, point.1 - a.1);
    let t = ((to_x * along_x + to_y * along_y) / (along_x * along_x + along_y * along_y)).clamp(0.0, 1.0);
    let (dx, dy) = (to_x - t * along_x, to_y - t * along_y);
    (dx * dx + dy * dy).sqrt()
}

fn smoothstep(start: f32, end: f32, x: f32) -> f32 {
    let t = ((x - start) / (end - start)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Where a sprite's light comes from (see the module docs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VfxLight {
    /// Its color is its own, relative to the display: sparks, flashes, trails.
    #[default]
    Emissive,
    /// Its color is an albedo under the frame's ambient and key light: dust.
    Lit,
    /// As [`Self::Lit`], its key light in bands rather than a smooth term (M6 N5): read as a ball facing the camera,
    /// it takes the key light in three hard steps by how far each point of it faces the light, each edge a pixel
    /// wide, so its terminator reads painted; and with the key light behind it, its coverage's edge is lit as a rim.
    Banded,
}

/// A light an effect casts on the world round it for a frame (M6 N13): a point light at its emitter's particles'
/// centre, which the renderer lights the scene by as it does the frame's own local lights, through the same
/// clusters on the desktops and per-object lists on the phones. Effects' own quads aren't lit by it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VfxPointLight {
    pub position: Vec3,
    /// Linear RGB.
    pub color: Vec3,
    pub intensity: f32,
    /// Meters at which it has faded to nothing.
    pub range: f32,
}

/// A particle that bends the picture behind it rather than adding light (M6 N13): a round quad facing the camera
/// that the renderer draws into the bends' offsets ([`VfxDistortion`]'s pass), by a soft dot's coverage, its
/// `alpha`, and for [`VfxBend::Shimmer`] the noise pattern read at `scroll`. Characters in front of it, and the
/// interface, never bend.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VfxSpriteBend {
    pub position: Vec3,
    /// Half its width in meters, and its turn about the way to the camera, radians.
    pub half_width: f32,
    pub rotation: f32,
    /// Where its shimmer reads the noise pattern, in repeats across the quad: moved as its particle ages.
    pub scroll: Vec2,
    pub alpha: f32,
    /// Over how many meters it fades into the surface behind it.
    pub soft: f32,
    pub bend: VfxBend,
    /// How far it moves the picture at full coverage, as a share of the frame's height, as a mesh's bend's.
    pub strength: f32,
}

/// A quad the renderer draws (rule R4).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VfxSprite {
    pub position: Vec3,
    /// The world direction the quad's length lies along, which it turns about to face the camera;
    /// any length. Zero faces the camera whole, turned by [`Self::rotation`].
    pub axis: Vec3,
    /// Radians about the view axis, where [`Self::axis`] is zero.
    pub rotation: f32,
    /// Half its width, meters.
    pub half_width: f32,
    /// Half its length, meters.
    pub half_length: f32,
    pub color: Vec3,
    /// Its opacity, over the shape's coverage.
    pub alpha: f32,
    /// How much of it is light added over what's behind (see the module docs): 0 to 1.
    pub additive: f32,
    /// Over how many meters it fades into the surface behind it, where the frame has depth to
    /// read (the renderer's `vfx` module).
    pub soft: f32,
    pub shape: VfxShape,
    pub light: VfxLight,
    /// The painted frame it shows in place of [`Self::shape`] (M6 N4b, [`sheet`]): its sheet's grey in bands under
    /// [`Self::color`], and [`Self::alpha`] as how far it has eroded rather than how faint it is. `None` shows the
    /// shape.
    pub sheet: Option<VfxSheetFrame>,
}

/// A point along a ribbon: two rails, and how the cross-section between them looks there. A
/// ribbon's points are consecutive in [`VfxFrame::ribbon_points`], oldest first, its last one
/// marked [`Self::ends`], and it draws as a strip from rail to rail, [emissive](VfxLight::Emissive) unless
/// [`Self::banded`].
///
/// Across the strip (0 at `base`, 1 at `tip`) a crisp bright band, the **core**, sits at
/// [`Self::core_position`], and a soft glow falls away from it over [`Self::glow_reach`].
///
/// A point whose [`Self::half_width`] is above 0 faces the camera (M6 N6: an emitter's ribbons and beams): its rails
/// are the renderer's to place, that far either side of `base` across the line its ribbon's points make there and the
/// way to the eye, as a sprite's corners are; its `tip` is unread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VfxRibbonPoint {
    pub base: Vec3,
    pub tip: Vec3,
    /// The glow's color.
    pub color: Vec3,
    /// Its opacity, over the cross-section's coverage.
    pub alpha: f32,
    /// The core's color.
    pub core: Vec3,
    /// Where the core's middle sits across the strip, 0 to 1.
    pub core_position: f32,
    /// Half the core's width, as a share of the strip's.
    pub core_half_width: f32,
    /// How far the glow reaches from the core, as a share of the strip's width.
    pub glow_reach: f32,
    /// As [`VfxSprite::additive`].
    pub additive: f32,
    /// As [`VfxSprite::soft`].
    pub soft: f32,
    /// 0 for rails as given (a trail's); above 0, how far the strip reaches either side of `base`, facing the camera
    /// (M6 N6).
    pub half_width: f32,
    /// The ribbon's last point: no strip joins it to the next.
    pub ends: bool,
    /// In [banded](VfxLight::Banded) light (M6 N6b: an emitter's strip in it), as a banded sprite is: `color` is an
    /// albedo the frame's ambient and key light fall on over the strip's coverage, its core and glow alike, read as a
    /// tube facing the camera, the key light in three hard steps across its width and a rim where the light is behind
    /// it; `core` is unread. A trail's never is.
    pub banded: bool,
}

impl VfxRibbonPoint {
    /// Whether it faces the camera (M6 N6, [`Self::half_width`]): its rails the renderer's to place.
    #[must_use]
    pub fn faces_camera(&self) -> bool {
        self.half_width > 0.0
    }

    /// It with its rails placed, if it faces the camera: `half_width` either side of `base`, across `along` (the way
    /// its ribbon runs there) and the way from it to `eye` ([`Self::side`]); where neither gives a way across, along
    /// X. A point with rails as given is itself.
    #[must_use]
    pub fn railed(&self, along: Vec3, eye: Vec3) -> Self {
        self.railed_across(self.side(along, eye).unwrap_or(Vec3::X))
    }

    /// The way across it a facing point's rails lie: across `along` and the way from it to `eye`, or, seen straight
    /// along its ribbon, across `along` and the world's up. `None` where it runs nowhere, or straight up while seen
    /// along it: the caller carries a neighbour's.
    #[must_use]
    pub fn side(&self, along: Vec3, eye: Vec3) -> Option<Vec3> {
        along.cross(eye - self.base).try_normalize().or_else(|| along.cross(Vec3::Y).try_normalize())
    }

    /// It with its rails `half_width` either side of `base` along `side` (a unit vector), if it faces the camera; a
    /// point with rails as given is itself.
    #[must_use]
    pub fn railed_across(&self, side: Vec3) -> Self {
        if !self.faces_camera() {
            return *self;
        }
        let reach = side * self.half_width;
        Self { base: self.base - reach, tip: self.base + reach, half_width: 0.0, ..*self }
    }
}

/// What the simulation holds and what it dropped (rule R9), carried with the frame so the
/// renderer's stats, and the overlay that shows them, need no edge to `sapphire_vfx`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VfxStats {
    /// Effects playing.
    pub effects: u32,
    /// Live particles.
    pub particles: u32,
    /// Ribbons drawn, and their points after smoothing: trails' and emitters' strips (M6 N6) both.
    pub ribbons: u32,
    pub ribbon_points: u32,
    /// Of them, the strips emitters drew (M6 N6): each ribbon emitter's one an effect, and each beam, and their
    /// points.
    pub strips: u32,
    pub strip_points: u32,
    /// Particles not spawned because the budget's cap was full, since the simulation began.
    pub dropped_particles: u64,
    /// Ribbon points not drawn because the budget's cap was full, since the simulation began. Each
    /// ribbon loses its oldest first.
    pub dropped_ribbon_points: u64,
    /// Effects not spawned because the budget's cap was full, since the simulation began.
    pub dropped_effects: u64,
    /// Effects that spawned without their trail because the budget's cap was full, since the
    /// simulation began.
    pub dropped_trails: u64,
    /// Effect meshes drawn (M5 L5).
    pub meshes: u32,
    /// Effect meshes not drawn because the budget's cap was full, the lowest priority first, since the
    /// simulation began.
    pub dropped_meshes: u64,
    /// Mesh particles written into the last frame (M6 N7): live particles of emitters that draw as meshes.
    pub mesh_particles: u32,
    /// Mesh particles not written because the budget's cap had no room for their effect when it was admitted, at its
    /// first frame, since the simulation began, once a frame each. A stopped effect's (M6 N10) are neither.
    pub dropped_mesh_particles: u64,
    /// Ground decals drawn (M5 L7).
    pub decals: u32,
    /// Ground decals not drawn because the budget's cap was full, the lowest priority first, since the
    /// simulation began.
    pub dropped_decals: u64,
    /// Effect meshes bending the picture (M5 L6).
    pub distortions: u32,
    /// Bending meshes not drawn because the budget's cap was full, the lowest priority first, since the
    /// simulation began.
    pub dropped_distortions: u64,
    /// Particles' events fired, each starting a sub-emitter's burst (M6 N3), since the simulation began. A stopped
    /// effect's particles fire none (M6 N10).
    pub events: u64,
    /// Events not fired because a step's cap was full, since the simulation began: never kept for a later step.
    pub dropped_events: u64,
    /// Sprites the last frame written held on a drawing clock (M6 N5, [`sheet::drawing_time`]): their emitters'
    /// look stepped on ones, twos or threes.
    pub stepped_sprites: u32,
    /// Stateless instances written into the frame (M6 N8b): the playing copies of stateless emitters the GPU draws.
    /// A world's own stats give its last frame's (M6 N10).
    pub stateless: u32,
    /// Stateless instances not written because the budget's cap was full, the effects that started last first,
    /// since the simulation began, once a frame each.
    pub dropped_stateless: u64,
    /// Events fired by the steps since the frame before this one was written (M6 N10): a frame's worth of what
    /// `VfxBudget::max_events` caps a step at, where [`Self::events`] is the total.
    pub frame_events: u32,
    /// Effects playing whose particles are thinned by their distance from the eye, and those whose particles stop
    /// drawing (M6 N10, `VfxLevel`), as of the last frame written: the rest of [`Self::effects`] play whole.
    pub thinned_effects: u32,
    pub stopped_effects: u32,
    /// Lights its effects cast in the last frame written (M6 N13, [`VfxFrame::lights`]), and those they would have
    /// cast that the tier's cap refused that frame, the dimmest and farthest.
    pub lights: u32,
    pub refused_lights: u32,
    /// Particles bending the picture in the last frame written (M6 N13, [`VfxFrame::sprite_bends`]), and those not
    /// drawn because the budget's cap had no room for their effect whole, since the simulation began.
    pub sprite_bends: u32,
    pub dropped_sprite_bends: u64,
    /// The places under the cap on particles' bends its effects held in the last frame written (M6 N13): each
    /// admitted effect's most bending particles alive at once, whether or not they're all alive yet. A world
    /// appending to the frame after it takes its room from what these leave.
    pub reserved_sprite_bends: u32,
    /// The app's measure of the last simulation step and frame write, against spec §3.2's budget
    /// (0.3 ms on Desktop-Low, 0.6 on Mobile-Low). Zero until an app measures it: the simulation
    /// can't read the clock itself (rule R2).
    pub simulation: Duration,
}

/// A box in the world round everything one live effect draws in a frame (M6 E1): its sprites' quads, its ribbon's
/// strip, its meshes, its decals' quads (their shapes grown by their edge noise and smoothing) and its bends, from
/// wherever the camera looks. Conservative, so a view it
/// misses sees none of that effect's pixels; it holds each thing as the renderer draws it, with the renderer's own
/// sanitizing, so it is no bigger than it must be either. The renderer tests it against the main view
/// (`VfxRenderStats::effects_culled`), and the effects' levels and budgets (M6 N10) measure by it.
///
/// Things the renderer drops, whose place isn't finite, grow it by nothing; a size that isn't finite grows it
/// without end, and a bound that isn't finite is never culled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VfxBound {
    pub min: Vec3,
    pub max: Vec3,
}

/// How far an effect mesh's shapes reach from their origin, in units of the mesh's largest scale: every
/// [`VfxMeshShape`](mesh::VfxMeshShape) lies inside a ball this big (its test holds every vertex to it).
const MESH_REACH: f32 = std::f32::consts::SQRT_2;

impl Default for VfxBound {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl VfxBound {
    /// Holds nothing: grown by a thing, it is that thing's box.
    pub const EMPTY: Self = Self { min: Vec3::INFINITY, max: Vec3::NEG_INFINITY };

    /// Whether it holds nothing: its effect draws nothing this frame.
    pub fn is_empty(&self) -> bool {
        !self.min.cmple(self.max).all()
    }

    /// Grows it to hold the ball of `reach` round `center`: by nothing where `center` isn't finite (the renderer
    /// draws nothing there), and without end where `reach` isn't finite.
    pub fn hold(&mut self, center: Vec3, reach: f32) {
        if !center.is_finite() {
            return;
        }
        let reach = if reach.is_nan() { f32::INFINITY } else { reach.abs() };
        self.min = self.min.min(center - reach);
        self.max = self.max.max(center + reach);
    }

    /// Grows it to hold `sprite`'s quad, however it turns to the camera: its corners lie its half width and half
    /// length apart from its middle, at most, as `vfx.wgsl` lays them out from the sizes the renderer keeps.
    pub fn hold_sprite(&mut self, sprite: &VfxSprite) {
        let (width, length) = (sprite.half_width.max(0.0), sprite.half_length.max(0.0));
        self.hold(sprite.position, width.hypot(length));
    }

    /// Grows it to hold `point`'s rails: a ribbon's strip joins its points' rails, so it lies inside their box. A point
    /// facing the camera (M6 N6) holds the ball of its half width round its `base`, wherever its rails turn.
    pub fn hold_ribbon_point(&mut self, point: &VfxRibbonPoint) {
        if point.faces_camera() {
            self.hold(point.base, point.half_width);
        } else if point.base.is_finite() && point.tip.is_finite() {
            self.hold(point.base, 0.0);
            self.hold(point.tip, 0.0);
        }
    }

    /// Grows it to hold `mesh`, bending or lighting, as its shape scaled, turned and placed.
    pub fn hold_mesh(&mut self, mesh: &VfxMesh) {
        // The renderer's sanitizing: no scale below 0, and NaN 0.
        let scale = mesh.scale.max(Vec3::ZERO).max_element();
        if mesh.rotation.is_finite() {
            self.hold(mesh.position, MESH_REACH * scale);
        }
    }

    /// Grows it to hold `particle`'s shape (M6 N7), as [`Self::hold_mesh`] does a mesh's.
    pub fn hold_mesh_particle(&mut self, particle: &VfxMeshParticle) {
        // The renderer's sanitizing: no scale below 0, and NaN 0.
        let scale = particle.scale.max(0.0);
        if particle.rotation.is_finite() {
            self.hold(particle.position, MESH_REACH * scale);
        }
    }

    /// Grows it to hold `decal`'s quad on the ground, turned any way about its place: its shape's bounds moved out
    /// by the most noise allowed and its smoothing's margin ([`decal::DECAL_NOISE_SHARE`],
    /// [`decal::DECAL_EDGE_MARGIN`] and its share, the renderer's own), as the renderer packs it. Everything the
    /// decal can show lies inside its quad, however far the view and however wide a pixel's footprint.
    pub fn hold_decal(&mut self, decal: &VfxDecal) {
        let (min, max) = decal.shape.bounds();
        let size = decal.shape.size().abs();
        let edge = decal::DECAL_NOISE_SHARE * size
            + decal::DECAL_EDGE_MARGIN.max(decal::DECAL_EDGE_MARGIN_SHARE * size);
        let corner = (min.abs().max(max.abs()) + Vec2::splat(edge)).length();
        if decal.rotation.is_finite() {
            self.hold(decal.position, corner);
        }
    }

    /// Grows it to hold every particle `instance` of `emitter` can show (M6 N8b): its wrap box about its centre grown by
    /// the largest quad, for one that wraps, else the ball of [`StatelessEmitter::reach`] about its place.
    pub fn hold_stateless(&mut self, emitter: &StatelessEmitter, instance: &StatelessInstance) {
        let wind = instance.wind();
        match emitter.wrap() {
            Some(half) => {
                let (_, quad) = emitter.extent(wind);
                let center = instance.wrap_center();
                if center.is_finite() {
                    self.min = self.min.min(center - half - quad);
                    self.max = self.max.max(center + half + quad);
                }
            }
            None => self.hold(instance.position(), emitter.reach(wind)),
        }
    }

    /// Whether it is finite: one that isn't is never culled.
    pub fn is_finite(&self) -> bool {
        self.min.is_finite() && self.max.is_finite()
    }
}

/// Which of [`VfxFrame::effects`] each of a frame's things belongs to (M6 E1), item for item: `sprites[i]` is the
/// place of `VfxFrame::sprites[i]`'s effect, and so on. A list whose owners aren't as long as it (one a caller
/// cleared or wrote by hand after the effects wrote it) is owned by no effect, and the renderer culls none of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VfxOwners {
    pub sprites: Vec<u16>,
    pub ribbon_points: Vec<u16>,
    pub meshes: Vec<u16>,
    pub decals: Vec<u16>,
    pub distortions: Vec<u16>,
    /// Stateless instances' (M6 N8b).
    pub stateless: Vec<u16>,
    /// Mesh particles' (M6 N7).
    pub mesh_particles: Vec<u16>,
    /// Particles' bends (M6 N13).
    pub sprite_bends: Vec<u16>,
}

impl VfxOwners {
    /// Empties it, keeping its vectors' capacity.
    pub fn clear(&mut self) {
        self.sprites.clear();
        self.ribbon_points.clear();
        self.meshes.clear();
        self.decals.clear();
        self.distortions.clear();
        self.stateless.clear();
        self.mesh_particles.clear();
        self.sprite_bends.clear();
    }

    /// The owners of a list `len` long, from `owners`: `None` where they aren't as long as it.
    pub fn of(owners: &[u16], len: usize) -> Option<&[u16]> {
        (owners.len() == len).then_some(owners)
    }
}

/// One frame's effects (rule R4): `FramePacket::vfx`. Empty costs the renderer nothing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VfxFrame {
    pub sprites: Vec<VfxSprite>,
    pub ribbon_points: Vec<VfxRibbonPoint>,
    /// Effect meshes (M5 L5), in the order their effects play.
    pub meshes: Vec<VfxMesh>,
    /// Ground decals (M5 L7), in the order their effects play.
    pub decals: Vec<VfxDecal>,
    /// Effect meshes bending the picture behind them (M5 L6), in the order their effects play. None costs the
    /// renderer nothing: no buffer, no pass.
    pub distortions: Vec<VfxDistortion>,
    /// The stateless emitters this frame's stateless instances play (M6 N8b), each once: an instance names its own
    /// by its place here ([`StatelessInstance::emitter`]). The renderer's table, written again each frame.
    pub stateless_emitters: Vec<VfxStatelessEmitter>,
    /// Stateless instances (M6 N8b), in the order their effects play: each a playing copy of one of
    /// [`Self::stateless_emitters`], its particles drawn on the GPU from its seed and its age alone. None costs the
    /// renderer nothing.
    pub stateless: Vec<StatelessInstance>,
    /// Mesh particles (M6 N7), in the order their effects started: each a live particle drawn as a generated shape.
    /// None costs the renderer nothing more than the meshes' part it already holds.
    pub mesh_particles: Vec<VfxMeshParticle>,
    /// The lights effects cast this frame (M6 N13), within the tier's cap on both worlds together: local lights the
    /// renderer adds after the packet's own. None costs nothing.
    pub lights: Vec<VfxPointLight>,
    /// Particles bending the picture behind them (M6 N13), in the order their effects play, drawn in the bends'
    /// pass after [`Self::distortions`]. None costs nothing.
    pub sprite_bends: Vec<VfxSpriteBend>,
    /// Each live effect's bound this frame (M6 E1), in the order the effects started: one an effect, empty where
    /// it draws nothing this frame. A frame written by hand may leave them out, and draws whole.
    pub effects: Vec<VfxBound>,
    /// Which of [`Self::effects`] each thing above belongs to (M6 E1).
    pub owners: VfxOwners,
    /// Where a second effects world's bounds start in [`Self::effects`] (M6 N10): the world's own effects, which
    /// `VfxWorld::append_frame` writes after combat's (M6 N9), so the renderer can count each world's pixels apart.
    /// `None` where one world wrote the frame, or none.
    pub appended_from: Option<u16>,
    pub stats: VfxStats,
}

impl VfxFrame {
    /// Empties it, keeping its vectors' capacity.
    pub fn clear(&mut self) {
        self.sprites.clear();
        self.ribbon_points.clear();
        self.meshes.clear();
        self.decals.clear();
        self.distortions.clear();
        self.stateless_emitters.clear();
        self.stateless.clear();
        self.mesh_particles.clear();
        self.lights.clear();
        self.sprite_bends.clear();
        self.effects.clear();
        self.owners.clear();
        self.appended_from = None;
        self.stats = VfxStats::default();
    }

    /// Grows each of [`Self::effects`] to hold everything [`Self::owners`] gives it (M6 E1): what an effects
    /// world calls once it has written the frame's things and their owners. A list whose owners aren't as long as
    /// it grows nothing, and an owner past the effects is passed over.
    pub fn bound_effects(&mut self) {
        let Self {
            sprites,
            ribbon_points,
            meshes,
            decals,
            distortions,
            sprite_bends,
            stateless_emitters,
            stateless,
            mesh_particles,
            effects,
            owners,
            ..
        } = self;
        fn grow<T>(effects: &mut [VfxBound], items: &[T], owners: &[u16], hold: impl Fn(&mut VfxBound, &T)) {
            let Some(owners) = VfxOwners::of(owners, items.len()) else { return };
            for (item, &owner) in items.iter().zip(owners) {
                if let Some(bound) = effects.get_mut(usize::from(owner)) {
                    hold(bound, item);
                }
            }
        }
        grow(effects, sprites, &owners.sprites, VfxBound::hold_sprite);
        grow(effects, ribbon_points, &owners.ribbon_points, VfxBound::hold_ribbon_point);
        grow(effects, meshes, &owners.meshes, VfxBound::hold_mesh);
        grow(effects, decals, &owners.decals, VfxBound::hold_decal);
        grow(effects, distortions, &owners.distortions, |bound, bend| bound.hold_mesh(&bend.mesh));
        grow(effects, mesh_particles, &owners.mesh_particles, VfxBound::hold_mesh_particle);
        grow(effects, sprite_bends, &owners.sprite_bends, |bound, bend| {
            // A quad turned any way about its middle reaches its corners.
            bound.hold(bend.position, bend.half_width * std::f32::consts::SQRT_2);
        });
        grow(effects, stateless, &owners.stateless, |bound, instance| {
            if let Some(emitter) = stateless_emitters.get(instance.emitter() as usize) {
                bound.hold_stateless(&emitter.emitter, instance);
            }
        });
    }

    /// Whether it draws nothing.
    pub fn is_empty(&self) -> bool {
        self.sprites.is_empty()
            && self.ribbon_points.is_empty()
            && self.meshes.is_empty()
            && self.decals.is_empty()
            && self.distortions.is_empty()
            && self.sprite_bends.is_empty()
            && self.stateless.is_empty()
            && self.mesh_particles.is_empty()
    }
}

/// A stateless emitter as a frame holds it (M6 N8b): its closed form, and the painted sheet its particles show in
/// place of its shape, where its library's atlas holds one (M6 N4b), each particle's frame by its own age on the GPU.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VfxStatelessEmitter {
    pub emitter: StatelessEmitter,
    pub sheet: Option<VfxSheet>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Samples at the quad's border: none may show.
    fn border() -> impl Iterator<Item = (f32, f32)> {
        (0..=64).flat_map(|i| {
            let t = i as f32 / 64.0;
            [(t, 0.0), (t, 1.0), (0.0, t), (1.0, t)]
        })
    }

    #[test]
    fn no_shape_shows_its_quads_border() {
        for shape in VfxShape::ALL {
            for (u, v) in border() {
                let coverage = shape.coverage(u, v);
                assert!(coverage < 0.005, "{shape:?} at ({u}, {v}): {coverage}");
            }
        }
    }

    #[test]
    fn coverage_stays_between_zero_and_one() {
        for shape in VfxShape::ALL {
            let mut most = 0.0_f32;
            for j in 0..128 {
                for i in 0..128 {
                    let coverage = shape.coverage((i as f32 + 0.5) / 128.0, (j as f32 + 0.5) / 128.0);
                    assert!((0.0..=1.0).contains(&coverage), "{shape:?}: {coverage}");
                    most = most.max(coverage);
                }
            }
            assert!(most > 0.95, "{shape:?} reaches {most}");
        }
    }

    #[test]
    fn the_dot_and_the_star_fill_their_centers_and_the_ring_leaves_its_empty() {
        assert_eq!(VfxShape::SoftDot.coverage(0.5, 0.5), 1.0);
        assert_eq!(VfxShape::Star.coverage(0.5, 0.5), 1.0);
        assert_eq!(VfxShape::Ring.coverage(0.5, 0.5), 0.0);
        assert!(VfxShape::Ring.coverage(0.93, 0.5) > 0.9, "on the ring's crest");
    }

    #[test]
    fn the_chevron_points_down_its_length() {
        let (tip, notch) = (VfxShape::Chevron.coverage(0.5, 0.25), VfxShape::Chevron.coverage(0.5, 0.75));
        assert!(tip > 0.9 && notch < 0.1, "tip {tip}, above it {notch}");
        assert!(VfxShape::Diamond.coverage(0.5, 0.5) < 0.1, "a diamond is an outline");
    }

    /// The cue marks (M4 A5) are told apart by outline alone, whatever their colour: of what either of
    /// two covers, they share under half.
    #[test]
    fn the_cue_marks_share_less_than_half_their_outlines() {
        let marks = [VfxShape::Star, VfxShape::Chevron, VfxShape::Diamond];
        for (index, &a) in marks.iter().enumerate() {
            for &b in &marks[index + 1..] {
                let overlap = a.overlap(b);
                assert!(overlap < SHAPES_APART, "{a:?} and {b:?} share {overlap}");
            }
            assert_eq!(a.overlap(a), 1.0);
        }
    }

    /// M6 G5: a leaf is a blade along its length, broader toward its stalk than its tip, with its midrib lighter.
    #[test]
    fn a_leaf_lies_along_its_length_broader_at_its_stalk() {
        let (blade, across) = (VfxShape::Leaf.coverage(0.6, 0.5), VfxShape::Leaf.coverage(0.9, 0.5));
        assert!(blade > 0.9 && across < 0.1, "blade {blade}, past its edge {across}");
        let width =
            |v: f32| (0..64).filter(|&i| VfxShape::Leaf.coverage((i as f32 + 0.5) / 64.0, v) > 0.5).count();
        assert!(width(0.3) > width(0.7), "stalk side {} against tip side {}", width(0.3), width(0.7));
        assert!(VfxShape::Leaf.coverage(0.5, 0.5) < VfxShape::Leaf.coverage(0.6, 0.5), "the midrib reads");
    }

    #[test]
    fn the_star_points_along_its_axes_not_its_diagonals() {
        let (axis, diagonal) = (VfxShape::Star.coverage(0.85, 0.5), VfxShape::Star.coverage(0.75, 0.75));
        assert!(axis > 0.9 && diagonal < 0.1, "axis {axis}, diagonal {diagonal}");
    }

    #[test]
    fn a_streak_lies_along_its_length_with_its_head_forward() {
        let (along, across) = (VfxShape::Streak.coverage(0.5, 0.8), VfxShape::Streak.coverage(0.95, 0.8));
        assert!(along > 0.9 && across < 0.1, "along {along}, across {across}");
        assert!(
            VfxShape::Streak.coverage(0.5, 0.2) < VfxShape::Streak.coverage(0.5, 0.8),
            "the tail is thinner"
        );
    }

    #[test]
    fn layers_are_the_shapes_places() {
        for (index, shape) in VfxShape::ALL.into_iter().enumerate() {
            assert_eq!(shape.layer(), index as u32);
        }
    }

    fn sprite(position: Vec3, half_width: f32, half_length: f32) -> VfxSprite {
        VfxSprite {
            position,
            axis: Vec3::ZERO,
            rotation: 0.0,
            half_width,
            half_length,
            color: Vec3::ONE,
            alpha: 1.0,
            additive: 1.0,
            soft: 0.0,
            shape: VfxShape::SoftDot,
            light: VfxLight::Emissive,
            sheet: None,
        }
    }

    fn holds(bound: &VfxBound, point: Vec3) -> bool {
        point.cmpge(bound.min).all() && point.cmple(bound.max).all()
    }

    /// M6 E1: every vertex of every effect mesh's shape lies inside the reach a bound grows a mesh by.
    #[test]
    fn every_mesh_shape_lies_inside_its_reach() {
        for shape in mesh::VfxMeshShape::ALL {
            for vertex in shape.geometry().vertices {
                let reach = Vec3::from(vertex.position).length();
                assert!(reach <= MESH_REACH, "{shape:?}: {reach}");
            }
        }
    }

    /// M6 E1: a sprite's quad, turned any way about its middle and stretched along any axis, as `vfx.wgsl` lays its
    /// corners out, lies inside its bound; its edges at the bound's edges.
    #[test]
    fn a_bound_holds_a_sprite_however_it_turns() {
        let at = Vec3::new(3.0, 1.0, -2.0);
        let mut bound = VfxBound::EMPTY;
        bound.hold_sprite(&sprite(at, 0.3, 0.4));
        assert!((bound.max - at - Vec3::splat(0.5)).abs().max_element() < 1e-6, "{bound:?}");
        for step in 0..64 {
            let angle = step as f32 * std::f32::consts::TAU / 64.0;
            let (sin, cos) = angle.sin_cos();
            let (side, along) = (Vec3::new(cos, sin, 0.0), Vec3::new(-sin * 0.6, cos * 0.6, 0.8));
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let corner = at + side * 0.3 * x + along * 0.4 * y;
                assert!(holds(&bound, corner), "{corner} at {angle}");
            }
        }
        // As the renderer keeps them: a negative or NaN size is 0, an infinite one without end.
        let mut nothing = VfxBound::EMPTY;
        nothing.hold_sprite(&sprite(at, f32::NAN, -1.0));
        assert_eq!((nothing.min, nothing.max), (at, at));
        let mut endless = VfxBound::EMPTY;
        endless.hold_sprite(&sprite(at, f32::INFINITY, 0.0));
        assert!(!endless.is_finite() && !endless.is_empty());
        let mut dropped = VfxBound::EMPTY;
        dropped.hold_sprite(&sprite(Vec3::new(f32::NAN, 0.0, 0.0), 1.0, 1.0));
        assert!(dropped.is_empty(), "a sprite the renderer drops grows nothing");
    }

    /// M6 E1: a frame's effects are bound by their own things alone, by their owners, and a list whose owners
    /// don't match it bounds nothing.
    #[test]
    fn a_frame_bounds_each_effect_by_its_owners() {
        let mut frame = VfxFrame::default();
        frame.sprites.extend([
            sprite(Vec3::ZERO, 0.5, 0.5),
            sprite(Vec3::new(10.0, 0.0, 0.0), 0.5, 0.5),
            sprite(Vec3::new(0.0, 0.0, 2.0), 0.5, 0.5),
        ]);
        frame.owners.sprites.extend([0, 1, 0]);
        let decal = VfxDecal {
            shape: decal::VfxDecalShape::Disc { radius: 1.0 },
            position: Vec3::new(10.0, 0.0, 5.0),
            rotation: glam::Quat::IDENTITY,
            color: Vec3::ONE,
            alpha: 1.0,
            blend: decal::VfxDecalBlend::Light,
            fill: 1.0,
            outline: 0.0,
            body: 1.0,
            noise: 0.0,
        };
        frame.decals.push(decal);
        frame.owners.decals.push(1);
        frame.effects.extend([VfxBound::EMPTY; 3]);
        frame.bound_effects();
        let [near, far, idle] = [frame.effects[0], frame.effects[1], frame.effects[2]];
        assert!(holds(&near, Vec3::new(0.0, 0.0, 2.5)) && !holds(&near, Vec3::new(9.0, 0.0, 0.0)));
        assert!(holds(&far, Vec3::new(10.0, 0.0, 6.0)) && !holds(&far, Vec3::ZERO));
        assert!(holds(&far, Vec3::new(10.0, 0.0, 6.3)), "the decal's quad, past its edge");
        assert!(idle.is_empty(), "an effect drawing nothing has an empty bound");
        // A caller that clears a list after the effects wrote it leaves its owners behind: they bound nothing.
        frame.decals.clear();
        frame.effects.fill(VfxBound::EMPTY);
        frame.bound_effects();
        assert!(!holds(&frame.effects[1], Vec3::new(10.0, 0.0, 6.0)));
        frame.clear();
        assert!(frame.effects.is_empty() && frame.owners == VfxOwners::default());
    }

    /// M6 E1: one thing of each kind, its effect's bound worked out by hand: a sprite's reach is the hypotenuse of
    /// its half sizes, a ribbon point's box its rails', a mesh's √2 times its largest scale (a bend's the same), and a
    /// decal's its quad's corner, the shape's half size grown by a quarter of its size and its margin. A short bound,
    /// or a thing bound to another's effect, fails.
    #[test]
    fn each_kind_bounds_its_effect_by_its_worked_extent() {
        use glam::Vec2;
        use std::f32::consts::SQRT_2;
        let mesh = |position: Vec3, scale: Vec3| VfxMesh {
            shape: mesh::VfxMeshShape::Card,
            position,
            rotation: glam::Quat::from_rotation_y(0.7),
            scale,
            color: Vec3::ONE,
            alpha: 1.0,
            additive: 1.0,
            soft: 0.0,
            fog: 1.0,
            pattern: mesh::VfxPattern::Solid,
            tiling: Vec2::ONE,
            scroll: Vec2::ZERO,
            erosion: None,
            flipbook: None,
        };
        let mut frame = VfxFrame::default();
        frame.sprites.push(sprite(Vec3::ZERO, 0.3, 0.4));
        frame.ribbon_points.push(VfxRibbonPoint {
            base: Vec3::new(20.0, 0.0, 0.0),
            tip: Vec3::new(20.5, 2.0, 1.0),
            color: Vec3::ONE,
            alpha: 1.0,
            core: Vec3::ONE,
            core_position: 0.5,
            core_half_width: 0.1,
            glow_reach: 0.2,
            additive: 1.0,
            soft: 0.0,
            half_width: 0.0,
            ends: true,
            banded: false,
        });
        frame.meshes.push(mesh(Vec3::new(40.0, 0.0, 0.0), Vec3::new(2.0, 1.0, 0.5)));
        frame.decals.push(VfxDecal {
            shape: decal::VfxDecalShape::Disc { radius: 1.0 },
            position: Vec3::new(60.0, 0.0, 0.0),
            rotation: glam::Quat::IDENTITY,
            color: Vec3::ONE,
            alpha: 1.0,
            blend: decal::VfxDecalBlend::Light,
            fill: 1.0,
            outline: 0.0,
            body: 1.0,
            noise: 0.5,
        });
        frame.distortions.push(VfxDistortion {
            mesh: mesh(Vec3::new(80.0, 0.0, 0.0), Vec3::ONE),
            bend: VfxBend::Outward,
            strength: 0.5,
        });
        frame.owners.sprites.push(0);
        frame.owners.ribbon_points.push(1);
        frame.owners.meshes.push(2);
        frame.owners.decals.push(3);
        frame.owners.distortions.push(4);
        frame.effects.extend([VfxBound::EMPTY; 5]);
        frame.bound_effects();
        // A disc of radius 1 is 2 across: its edge moves out by 0.25 × 2 = 0.5 and 0.02 × 2 = 0.04, so its quad's
        // corner is 1.54 × √2 from its middle.
        let worked = [
            (Vec3::splat(-0.5), Vec3::splat(0.5)),
            (Vec3::new(20.0, 0.0, 0.0), Vec3::new(20.5, 2.0, 1.0)),
            (Vec3::new(40.0, 0.0, 0.0) - 2.0 * SQRT_2, Vec3::new(40.0, 0.0, 0.0) + 2.0 * SQRT_2),
            (Vec3::new(60.0, 0.0, 0.0) - 1.54 * SQRT_2, Vec3::new(60.0, 0.0, 0.0) + 1.54 * SQRT_2),
            (Vec3::new(80.0, 0.0, 0.0) - SQRT_2, Vec3::new(80.0, 0.0, 0.0) + SQRT_2),
        ];
        for (kind, (bound, (min, max))) in frame.effects.iter().zip(worked).enumerate() {
            let off = (bound.min - min).abs().max((bound.max - max).abs()).max_element();
            assert!(off < 1e-5, "kind {kind}: {bound:?} against {min} to {max}");
        }
    }

    /// M6 N6: a point that faces the camera takes its rails across the way its ribbon runs and the way to the eye,
    /// `half_width` either side of it; seen straight along its ribbon, across the world's up; a railed point is
    /// itself. Its effect's bound holds its rails wherever the eye is: a ball of `half_width` round it.
    #[test]
    fn a_facing_point_takes_its_rails_across_its_ribbon_and_the_eye() {
        let point = VfxRibbonPoint {
            base: Vec3::new(1.0, 2.0, 3.0),
            tip: Vec3::new(1.0, 2.0, 3.0),
            color: Vec3::ONE,
            alpha: 1.0,
            core: Vec3::ONE,
            core_position: 0.5,
            core_half_width: 0.18,
            glow_reach: 0.5,
            additive: 1.0,
            soft: 0.0,
            half_width: 0.25,
            ends: false,
            banded: false,
        };
        assert!(point.faces_camera());
        // Running along X, the eye up Z: its rails across Y.
        let railed = point.railed(Vec3::X, point.base + Vec3::new(0.0, 0.0, 10.0));
        assert!(!railed.faces_camera() && railed.railed(Vec3::Y, Vec3::ZERO) == railed);
        assert!((railed.base - Vec3::new(1.0, 2.25, 3.0)).length() < 1e-6, "{railed:?}");
        assert!((railed.tip - Vec3::new(1.0, 1.75, 3.0)).length() < 1e-6, "{railed:?}");
        // Seen along its ribbon: across the world's up.
        let end_on = point.railed(Vec3::Z, point.base + Vec3::new(0.0, 0.0, 10.0));
        assert!(((end_on.tip - end_on.base).normalize().dot(Vec3::X)).abs() > 0.999, "{end_on:?}");
        assert!(((end_on.tip - end_on.base).length() - 0.5).abs() < 1e-6);
        // Nowhere to run: along X.
        let alone = point.railed(Vec3::ZERO, Vec3::ZERO);
        assert!(((alone.tip - alone.base).normalize().dot(Vec3::X)).abs() > 0.999);
        let mut frame = VfxFrame::default();
        frame.ribbon_points.push(point);
        frame.owners.ribbon_points.push(0);
        frame.effects.push(VfxBound::EMPTY);
        frame.bound_effects();
        let bound = frame.effects[0];
        for tip in [Vec3::ZERO, Vec3::NAN] {
            let mut other = VfxBound::EMPTY;
            other.hold_ribbon_point(&VfxRibbonPoint { tip, ..point });
            assert_eq!(bound, other);
        }
        for eye in [Vec3::new(0.0, 0.0, 10.0), Vec3::new(10.0, 4.0, -2.0), Vec3::new(1.0, 30.0, 3.0)] {
            for along in [Vec3::X, Vec3::new(0.3, 1.0, -0.2)] {
                let railed = point.railed(along, eye);
                for rail in [railed.base, railed.tip] {
                    assert!(
                        rail.cmpge(bound.min - 1e-5).all() && rail.cmple(bound.max + 1e-5).all(),
                        "{rail}"
                    );
                }
            }
        }
    }

    #[test]
    fn clearing_keeps_capacity_and_is_empty() {
        let mut frame = VfxFrame::default();
        assert!(frame.is_empty());
        frame.sprites.reserve(8);
        frame.stats.particles = 3;
        frame.clear();
        assert!(frame.is_empty() && frame.sprites.capacity() >= 8);
        assert_eq!(frame.stats, VfxStats::default());
    }
}
