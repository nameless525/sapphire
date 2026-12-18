//! A zone laid out for an editor (M3 E5): each placement drawn on its own, as its shape's mesh, where the
//! document has it now.
//!
//! A game draws a zone's cells, which hold its placements merged ([`super::zone`]). An editor moves one
//! placement at a time, so it lays the zone out from the meshes a cook makes of each shape a zone places
//! (`sapphire_zone::Placement::shape_name`), each an ordinary entity with a [`RenderMesh`] and a
//! [`RenderTransform`]: a drag is a new transform on one entity, and reaches the renderer as one instance
//! delta, with nothing cooked, loaded or built. What it lays out is plain (a mesh and a transform each),
//! so nothing here knows documents. It lies at the world's origin, in the zone's own space.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use sapphire_assets::mesh::Mesh;
use sapphire_assets::{AssetId, Handle};
use sapphire_ecs::prelude::*;
use sapphire_math::Mat4;
use sapphire_platform::AppInitError;
use sapphire_render::Renderer;
use sapphire_rhi::GpuContext;
use sapphire_zone::Zone;

use super::{LOG_TARGET, Scene};
use crate::content::Content;
use crate::extract::{RenderMesh, RenderTransform};

/// One thing to lay out: a mesh of the zone's pack, and where it goes in the zone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LaidOut {
    pub mesh: AssetId,
    pub transform: Mat4,
}

/// What laying a zone out drew.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    /// The things laid out with nothing to draw, by their place in the list: their meshes aren't in the pack,
    /// since nothing has cooked them yet.
    pub missing: Vec<usize>,
    /// How many were spawned or given another mesh, rather than moved or left as they were.
    pub spawned: usize,
}

/// A zone laid out.
pub(super) struct ZoneLayout {
    pack: String,
    /// Whether its zone's world is on the stage ([`Scene::lay_out_whole_zone`]), and its zone, which keeps it
    /// loaded and which the grass ring follows the camera in.
    whole: bool,
    zone: Option<Handle<Zone>>,
    /// Each thing's entity, if its mesh loaded, with what it was laid out as.
    placed: Vec<(Option<Entity>, LaidOut)>,
    /// What keeps each mesh loaded.
    held: BTreeMap<AssetId, Handle<Mesh>>,
}

impl Scene {
    /// Lays out `things` from zone pack `pack`, mounting it and building what its meshes draw through if
    /// that's not done: what's there already of the same mesh, at the same place in the list, moves rather
    /// than spawning again, so a drag allocates and loads nothing. Another pack replaces it only
    /// once mounted.
    pub fn lay_out_zone(
        &mut self,
        content: &mut Content,
        pack: &str,
        things: &[LaidOut],
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Layout, AppInitError> {
        self.lay_out(content, pack, things, false, renderer, gpu)
    }

    /// [`Self::lay_out_zone`], with the pack's zone's world on the stage as a zone's load puts it (M6 H7, W14c,
    /// [`Content::mount_zone_layout`]): its water bodies and sea, its terrain, and its foliage, every cell's plants,
    /// with its grass ring about the camera. The editor's zone view, whose water views, wave edits and brush strokes
    /// (`Content::lay_layout_terrain`, behind `tools`) draw on them. A layout's world is taken again with the pack, at
    /// its first layout and after [`Self::close_layout`].
    pub fn lay_out_whole_zone(
        &mut self,
        content: &mut Content,
        pack: &str,
        things: &[LaidOut],
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Layout, AppInitError> {
        self.lay_out(content, pack, things, true, renderer, gpu)
    }

    /// The zone a whole layout stands ([`Self::lay_out_whole_zone`]), whose grass ring follows the camera.
    pub(super) fn layout_zone(&self) -> Option<&Handle<Zone>> {
        self.layout.as_ref().and_then(|layout| layout.zone.as_ref())
    }

    fn lay_out(
        &mut self,
        content: &mut Content,
        pack: &str,
        things: &[LaidOut],
        whole: bool,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Layout, AppInitError> {
        profiling::scope!("Scene::lay_out_zone");
        if self.layout.as_ref().is_none_or(|layout| layout.pack != pack || layout.whole != whole) {
            let zone = if whole {
                content.mount_zone_layout(pack, renderer, gpu)?
            } else {
                content.mount_zone_pack(pack, sapphire_render::PipelineInventory::default(), renderer)?;
                None
            };
            self.close_layout();
            if zone.is_none() {
                content.leave_zone_layout();
            }
            // A world laid out anew is a cut (M6 W14c): neither temporal AA nor a kept shadow cascade carries over.
            if whole {
                self.cut_view();
            }
            self.layout = Some(ZoneLayout {
                pack: pack.to_owned(),
                whole,
                zone,
                placed: Vec::new(),
                held: BTreeMap::new(),
            });
        }
        let layout = self.layout.as_mut().expect("laid out above");
        let world = self.ecs.world_mut();
        let mut report = Layout::default();
        let mut prune = things.len() < layout.placed.len();
        for gone in layout.placed.drain(things.len().min(layout.placed.len())..) {
            if let (Some(entity), _) = gone {
                world.despawn(entity);
            }
        }
        for (index, thing) in things.iter().enumerate() {
            let kept = layout.placed.get_mut(index).filter(|(_, was)| was.mesh == thing.mesh);
            if let Some((entity, was)) = kept {
                if let Some(entity) = *entity
                    && was.transform != thing.transform
                {
                    world.entity_mut(entity).insert(RenderTransform(thing.transform));
                }
                was.transform = thing.transform;
                if entity.is_none() {
                    report.missing.push(index);
                }
                continue;
            }
            report.spawned += 1;
            let held = match layout.held.entry(thing.mesh) {
                Entry::Occupied(_) => Ok(()),
                Entry::Vacant(entry) => content.hold::<Mesh>(thing.mesh, renderer, gpu).map(|handle| {
                    entry.insert(handle);
                }),
            };
            let entity = match held {
                Ok(()) => {
                    let (_, meshes) = content.streaming_parts();
                    let mesh = meshes(thing.mesh).expect("a mesh held is on the renderer");
                    Some(world.spawn((RenderTransform(thing.transform), RenderMesh(mesh))).id())
                }
                Err(error) => {
                    tracing::debug!(target: LOG_TARGET, mesh = %thing.mesh, %error, "nothing to lay out");
                    report.missing.push(index);
                    None
                }
            };
            match layout.placed.get_mut(index) {
                Some(slot) => {
                    if let (Some(old), _) = std::mem::replace(slot, (entity, *thing)) {
                        world.despawn(old);
                        prune = true;
                    }
                }
                None => layout.placed.push((entity, *thing)),
            }
        }
        if prune {
            // Only a removal or mesh change needs this pass. A drag still allocates nothing.
            let used: BTreeSet<_> = things.iter().map(|thing| thing.mesh).collect();
            layout.held.retain(|mesh, _| used.contains(mesh));
        }
        Ok(report)
    }

    /// Closes the placements and releases the layout's water, terrain and foliage, even if
    /// [`Self::close_layout`] already took the placements down for a pending cook.
    pub fn close_whole_layout(&mut self, content: &mut Content) {
        self.close_layout();
        content.leave_zone_layout();
        self.cut_view();
    }

    /// Takes the laid-out zone down. Its pack stays mounted, and its meshes go as nothing holds them; its world
    /// ([`Self::lay_out_whole_zone`]) stays on the stage until the next layout lets it go.
    pub fn close_layout(&mut self) {
        let Some(layout) = self.layout.take() else { return };
        let world = self.ecs.world_mut();
        for (entity, _) in layout.placed {
            if let Some(entity) = entity {
                world.despawn(entity);
            }
        }
    }
}
