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
//!   [`Content::update`] hands them on, a cell's trees and cover whole, once the kinds are set. Nothing goes
//!   before them: a cell the field doesn't know the kinds of waits.
//! - **The grass** is placed about the camera at run time ([`ZoneGrass`], M6 W15a): the zone's streaming
//!   follows the eye ([`ZoneField::follow_grass`]), which starts the tier's
//!   [`StreamBudget::grass_chunks`](sapphire_world::streaming::StreamBudget) a frame on the jobs pool, out to
//!   the tier's `foliage_field.grass_ring`, and a later update hands those done to the field with their cells
//!   (the next, waiting for them, where [`ZoneField::set_grass_waits`]). Its kinds are the field's ring grass
//!   ([`FieldKind::ring_grass`]).
//!
//! [`Content::begin_zone`]: crate::content::Content::begin_zone
//! [`Content::update`]: crate::content::Content::update

use sapphire_assets::mesh::Mesh;
use sapphire_assets::{AssetId, AssetServer, Handle, LoadPriority, LoadState, TextureAsset};
use sapphire_render::texture::GpuTexture;
use sapphire_render::{FieldChunk, FieldImpostor, FieldInstance, FieldKind, MeshHandle, Renderer};
use sapphire_world::field::{FieldCellStats, FieldCells, FieldChange};
use sapphire_zone::foliage::ScatterInstance;
use sapphire_zone::terrain::TerrainTile;
use sapphire_zone::{Foliage, Zone};

use crate::LOG_TARGET;
use crate::grass_ring::ZoneGrass;

/// See the [module docs](self).
#[derive(Default)]
pub(crate) struct ZoneField {
    /// The zone on stage's foliage, if it has any.
    foliage: Option<Handle<Foliage>>,
    /// Its kinds' meshes, in its kinds' order, once asked for.
    meshes: Vec<Handle<Mesh>>,
    /// Its tree kinds' impostor atlases' textures (M6 W16), albedo then surface, kind by kind, once asked for:
    /// whole textures, never split into streamed levels. One that isn't in any pack is left out, warned of once.
    atlases: Vec<Handle<TextureAsset>>,
    /// The atlases are asked for (or the coming look asked), so they're never asked for, or warned of, again.
    atlases_asked: bool,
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
    /// The zone's grass about the camera (M6 W15a).
    grass: ZoneGrass,
    /// The renderer's grass ring, in metres: 0 while its field draws nothing.
    grass_ring: f32,
    /// Each update waits for the grass still on the jobs pool ([`Self::set_grass_waits`]).
    grass_waits: bool,
    /// A zone is on stage, from its opening to its closing: its streamer places the cells, and no editor's
    /// preview may (M6 G2c).
    pub(crate) zone_on_stage: bool,
}

impl ZoneField {
    /// Takes `foliage` as the zone on stage's, with its kinds' `meshes` if they're asked for already (a trip's),
    /// its kinds set at the next update, every cell held let go of: the zone opening, arriving or closing.
    pub(crate) fn take(
        &mut self,
        foliage: Option<Handle<Foliage>>,
        meshes: Vec<Handle<Mesh>>,
        atlases: Option<Vec<Handle<TextureAsset>>>,
    ) {
        let last = std::mem::replace(&mut self.foliage, foliage);
        let meshes = std::mem::replace(&mut self.meshes, meshes);
        self.atlases_asked = atlases.is_some();
        self.atlases = atlases.unwrap_or_default();
        if self.leaving.is_none() {
            self.leaving = last.map(|last| (last, meshes));
        }
        self.cells.clear();
        self.grass.clear();
        self.kinds_wanted = true;
        self.kinds_set = false;
    }

    /// Whether each update waits for the grass chunks still on the jobs pool: [`ZoneGrass::set_waits`].
    pub(crate) fn set_grass_waits(&mut self, waits: bool) {
        self.grass_waits = waits;
        self.grass.set_waits(waits);
    }

    pub(crate) fn grass_waits(&self) -> bool {
        self.grass_waits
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

    /// The impostor atlases held (M6 W16), for bringing them to a new renderer with the meshes.
    pub(crate) fn atlases(&self) -> &[Handle<TextureAsset>] {
        &self.atlases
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

    /// Asks for the foliage's tree kinds' impostor atlases at `priority` (M6 W16), once it reads and if they
    /// aren't asked for yet, and returns what's held: none while the foliage loads, or for a zone without trees.
    /// One that isn't in any pack is warned of once and left out, so its kind alone draws its coarsest level.
    pub(crate) fn ask_atlases(
        &mut self,
        server: &mut AssetServer,
        priority: LoadPriority,
    ) -> &[Handle<TextureAsset>] {
        if !self.atlases_asked
            && let Some(atlases) =
                self.foliage.as_ref().and_then(|foliage| ask_atlases(server, foliage, priority))
        {
            self.atlases = atlases;
            self.atlases_asked = true;
        }
        &self.atlases
    }

    /// Whether the zone's kinds are set in the field, or it has none to set: what a trip's arrival waits for, so
    /// its plants are drawn as the wipe lifts.
    pub(crate) fn kinds_in(&self) -> bool {
        !self.kinds_wanted
    }

    /// Whether every cell held is in the field, every grass chunk inside the ring with it, and none waits to come
    /// out. A zone without foliage, whose field this never gave kinds, has nothing to wait for, though its kinds
    /// are still to be cleared at the next update.
    pub(crate) fn settled(&self) -> bool {
        let nothing = self.foliage.is_none() && !self.renderer_kinds && self.cells.settled();
        nothing || (self.kinds_in() && (!self.kinds_set || (self.cells.settled() && self.grass.settled())))
    }

    /// What the cells held and did at the last update, and the grass ring (rule R9).
    pub(crate) fn stats(&self) -> FieldCellStats {
        self.grass.stats(self.cells.stats())
    }

    /// Follows the eye at `eye`, in `zone`'s space (`[x, z]`), the zone's space `offset` from the world's, with
    /// the zone's grass ring (M6 W15a): the chunks past it let go of and this frame's started on the jobs pool,
    /// handed to the field at the next update. `tiles` are the zone's terrain's.
    pub(crate) fn follow_grass(
        &mut self,
        server: &AssetServer,
        zone: &Handle<Zone>,
        tiles: &[Handle<TerrainTile>],
        eye: [f32; 2],
        offset: [f32; 3],
    ) {
        let parts = (zone, self.foliage.as_ref(), tiles);
        let ring = (self.grass_ring, self.grass_chunks);
        self.grass.follow(server, parts, self.kinds_set, &mut self.cells, eye, offset, ring);
    }

    /// A frame of it, after the uploads: the kinds set if they're wanted and in, then the cells' changes.
    pub(crate) fn update<'t>(
        &mut self,
        server: &mut AssetServer,
        mesh: impl Fn(AssetId) -> Option<MeshHandle>,
        texture: impl Fn(AssetId) -> Option<&'t GpuTexture>,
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
            // Its trees' impostor atlases, on the renderer too (M6 W16); one that won't load leaves its kind
            // drawing its coarsest level.
            let atlases = self.ask_atlases(server, LoadPriority::High);
            // An atlas cooks whole, never as a tail and levels, so the view the field holds is the whole texture.
            let loading = |handle: &Handle<TextureAsset>| {
                !matches!(server.state(handle), LoadState::Failed(_)) && texture(handle.id()).is_none()
            };
            if !failed && atlases.iter().any(loading) {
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
                    let impostor = kind.impostor.as_ref().and_then(|atlas| {
                        let atlas = atlas.to_native();
                        let (albedo, surface) = (texture(atlas.albedo)?, texture(atlas.surface)?);
                        Some(FieldImpostor {
                            albedo: albedo.view().clone(),
                            surface: surface.view().clone(),
                            size: albedo.whole().width,
                            bytes: albedo.bytes() + surface.bytes(),
                        })
                    });
                    mesh(id).map(|mesh| FieldKind {
                        mesh,
                        casts_shadows: !kind.grass,
                        ring_grass: kind.grass,
                        impostor,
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
        let field = renderer.settings().foliage_field;
        self.grass_ring = if field.enabled { field.grass_ring as f32 } else { 0.0 };
        self.grass.take_placed(&mut self.cells);
        let mut instances = Vec::new();
        self.cells.flush(|change| match change {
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

/// Asks for a foliage's impostor atlases (M6 W16), each a whole texture, once it reads: a zone's load and a
/// trip's coming look ask for them with the kinds' meshes, once. One that isn't in any pack is warned of and left
/// out, and its kind alone draws its coarsest level.
pub(crate) fn ask_atlases(
    server: &mut AssetServer,
    foliage: &Handle<Foliage>,
    priority: LoadPriority,
) -> Option<Vec<Handle<TextureAsset>>> {
    let ids = server.get(foliage)?.impostor_textures();
    let asked = ids.into_iter().filter_map(|id| match server.load_with(id, priority) {
        Ok(handle) => Some(handle),
        Err(error) => {
            tracing::warn!(target: LOG_TARGET, %id, %error, "an impostor atlas can't be asked for: its kind draws its coarsest level");
            None
        }
    });
    Some(asked.collect())
}

/// A cooked plant as the field draws it: the same sixteen bytes.
fn field_instance(plant: ScatterInstance) -> FieldInstance {
    FieldInstance { position: plant.position, packed: plant.packed }
}
