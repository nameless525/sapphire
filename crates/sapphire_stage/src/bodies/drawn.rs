//! What a character is drawn with: the components everything drawn of it is read from.

use sapphire_ecs::prelude::*;
use sapphire_math::Affine3A;
use sapphire_world::light_rig::CharacterLightRig;

use crate::scene::Figure;

/// The pose a skinned or morphed [`RenderMesh`](crate::extract::RenderMesh) draws in this frame: its skinning
/// palette (one matrix per palette entry of the mesh, in the mesh's object space) and its morph weights (see
/// [`sapphire_render::SkinnedInstance`]). Written in place, and only when it changes, so its vectors never
/// reallocate and a pose that holds still isn't extracted again.
///
/// Anyone may make one, for something that holds it. A character's is written by [`finish()`](super::finish::finish).
/// Nothing stops one being put whole in its place, which is for what spawns or replaces a character, between frames.
#[derive(Component, Clone, Debug, Default, PartialEq)]
pub struct RenderPose {
    palette: Vec<Affine3A>,
    morph_weights: Vec<f32>,
}

impl RenderPose {
    #[must_use]
    pub fn new(palette: Vec<Affine3A>, morph_weights: Vec<f32>) -> Self {
        Self { palette, morph_weights }
    }

    #[must_use]
    pub fn palette(&self) -> &[Affine3A] {
        &self.palette
    }

    #[must_use]
    pub fn morph_weights(&self) -> &[f32] {
        &self.morph_weights
    }

    /// Takes all of another pose for the same mesh, in place, for a mesh that isn't a character and is posed by a
    /// system of its own. Allocates nothing.
    pub(crate) fn copy_from(&mut self, palette: &[Affine3A], morph_weights: &[f32]) {
        self.palette.copy_from_slice(palette);
        self.morph_weights.copy_from_slice(morph_weights);
    }

    /// Its palette and morph weights, for [`finish()`](super::finish::finish) to write.
    pub(super) fn parts_mut(&mut self) -> (&mut [Affine3A], &mut [f32]) {
        (&mut self.palette, &mut self.morph_weights)
    }
}

/// What a character is drawn with. Extraction watches the pose for changes, so [`finish()`](super::finish::finish) borrows it
/// mutably only when it has something to write.
pub struct Drawn<'a> {
    pub(super) render: Mut<'a, RenderPose>,
    pub(super) figure: Mut<'a, Figure>,
    pub(super) rig: Mut<'a, CharacterLightRig>,
}

impl<'a> Drawn<'a> {
    /// One character's components.
    #[must_use]
    pub fn new(
        render: Mut<'a, RenderPose>,
        figure: Mut<'a, Figure>,
        rig: Mut<'a, CharacterLightRig>,
    ) -> Self {
        Self { render, figure, rig }
    }

    /// Where its head and feet are, as last drawn until its frame is finished.
    #[must_use]
    pub fn figure(&self) -> &Figure {
        &self.figure
    }
}
