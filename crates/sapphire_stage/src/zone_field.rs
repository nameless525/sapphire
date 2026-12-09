//! The zone on stage's plants in the renderer's foliage field (M6 G2b, spec §5.12 "Foliage"): its foliage's
//! kinds, and the cells its streamer placed on their way.
//!
//! - **The kinds** are the zone's `.sfoliage`, loaded with the zone ([`Content::begin_zone`]) or under a trip's
//!   prefetch, beside its look, and set on the renderer once a zone ([`Renderer::set_field_kinds`]): each kind's
//!   mesh, and a shadow for all but grass. A foliage names its kinds' meshes without depending on them (they're
//!   packed with it, as a zone's meshes are), so they're asked for once the foliage reads ([`ask_kind_meshes`]):
//!   under the load screen when the zone opens ([`ZoneField::ask_meshes`]), and beside a trip's coming look,
//!   whose zone isn't ready until they're in. The field holds them for as long as the zone is on stage: its tree
//!   kinds are the zone-resident set. The kinds are set once every mesh is on the renderer, again on a new
//!   renderer, and let go of when the zone closes or a trip arrives: the last zone's foliage, and its meshes,
//!   are held until the renderer's field no longer holds its kinds, which the first update after either clears
//!   if the next kinds can't be set at once, so the field never draws a mesh that's gone, nor the last zone's
//!   plants in the next.
//! - **The cells** are [`FieldCells`]: the streamer's `place_scatter` holds a cell's set as it activates, and
//!   [`Content::update`] hands them on, a cell's trees and cover whole and its grass within the tier's
//!   [`StreamBudget::grass_chunks`](sapphire_world::streaming::StreamBudget), once the kinds are set. Nothing
//!   goes before them: a cell the field doesn't know the kinds of waits.
//!
//! [`Content::begin_zone`]: crate::content::Content::begin_zone
//! [`Content::update`]: crate::content::Content::update

use sapphire_assets::mesh::Mesh;
use sapphire_assets::{AssetId, AssetServer, Handle, LoadPriority, LoadState};
use sapphire_render::{FieldChunk, FieldInstance, FieldKind, MeshHandle, Renderer};
use sapphire_world::field::{FieldCellStats, FieldCells, FieldChange};
use sapphire_zone::Foliage;
use sapphire_zone::foliage::ScatterInstance;

use crate::LOG_TARGET;

/// See the [module docs](self).
#[derive(Default)]
pub(crate) struct ZoneField {
    /// The zone on stage's foliage, if it has any.
    foliage: Option<Handle<Foliage>>,
    /// Its kinds' meshes, in its kinds' order, once asked for.
    meshes: Vec<Handle<Mesh>>,
    /// What the field was last given the kinds of, and their meshes, held until the next kinds are set.
    leaving: Option<(Handle<Foliage>, Vec<Handle<Mesh>>)>,
    /// The kinds are to be set on the renderer at the next update.
    kinds_wanted: bool,
    /// They're set: cells may go.
    kinds_set: bool,
    /// The renderer's field holds kinds this set, which a zone without foliage clears: one it didn't set (the
    /// sandbox's stand) is left alone.
    renderer_kinds: bool,
    pub(crate) cells: FieldCells,
    /// Grass chunks a frame, the streamer's.
    pub(crate) grass_chunks: u32,
}

impl ZoneField {
    /// Takes `foliage` as the zone on stage's, with its kinds' `meshes` if they're asked for already (a trip's),
    /// its kinds set at the next update, every cell held let go of: the zone opening, arriving or closing.
    pub(crate) fn take(&mut self, foliage: Option<Handle<Foliage>>, meshes: Vec<Handle<Mesh>>) {
        let last = std::mem::replace(&mut self.foliage, foliage);
        let meshes = std::mem::replace(&mut self.meshes, meshes);
        if self.leaving.is_none() {
            self.leaving = last.map(|last| (last, meshes));
        }
        self.cells.clear();
        self.kinds_wanted = true;
        self.kinds_set = false;
    }

    /// Sets the kinds again from the next update, and every cell after them: a new renderer.
    pub(crate) fn renderer_changed(&mut self) {
        self.kinds_wanted = true;
        self.kinds_set = false;
        self.renderer_kinds = false;
    }

    /// The foliage held and its kinds' meshes, for bringing them to a new renderer.
    pub(crate) fn foliage(&self) -> Option<(&Handle<Foliage>, &[Handle<Mesh>])> {
        self.foliage.as_ref().map(|foliage| (foliage, &self.meshes[..]))
    }

    /// Asks for the foliage's kinds' meshes at `priority`, once it reads and if they aren't asked for yet, and
    /// returns what's held: none while the foliage loads or for a zone without one.
    ///
    /// # Errors
    ///
    /// When a mesh isn't in any mounted pack.
    pub(crate) fn ask_meshes(
        &mut self,
        server: &mut AssetServer,
        priority: LoadPriority,
    ) -> Result<&[Handle<Mesh>], String> {
        if self.meshes.is_empty()
            && let Some(meshes) =
                self.foliage.as_ref().and_then(|foliage| ask_kind_meshes(server, foliage, priority))
        {
            self.meshes = meshes?;
        }
        Ok(&self.meshes)
    }

    /// Whether the zone's kinds are set in the field, or it has none to set: what a trip's arrival waits for, so
    /// its plants are drawn as the wipe lifts.
    pub(crate) fn kinds_in(&self) -> bool {
        !self.kinds_wanted
    }

    /// Whether every cell held is in the field, its grass whole, and none waits to come out. A zone without
    /// foliage, whose field this never gave kinds, has nothing to wait for, though its kinds are still to be
    /// cleared at the next update.
    pub(crate) fn settled(&self) -> bool {
        let nothing = self.foliage.is_none() && !self.renderer_kinds && self.cells.settled();
        nothing || (self.kinds_in() && (!self.kinds_set || self.cells.settled()))
    }

    /// What the cells held and did at the last update (rule R9).
    pub(crate) fn stats(&self) -> FieldCellStats {
        self.cells.stats()
    }

    /// A frame of it, after the uploads: the kinds set if they're wanted and in, then the cells' changes.
    pub(crate) fn update(
        &mut self,
        server: &mut AssetServer,
        mesh: impl Fn(AssetId) -> Option<MeshHandle>,
        renderer: &mut Renderer,
    ) {
        if self.kinds_wanted {
            // A foliage still loading waits, and so do its kinds' meshes until each is on the renderer; none, or
            // one that won't read or whose meshes won't load, clears the field.
            if self.foliage.as_ref().is_some_and(|foliage| server.state(foliage) == LoadState::Loading) {
                return;
            }
            let meshes = match self.ask_meshes(server, LoadPriority::High) {
                Ok(meshes) => meshes,
                Err(error) => {
                    tracing::warn!(target: LOG_TARGET, %error, "a zone's foliage meshes can't be asked for");
                    &[]
                }
            };
            let failed = meshes.iter().any(|handle| matches!(server.state(handle), LoadState::Failed(_)));
            if !failed && meshes.iter().any(|handle| mesh(handle.id()).is_none()) {
                // The last zone's plants go meanwhile, and with them what held its kinds' meshes.
                if std::mem::take(&mut self.renderer_kinds) {
                    let _ = renderer.set_field_kinds(&[]);
                }
                self.leaving = None;
                return;
            }
            let read = self.foliage.as_ref().and_then(|foliage| server.get(foliage)).filter(|_| !failed);
            let kinds = read.map_or_else(Vec::new, |foliage| {
                let kinds = foliage.kinds.iter().map(|kind| {
                    let id = kind.model.to_native().mesh();
                    mesh(id).map(|mesh| FieldKind {
                        mesh,
                        casts_shadows: !kind.grass,
                        ring_grass: kind.grass,
                    })
                });
                kinds.collect::<Option<Vec<_>>>().unwrap_or_else(|| {
                    tracing::warn!(target: LOG_TARGET, "a zone's foliage meshes aren't on the renderer");
                    Vec::new()
                })
            });
            let set = if kinds.is_empty() {
                // Setting none clears the field and forgets the cached cascades: only if this set some.
                if std::mem::take(&mut self.renderer_kinds) {
                    let _ = renderer.set_field_kinds(&[]);
                }
                false
            } else if let Err(error) = renderer.set_field_kinds(&kinds) {
                tracing::warn!(target: LOG_TARGET, %error, "the field didn't take a zone's foliage");
                let _ = renderer.set_field_kinds(&[]);
                self.renderer_kinds = false;
                false
            } else {
                self.renderer_kinds = true;
                true
            };
            self.cells.set_kinds(read.filter(|_| set));
            self.leaving = None;
            self.kinds_wanted = false;
            self.kinds_set = set;
        }
        if !self.kinds_set {
            return;
        }
        let mut instances = Vec::new();
        self.cells.flush(self.grass_chunks, |change| match change {
            FieldChange::Place { coord, chunks: held, plants } => {
                instances.clear();
                instances.extend(plants.iter().map(|&plant| field_instance(plant)));
                let chunks: Vec<FieldChunk<'_>> = (held.iter())
                    .map(|chunk| FieldChunk {
                        kind: chunk.kind,
                        roots_min: chunk.roots_min.into(),
                        roots_max: chunk.roots_max.into(),
                        instances: &instances[chunk.plants.clone()],
                    })
                    .collect();
                if let Err(error) = renderer.place_field_cell(coord, &chunks) {
                    tracing::warn!(target: LOG_TARGET, ?coord, %error, "the field didn't take a zone's cell");
                }
            }
            FieldChange::Remove { coord } => {
                renderer.remove_field_cell(coord);
            }
        });
    }
}

/// Asks for `foliage`'s kinds' meshes at `priority`, in its kinds' order: `None` while it doesn't read.
///
/// # Errors
///
/// When a mesh isn't in any mounted pack.
pub(crate) fn ask_kind_meshes(
    server: &mut AssetServer,
    foliage: &Handle<Foliage>,
    priority: LoadPriority,
) -> Option<Result<Vec<Handle<Mesh>>, String>> {
    let foliage = server.get(foliage)?;
    let ids: Vec<AssetId> = foliage.kinds.iter().map(|kind| kind.model.to_native().mesh()).collect();
    Some(
        ids.into_iter().map(|id| server.load_with(id, priority).map_err(|error| error.to_string())).collect(),
    )
}

/// A cooked plant as the field draws it: the same sixteen bytes.
fn field_instance(plant: ScatterInstance) -> FieldInstance {
    FieldInstance { position: plant.position, packed: plant.packed }
}
