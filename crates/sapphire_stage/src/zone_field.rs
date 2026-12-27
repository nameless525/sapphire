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
//! - **The impostor atlases** (M6 W16) come with the kinds, from the tier's top (M6 W16b, [`atlas_top`]): on a tier
//!   that takes them whole each is held in the stage's texture levels as a material holds a texture in a slot that
//!   never streams, so the level the desktop cook splits off above its tail loads and the texture rises to it; on
//!   Desktop-Low none is, and the level is never read. The kinds take each atlas as it is on the renderer, a tail
//!   until its level rises, and the field is given the kinds' atlases again whenever a texture rises or lowers (a
//!   tier change, or a level landing: [`Renderer::set_field_atlases`]).
//! - **The cells** are [`FieldCells`]: the streamer's `place_scatter` holds a cell's set as it activates, and
//!   [`Content::update`] hands them on, a cell's trees and cover whole, once the kinds are set. Nothing goes
//!   before them: a cell the field doesn't know the kinds of waits.
//! - **The grass** is placed about the camera at run time ([`ZoneGrass`], M6 W15a): the zone's streaming
//!   follows the eye ([`ZoneField::follow_grass`]), which starts the tier's
//!   [`StreamBudget::grass_chunks`](sapphire_world::streaming::StreamBudget) a frame on the jobs pool, out to
//!   the tier's `foliage_field.grass_ring`, and a later update hands those done to the field with their cells
//!   (the next, waiting for them, where [`ZoneField::set_grass_waits`]). Its kinds are the field's ring grass
//!   ([`FieldKind::ring_grass`]).
//! - **What falls** (M6 G5): the kinds that shed, each with its canopy's box (its mesh's canopy proxy's, taken as
//!   the mesh uploads, [`canopy_bounds`]) and its mesh's, which the scene's shedding is laid with
//!   ([`ZoneField::shed_kinds`]) beside the cells' trees.
//! - **The interaction buffer** starts over at the first update after a zone opens, arrives or closes
//!   ([`Renderer::reset_interaction_buffer`], M6 V8a): grass's trail and deep snow's press at rest, whatever
//!   foliage either zone holds.
//!
//! [`Content::begin_zone`]: crate::content::Content::begin_zone
//! [`Content::update`]: crate::content::Content::update

use sapphire_assets::mesh::{ArchivedMesh, Bounds, Mesh};
use sapphire_assets::texture::AtlasTop;
use sapphire_assets::texture_level::TextureLevel;
use sapphire_assets::{AssetId, AssetServer, Handle, LoadPriority, LoadState, TextureAsset};
use sapphire_math::Vec3;
use sapphire_render::quality::TierId;
use sapphire_render::texture::GpuTexture;
use sapphire_render::{FieldChunk, FieldImpostor, FieldInstance, FieldKind, MeshHandle, Renderer};
use sapphire_world::field::{CellChunk, FieldCellStats, FieldCells, FieldChange};
use sapphire_world::shed::ShedKind;
use sapphire_zone::foliage::ScatterInstance;
use sapphire_zone::terrain::TerrainTile;
use sapphire_zone::{Foliage, ScatterSet, Zone};

use crate::LOG_TARGET;
use crate::grass_ring::{Ring, ZoneGrass};
use crate::texture_levels::TextureLevels;

/// See the [module docs](self).
#[derive(Default)]
pub(crate) struct ZoneField {
    /// The zone on stage's foliage, if it has any.
    foliage: Option<Handle<Foliage>>,
    /// Its kinds were left out as one of their meshes failed to load.
    meshes_failed: bool,
    /// [`AssetServer::pack_changes`] when no pack held one of them, so they're asked for again once a pack changes.
    meshes_absent: Option<u64>,
    /// The generation of it its kinds are taken from, and whether that one failed, from the first update that holds it
    /// ([`Self::follow_foliage`]): a good one after a failed first load has the same generation.
    foliage_version: Option<(u32, bool)>,
    /// Its kinds' meshes, in its kinds' order, once asked for.
    meshes: Vec<Handle<Mesh>>,
    /// Its tree kinds' impostor atlases' textures (M6 W16), albedo then surface, kind by kind, once asked for: each
    /// its tail, under the level the desktop cook splits off (M6 W16b). One that isn't in any pack is left out,
    /// warned of once.
    atlases: Vec<Handle<TextureAsset>>,
    /// The atlases are asked for (or the coming look asked), so they're not asked for, or warned of, again until a
    /// pack changes ([`Self::atlas_mended`]).
    atlases_asked: bool,
    /// [`AssetServer::pack_changes`] as the kinds were set, or their missing atlases were last asked for again: `None`
    /// where a pack that came between their asking and the kinds' setting holds one.
    atlases_tried: Option<u64>,
    /// The tier's top of the atlases (M6 W16b, [`atlas_top`]).
    top: AtlasTop,
    /// The atlases this holds whole in the stage's texture levels ([`Self::hold_atlases`]).
    held_whole: Vec<AssetId>,
    /// The levels above the atlases' tails, asked for with them where the tier takes them whole, so they're
    /// resident when the kinds are set and the atlases rise at the first frame ([`Self::ask_atlas_levels`]).
    atlas_levels: Vec<Handle<TextureLevel>>,
    atlas_levels_asked: bool,
    /// The kinds set's atlases' textures, albedo and surface, kind by kind, and the atlases the field was given for
    /// them, which [`Self::follow_atlases`] gives again when a texture changes.
    kind_atlases: Vec<Option<(AssetId, AssetId)>>,
    field_atlases: Vec<Option<FieldImpostor>>,
    /// What the field was last given the kinds of, and their meshes, held until the next kinds are set.
    leaving: Option<(Handle<Foliage>, Vec<Handle<Mesh>>)>,
    /// The kinds are to be set on the renderer at the next update.
    kinds_wanted: bool,
    /// They're set: cells may go.
    kinds_set: bool,
    /// The renderer's field holds kinds this set, which a zone without foliage clears: one it didn't set (the
    /// sandbox's stand) is left alone.
    renderer_kinds: bool,
    /// A zone opened, arrived or closed since the last update: the renderer's interaction buffer starts over at
    /// the next (M6 V8a), whatever foliage either zone holds.
    starts_over: bool,
    /// Whether the stage may lay a cover (M6 V8a, [`Scene::may_cover`](crate::Scene::may_cover)), which the
    /// renderer's press follows ([`Renderer::declare_cover`]).
    covers: bool,
    pub(crate) cells: FieldCells,
    /// Reused across cell replacements, including grass changes on later frames.
    instances: Vec<FieldInstance>,
    /// The zone on stage's far trees (M6 W16c), asked for at the first follow after it opens or arrives and handed
    /// to the cells once they're in and the kinds are set ([`Self::follow_far`]). Track both the zone's
    /// selection and the generation of the set itself, since either can change independently, and whether that one
    /// was placed: a set that failed at first has the same generation once a good one lands.
    far_zone: Option<(AssetId, Option<AssetId>)>,
    far: Option<Handle<ScatterSet>>,
    far_placed: Option<(u32, bool)>,
    /// [`AssetServer::pack_changes`] when no pack held them, so a later pack's are asked for.
    far_absent: Option<u64>,
    /// The far trees a trip brought with the zone it arrived in ([`Self::take`]), taken as its own at the next follow
    /// rather than asked for then, so they go in the cells with its kinds.
    far_coming: Option<Handle<ScatterSet>>,
    /// The zone on stage's cell size and its space's offset from the world's, at the last follow: where its far
    /// trees go.
    far_at: (f32, [f32; 3]),
    /// Grass chunks a frame, the streamer's.
    pub(crate) grass_chunks: u32,
    /// The zone's grass about the camera (M6 W15a).
    grass: ZoneGrass,
    /// The renderer's grass ring, in metres: 0 while its field draws nothing.
    grass_ring: f32,
    /// And how much of the grass it grows, in percent (M6 G11).
    grass_density: u32,
    /// Each update waits for the grass still on the jobs pool ([`Self::set_grass_waits`]).
    grass_waits: bool,
    /// A zone is on stage, from its opening to its closing: its streamer places the cells, and no editor's
    /// preview may (M6 G2c).
    pub(crate) zone_on_stage: bool,
}

impl ZoneField {
    /// Takes `foliage` as the zone on stage's, with its kinds' `meshes` if they're asked for already (a trip's), and
    /// its `far` trees if they're asked for already too (a trip's, M6 W16c), its kinds set at the next update, every
    /// cell held let go of: the zone opening, arriving or closing.
    pub(crate) fn take(
        &mut self,
        foliage: Option<Handle<Foliage>>,
        meshes: Vec<Handle<Mesh>>,
        atlases: Option<Vec<Handle<TextureAsset>>>,
        far: Option<Handle<ScatterSet>>,
    ) {
        let last = std::mem::replace(&mut self.foliage, foliage);
        (self.foliage_version, self.meshes_failed, self.meshes_absent) = (None, false, None);
        let meshes = std::mem::replace(&mut self.meshes, meshes);
        self.atlases_asked = atlases.is_some();
        self.atlases = atlases.unwrap_or_default();
        if self.leaving.is_none() {
            self.leaving = last.map(|last| (last, meshes));
        }
        self.cells.clear();
        self.grass.clear();
        (self.far_zone, self.far, self.far_placed, self.far_coming) = (None, None, None, far);
        self.far_absent = None;
        self.kinds_wanted = true;
        self.kinds_set = false;
        self.atlas_levels.clear();
        self.atlas_levels_asked = false;
        self.starts_over = true;
    }

    /// Whether each update waits for the grass chunks still on the jobs pool: [`ZoneGrass::set_waits`].
    pub(crate) fn set_grass_waits(&mut self, waits: bool) {
        self.grass_waits = waits;
        self.grass.set_waits(waits);
    }

    pub(crate) fn grass_waits(&self) -> bool {
        self.grass_waits
    }

    /// Whether the stage may lay a cover from the next update on (M6 V8a): see [`Self::covers`].
    pub(crate) fn set_covers(&mut self, covers: bool) {
        self.covers = covers;
    }

    /// Sets the kinds again from the next update, and every cell after them: a new renderer.
    pub(crate) fn renderer_changed(&mut self) {
        self.kinds_wanted = true;
        self.kinds_set = false;
        self.renderer_kinds = false;
        // The stage's texture levels start again with the renderer, holding nothing.
        self.held_whole.clear();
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
    /// its plants are drawn as the wipe lifts. Kinds that couldn't be set (a mesh that failed) are none: only a later
    /// cook brings them, and it sets them then.
    pub(crate) fn kinds_in(&self) -> bool {
        !self.kinds_wanted
    }

    /// Whether every cell held is in the field, every grass chunk inside the ring with it, and none waits to come
    /// out. A zone without foliage, whose field this never gave kinds, has nothing to wait for, though its kinds
    /// are still to be cleared at the next update.
    pub(crate) fn settled(&self) -> bool {
        let nothing = self.foliage.is_none() && !self.renderer_kinds && self.cells.settled();
        nothing
            || (self.kinds_in()
                && (!self.kinds_set || (self.cells.settled() && self.grass.settled() && !self.far_waits())))
    }

    /// Whether the zone on stage's far trees are still to go in the cells (M6 W16c): not yet asked for, or asked
    /// for and not in. A stage with no zone on it (an editor's preview) waits for none.
    fn far_waits(&self) -> bool {
        self.zone_on_stage && (self.far_zone.is_none() || (self.far.is_some() && self.far_placed.is_none()))
    }

    /// Follows `zone`, the zone on stage, its space `offset` from the world's, with its far trees (M6 W16c): asks for
    /// them once a zone, the first time it reads, unless its trip brought them, and once they're in and the kinds
    /// are set, holds them in the cells, each cell's going to the field where its set isn't held
    /// ([`FieldCells::place_far`]). Ones that fail to load are warned of once, and the zone draws no tree past its
    /// cells.
    pub(crate) fn follow_far(&mut self, server: &mut AssetServer, zone: &Handle<Zone>, offset: [f32; 3]) {
        let Some(read) = server.get(zone) else { return };
        let cell_size = read.presentation.cell_size.to_native();
        let wanted = read.presentation.far_trees.as_ref().copied();
        let selection = (zone.id(), wanted);
        let packs = server.pack_changes();
        if self.far_zone != Some(selection) || self.far_absent.is_some_and(|at| at != packs) {
            if self.far.is_some() {
                self.cells.clear_far();
            }
            (self.far_placed, self.far_absent) = (None, None);
            self.far_zone = Some(selection);
            let brought = self.far_coming.take().filter(|far| Some(far.id()) == wanted);
            self.far = brought.or_else(|| {
                wanted.and_then(|id| match server.load_with(id, LoadPriority::High) {
                    Ok(handle) => Some(handle),
                    Err(error) => {
                        tracing::warn!(target: LOG_TARGET, %error, "a zone's far trees can't be asked for");
                        self.far_absent = Some(packs);
                        None
                    }
                })
            });
        }
        if self.far_at != (cell_size, offset) {
            self.far_at = (cell_size, offset);
            self.far_placed = None;
        }
        self.place_far(server);
    }

    /// Holds the zone on stage's far trees in the cells once they're in and the kinds are set, at the follow or at
    /// the update that sets the kinds, whichever comes first: a trip brings them in, so they go in the field with
    /// the arrived zone's kinds, at the same flush (M6 W16c).
    fn place_far(&mut self, server: &AssetServer) {
        let Some(far) = self.far.as_ref().filter(|_| self.kinds_set) else { return };
        let generation = server.generation(far);
        if self.far_placed == Some((generation, true)) {
            return;
        }
        match server.state(far) {
            LoadState::Failed(error) => {
                if self.far_placed != Some((generation, false)) {
                    tracing::warn!(target: LOG_TARGET, %error, "a zone's far trees didn't load: none draws past its cells");
                    self.far_placed = Some((generation, false));
                }
            }
            _ => {
                if let Some(set) = server.get(far) {
                    let (cell_size, offset) = self.far_at;
                    self.cells.place_far(set, cell_size, offset);
                    self.far_placed = Some((generation, true));
                }
            }
        }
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
        let ring = Ring { radius: self.grass_ring, budget: self.grass_chunks, density: self.grass_density };
        self.grass.follow(server, parts, self.kinds_set, &mut self.cells, eye, offset, ring);
    }

    /// The zone's kinds as shedding reads them (M6 G5), once they're set in the field: each one's shed, and its
    /// canopy's and its mesh's boxes by `boxes` (a mesh's bounds and its canopy proxy's, by its ID), the top half of
    /// its mesh standing for a canopy where it has no proxy. A kind whose mesh `boxes` doesn't know sheds nothing.
    /// `None` while the kinds aren't set.
    pub(crate) fn shed_kinds(
        &self,
        server: &AssetServer,
        boxes: impl Fn(AssetId) -> Option<([[f32; 3]; 2], Option<[[f32; 3]; 2]>)>,
    ) -> Option<Vec<ShedKind>> {
        let foliage = server.get(self.foliage.as_ref().filter(|_| self.kinds_set)?)?;
        let kinds = foliage.kinds.iter().map(|kind| {
            let found =
                kind.shed.as_ref().and_then(|shed| Some((shed, boxes(kind.model.to_native().mesh())?)));
            let Some((shed, ([low, high], canopy))) = found else {
                return ShedKind { shed: None, canopy: [Vec3::ZERO; 2], whole: [Vec3::ZERO; 2] };
            };
            let whole = [Vec3::from(low), Vec3::from(high)];
            let top_half = [Vec3::new(low[0], (low[1] + high[1]) * 0.5, low[2]), whole[1]];
            let canopy = canopy.map_or(top_half, |[low, high]| [Vec3::from(low), Vec3::from(high)]);
            ShedKind { shed: Some(shed.to_native()), canopy, whole }
        });
        Some(kinds.collect())
    }

    /// A live push laid `cells` on the zone's terrain, `pushed` every cell pushed so far (M6 W14c): the grass ring
    /// places again the chunks it changed ([`ZoneGrass::terrain_pushed`]).
    #[cfg(any(feature = "dev", feature = "tools"))]
    pub(crate) fn terrain_pushed(&mut self, pushed: crate::terrain::PushedGround, cells: &[[i32; 2]]) {
        self.grass.terrain_pushed(pushed, cells);
    }

    /// Remake grass that kept its distance from the previous set.
    pub(crate) fn scatter_reloaded(&mut self, cell: [i32; 2]) {
        self.grass.scatter_reloaded(cell);
    }

    /// A later version of the zone's terrain landed (M6 W14d): its grass is made again on it
    /// ([`ZoneGrass::terrain_reloaded`]).
    pub(crate) fn terrain_reloaded(&mut self) {
        self.grass.terrain_reloaded();
    }

    /// The grass chunks live terrain pushes marked to be placed again since the stage began (R9, M6 W14d).
    #[cfg(feature = "dev")]
    pub(crate) fn grass_placed_again(&self) -> u32 {
        self.grass.placed_again()
    }

    /// Takes the kinds again from this update where a later version of the foliage landed (a cooked pack hot-reloaded
    /// as the game runs): the sets cooked with it number its kinds in its own order. Their meshes and atlases are asked
    /// for again, the last kinds' meshes held until then, and its grass, which its rules place, is made again. For a
    /// zone whose streamer places the later sets: a layout's or a preview's stay as they were laid until laid again.
    pub(crate) fn follow_foliage(&mut self, server: &AssetServer) {
        let Some(foliage) = &self.foliage else { return };
        let version = (server.generation(foliage), matches!(server.state(foliage), LoadState::Failed(_)));
        let later = match self.foliage_version.replace(version) {
            Some(last) => last != version,
            // A trip asked for its kinds' meshes as it came, maybe of the version before.
            None => server.get(foliage).is_some_and(|foliage| {
                let asked = self.meshes.iter().map(Handle::id);
                !self.meshes.is_empty()
                    && !foliage.kinds.iter().map(|kind| kind.model.to_native().mesh()).eq(asked)
            }),
        };
        // One of its meshes failed, and has loaded since: a later pack mended it, the foliage the same.
        let mended = self.meshes_failed
            && !self.meshes.iter().any(|mesh| matches!(server.state(mesh), LoadState::Failed(_)));
        // One was in no pack, and a pack has changed since.
        let found = self.meshes_absent.is_some_and(|at| at != server.pack_changes());
        if !later && !mended && !found {
            return;
        }
        self.start_kinds_again(Some(foliage.clone()));
    }

    /// Takes `foliage` as the zone on stage's in place of the one it named before a recook, or none: its kinds are set
    /// once it's in, the cells the streamer placed kept, since the recooked zone's sets number the new kinds.
    pub(crate) fn replace_foliage(&mut self, foliage: Option<Handle<Foliage>>) {
        let last = std::mem::replace(&mut self.foliage, foliage);
        self.foliage_version = None;
        self.atlases.clear();
        self.start_kinds_again(last);
    }

    /// Sets the kinds again from the next update, their meshes and atlases asked for again and the grass made again:
    /// `last`, what the field holds the kinds of now, is held with its meshes until then.
    fn start_kinds_again(&mut self, last: Option<Handle<Foliage>>) {
        let meshes = std::mem::take(&mut self.meshes);
        if self.leaving.is_none() {
            self.leaving = last.map(|last| (last, meshes));
        }
        (self.atlases_asked, self.atlas_levels_asked) = (false, false);
        (self.kinds_wanted, self.kinds_set) = (true, false);
        (self.meshes_failed, self.meshes_absent) = (false, None);
        self.cells.clear_grass();
        self.grass.foliage_reloaded();
    }

    /// A frame of it, after the uploads: the kinds set if they're wanted and in, then the cells' changes.
    pub(crate) fn update<'t>(
        &mut self,
        server: &mut AssetServer,
        mesh: impl Fn(AssetId) -> Option<MeshHandle>,
        texture: impl Fn(AssetId) -> Option<&'t GpuTexture>,
        levels: &mut TextureLevels,
        renderer: &mut Renderer,
    ) {
        if std::mem::take(&mut self.starts_over) {
            // Grass's interaction buffer and deep snow's press start over with the zone (M6 V8a), though neither
            // zone has a field whose kinds would: a trip between zones of entity foliage alone keeps nothing.
            renderer.reset_interaction_buffer(self.covers);
        }
        // The press has textures and draws only while the stage may lay a cover: the zone's plan or a tool's.
        renderer.declare_cover(self.covers);
        self.ask_atlas_levels(server);
        self.hold_atlases(levels, &texture);
        self.kinds_wanted |= self.atlas_mended(server, &texture);
        if self.kinds_wanted {
            // A foliage still loading waits, and so do its kinds' meshes until each is on the renderer; none, or
            // one that won't read or whose meshes won't load, clears the field.
            if self.foliage.as_ref().is_some_and(|foliage| server.state(foliage) == LoadState::Loading) {
                return;
            }
            // One in no pack is asked for, and warned of, again only once a pack changes, however long the atlases
            // take.
            let packs = server.pack_changes();
            if self.meshes_absent != Some(packs) {
                let refused = self.ask_meshes(server, LoadPriority::High).err();
                if let Some(error) = &refused {
                    tracing::warn!(target: LOG_TARGET, %error, "a zone's foliage meshes can't be asked for");
                }
                self.meshes_absent = refused.map(|_| packs);
            }
            let meshes = &self.meshes;
            let failed = meshes.iter().any(|handle| matches!(server.state(handle), LoadState::Failed(_)));
            if !failed && meshes.iter().any(|handle| mesh(handle.id()).is_none()) {
                // The last zone's plants go meanwhile, and with them what held its kinds' meshes.
                if std::mem::take(&mut self.renderer_kinds) {
                    let _ = renderer.set_field_kinds(&[]);
                }
                self.leaving = None;
                return;
            }
            // Its trees' impostor atlases, on the renderer too (M6 W16); one that won't load leaves its kind drawing
            // its coarsest level. They come as they are, a desktop cook's from its tail until the level above it
            // rises where the tier takes them whole (M6 W16b), and the kinds' atlases follow it up.
            let atlases = self.ask_atlases(server, LoadPriority::High);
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
            let mut kind_atlases = Vec::new();
            let kinds = read.map_or_else(Vec::new, |foliage| {
                kind_atlases = (foliage.kinds.iter())
                    .map(|kind| {
                        kind.impostor.as_ref().map(|atlas| atlas.to_native()).map(|a| (a.albedo, a.surface))
                    })
                    .collect();
                let kinds = foliage.kinds.iter().zip(&kind_atlases).map(|(kind, &atlas)| {
                    let id = kind.model.to_native().mesh();
                    let impostor = atlas.and_then(|maps| field_atlas(maps, &texture));
                    mesh(id).map(|mesh| FieldKind {
                        mesh,
                        casts_shadows: !kind.grass,
                        ring_grass: kind.grass,
                        impostor,
                        vine: kind.vine,
                        palettes: kind.palettes.to_native(),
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
            if failed {
                tracing::warn!(target: LOG_TARGET, "a zone's foliage meshes didn't load: it draws no plants");
            }
            self.meshes_failed = failed;
            // A trip asks for its atlases as it comes, and a pack mounted since may hold one that was in none.
            let unasked = |id| server.contains(id) && !self.atlases.iter().any(|atlas| atlas.id() == id);
            let found =
                kind_atlases.iter().flatten().any(|&(albedo, surface)| unasked(albedo) || unasked(surface));
            self.atlases_tried = (!found).then_some(packs);
            self.cells.set_kinds(read.filter(|_| set));
            self.leaving = None;
            self.kinds_wanted = false;
            self.kinds_set = set;
            (self.kind_atlases, self.field_atlases) = if set {
                (kind_atlases, kinds.into_iter().map(|kind| kind.impostor).collect())
            } else {
                (Vec::new(), Vec::new())
            };
        }
        if !self.kinds_set {
            return;
        }
        self.place_far(server);
        let field = renderer.settings().foliage_field;
        self.grass_ring = if field.enabled { field.grass_ring as f32 } else { 0.0 };
        self.grass_density = field.grass_density;
        self.grass.take_placed(&mut self.cells);
        self.cells.flush(|change| match change {
            FieldChange::Place { coord, chunks, plants } => {
                let chunks = field_chunks(&mut self.instances, chunks, plants);
                if let Err(error) = renderer.place_field_chunks(coord, chunks) {
                    tracing::warn!(target: LOG_TARGET, ?coord, %error, "the field didn't take a zone's cell");
                }
            }
            FieldChange::Remove { coord } => {
                renderer.remove_field_cell(coord);
            }
        });
    }

    /// Whether an impostor atlas one of its set kinds went without is on the renderer now, so the kinds are to be set
    /// again with it: a later pack mended one that failed, or holds one that no pack did, which is asked for again as a
    /// pack changes. Not while another is on its way, which would take the plants out until it's in.
    fn atlas_mended<'t>(
        &mut self,
        server: &mut AssetServer,
        texture: &impl Fn(AssetId) -> Option<&'t GpuTexture>,
    ) -> bool {
        let mut kinds = self.kind_atlases.iter().zip(&self.field_atlases);
        if !self.kinds_set || !kinds.any(|(maps, given)| maps.is_some() && given.is_none()) {
            return false;
        }
        let packs = server.pack_changes();
        if self.atlases_tried.replace(packs) != Some(packs) {
            (self.atlases_asked, self.atlas_levels_asked) = (false, false);
            self.ask_atlases(server, LoadPriority::High);
        }
        let loading = |atlas: &Handle<TextureAsset>| {
            !matches!(server.state(atlas), LoadState::Failed(_)) && texture(atlas.id()).is_none()
        };
        let came = |(maps, given): (&Option<(AssetId, AssetId)>, &Option<FieldImpostor>)| {
            given.is_none() && maps.is_some_and(|maps| field_atlas(maps, texture).is_some())
        };
        self.kind_atlases.iter().zip(&self.field_atlases).any(came) && !self.atlases.iter().any(loading)
    }

    /// Asks for the levels above its atlases' tails where the tier takes the atlases whole, once the atlases are
    /// asked for (M6 W16b): each texture's levels from 0 until one isn't in any pack (none on the phones' cook,
    /// whose atlases are whole), so they load beside the tails rather than after them. Let go where the tier
    /// takes them from half the cook's side, and once every atlas is held whole (or its tail failed): the stage's
    /// texture levels ask for them with their own handles from the update that binds, and a level they give back
    /// must be free to leave the server, or it would never arrive again (as W16b's review found).
    fn ask_atlas_levels(&mut self, server: &mut AssetServer) {
        if self.top != AtlasTop::Whole || self.atlases.is_empty() {
            self.atlas_levels.clear();
            self.atlas_levels_asked = false;
            return;
        }
        if !std::mem::replace(&mut self.atlas_levels_asked, true) {
            for atlas in &self.atlases {
                let levels = (0..).map_while(|level| {
                    server
                        .load_with::<TextureLevel>(TextureLevel::id(atlas.id(), level), LoadPriority::High)
                        .ok()
                });
                self.atlas_levels.extend(levels);
            }
        }
        let (atlases, held) = (&self.atlases, &self.held_whole);
        let handed_over = || {
            atlases.iter().all(|atlas| {
                held.contains(&atlas.id()) || matches!(server.state(atlas), LoadState::Failed(_))
            })
        };
        if !self.atlas_levels.is_empty() && handed_over() {
            self.atlas_levels.clear();
        }
    }

    /// The levels above its atlases' tails it holds for now ([`Self::ask_atlas_levels`]), for tests.
    #[cfg(all(test, feature = "dev"))]
    pub(crate) fn atlas_levels_held(&self) -> usize {
        self.atlas_levels.len()
    }

    /// The bytes of the atlases the field was last given, for tests.
    #[cfg(all(test, feature = "dev"))]
    pub(crate) fn given_atlas_bytes(&self) -> u64 {
        self.field_atlases.iter().flatten().map(|atlas| atlas.bytes).sum()
    }

    /// Takes its impostor atlases from `top` from the next update (M6 W16b, [`atlas_top`]): the tier's.
    pub(crate) fn set_atlas_top(&mut self, top: AtlasTop) {
        self.top = top;
    }

    /// Holds each atlas on the renderer whole in the stage's texture `levels` where the tier takes its atlases whole
    /// (M6 W16b): bound as a material binds a texture in a slot that never streams, so the level above a desktop
    /// cook's tail loads and the texture rises to it; let go where the tier takes them from half the cook's side, or
    /// once the zone does, so the texture lowers to its tail. Nothing binds the tail's own levels: a whole texture
    /// (the phones' cook's) is the same either way.
    fn hold_atlases<'t>(
        &mut self,
        levels: &mut TextureLevels,
        texture: &impl Fn(AssetId) -> Option<&'t GpuTexture>,
    ) {
        let whole = self.top == AtlasTop::Whole;
        let (atlases, held) = (&self.atlases, &mut self.held_whole);
        let wanted =
            |id: AssetId| whole && texture(id).is_some() && atlases.iter().any(|atlas| atlas.id() == id);
        held.retain(|&id| {
            let keep = wanted(id);
            if !keep {
                levels.unbind(id, true);
            }
            keep
        });
        for id in atlases.iter().map(Handle::id) {
            if wanted(id) && !held.contains(&id) {
                levels.bind(id, true);
                held.push(id);
            }
        }
    }

    /// Gives the field its kinds' atlases again where a texture under one changed (M6 W16b): raised or lowered by a
    /// tier change, or reloaded. The kinds and their plants stay, and nothing is built
    /// ([`Renderer::set_field_atlases`]). A kind set without its atlas stays without; one whose texture is away
    /// for now keeps the view it has.
    pub(crate) fn follow_atlases<'t>(
        &mut self,
        texture: &impl Fn(AssetId) -> Option<&'t GpuTexture>,
        renderer: &mut Renderer,
    ) {
        if !self.kinds_set {
            return;
        }
        let changed = self.kind_atlases.iter().zip(&self.field_atlases).any(|(maps, given)| {
            let (Some((albedo, surface)), Some(given)) = (maps, given) else { return false };
            texture(*albedo).zip(texture(*surface)).is_some_and(|(albedo, surface)| {
                given.albedo != *albedo.view() || given.surface != *surface.view()
            })
        });
        if !changed {
            return;
        }
        let atlases: Vec<Option<FieldImpostor>> = (self.kind_atlases.iter().zip(&self.field_atlases))
            .map(|(maps, given)| {
                given.as_ref().map(|given| {
                    maps.and_then(|maps| field_atlas(maps, texture)).unwrap_or_else(|| given.clone())
                })
            })
            .collect();
        if let Err(error) = renderer.set_field_atlases(&atlases) {
            tracing::warn!(target: LOG_TARGET, %error, "the field didn't take a zone's impostor atlases again");
        }
        // Either way, not asked again until a texture changes once more.
        self.field_atlases = atlases;
    }
}

/// Which of its impostor atlases' levels a tier takes (M6 W16b, spec §3.4's tree atlases): Desktop-Low takes them
/// from half the desktop cook's side, 16 MiB a zone where the whole chain is 64, so the level above that is never
/// read from the pack nor allocated; the rest take every level, which on the phones' cook is that same half side.
pub(crate) fn atlas_top(tier: TierId) -> AtlasTop {
    match tier {
        TierId::DesktopLow => AtlasTop::Half,
        TierId::DesktopHigh | TierId::MobileHigh | TierId::MobileLow => AtlasTop::Whole,
    }
}

/// A kind's impostor atlas as the field takes it, from its albedo's and its surface's textures (`maps`) as they are
/// on the renderer: `None` while either isn't.
fn field_atlas<'t>(
    (albedo, surface): (AssetId, AssetId),
    texture: &impl Fn(AssetId) -> Option<&'t GpuTexture>,
) -> Option<FieldImpostor> {
    let (albedo, surface) = (texture(albedo)?, texture(surface)?);
    Some(FieldImpostor {
        albedo: albedo.view().clone(),
        surface: surface.view().clone(),
        size: albedo.whole().width,
        bytes: albedo.bytes() + surface.bytes(),
        skipped: albedo.top() + surface.top(),
    })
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

/// The effects a foliage's kinds shed (M6 G5), by name, a name as often as a kind has it; `None` until it reads.
/// What a load and a trip ready the leaves' pipelines by (M6 N16), before the kinds are in the field and the scene's
/// shedding is laid from them.
pub(crate) fn shed_effects<'a>(
    server: &'a AssetServer,
    foliage: &Handle<Foliage>,
) -> Option<impl Iterator<Item = &'a str>> {
    let kinds = &server.get(foliage)?.kinds;
    Some(kinds.iter().filter_map(|kind| Some(kind.shed.as_ref()?.effect.as_str())))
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

/// The box round `mesh`'s canopy proxy (M6 G3), in its space: what a tree's leaves fall from (M6 G5). `None` for a
/// mesh without one.
pub(crate) fn canopy_bounds(mesh: &ArchivedMesh) -> Option<[[f32; 3]; 2]> {
    let proxy = mesh.proxy.as_ref()?;
    let first = proxy.first_index.to_native() as usize;
    let indices = mesh.indices.get(first..first + proxy.index_count.to_native() as usize)?;
    let points = indices.iter().filter_map(|index| mesh.streams.position(index.to_native() as usize));
    let bounds = Bounds::enclosing(points);
    (!indices.is_empty() && bounds.is_valid()).then_some([bounds.min, bounds.max])
}

/// Convert a cell's plants once and lend each chunk its range as the renderer takes it.
fn field_chunks<'a>(
    instances: &'a mut Vec<FieldInstance>,
    chunks: &'a [CellChunk],
    plants: &[ScatterInstance],
) -> impl Iterator<Item = FieldChunk<'a>> {
    instances.clear();
    instances
        .extend(plants.iter().map(|plant| FieldInstance { position: plant.position, packed: plant.packed }));
    let instances = instances.as_slice();
    chunks.iter().map(move |chunk| FieldChunk {
        kind: chunk.kind,
        roots_min: chunk.roots_min.into(),
        roots_max: chunk.roots_max.into(),
        instances: &instances[chunk.plants.clone()],
        far: chunk.far,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_a_dense_cell_reuses_its_plant_storage() {
        let mut instances = Vec::new();
        let plants: Vec<_> = (0..2048).map(|packed| ScatterInstance { position: [0.0; 3], packed }).collect();
        let mut chunks = [0, 1].map(|kind| CellChunk {
            kind,
            roots_min: [0.0; 3],
            roots_max: [0.0; 3],
            plants: kind as usize * 1024..(kind as usize + 1) * 1024,
            far: kind == 1,
        });
        assert_eq!(field_chunks(&mut instances, &chunks, &plants).count(), 2);
        let (_, counts) = sapphire_core::alloc::count_in_scope(|| {
            for _ in 0..4 {
                chunks.reverse();
                for chunk in field_chunks(&mut instances, &chunks, &plants) {
                    assert_eq!(chunk.instances.len(), 1024);
                    assert_eq!(chunk.instances[0].packed, chunk.kind * 1024);
                    assert_eq!(chunk.far, chunk.kind == 1);
                }
            }
        });
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(counts.allocations, 0);
        }
    }

    #[test]
    fn a_recook_can_replace_or_remove_the_same_zones_far_trees() {
        use sapphire_assets::{AssetBudgets, MemoryPackSource};
        use sapphire_synthetic_zone::SyntheticZone;
        use std::sync::Arc;

        let source = Arc::new(MemoryPackSource::new());
        let write = |side, present: bool| {
            let room = SyntheticZone::SMALL;
            let (mut assets, foliage) = room.room_foliage(0);
            let (far, id) = SyntheticZone { side, ..room }.room_far_trees(0);
            assets.push(far);
            let bytes = room
                .dressed_room_pack(0, Vec::new(), assets, |look| {
                    look.foliage = Some(foliage);
                    look.far_trees = present.then_some(id);
                })
                .unwrap();
            source.insert("room", bytes);
        };
        write(4, true);
        let mut server = AssetServer::new(source.clone(), AssetBudgets::UNLIMITED);
        server.mount_now("room").unwrap();
        let zone = server.load::<Zone>(SyntheticZone::room_id(0)).unwrap();
        server.finish(&zone, |_| Ok(())).unwrap();
        let mut field = ZoneField { kinds_set: true, ..ZoneField::default() };
        field.follow_far(&mut server, &zone, [0.0; 3]);
        server.finish(field.far.as_ref().unwrap(), |_| Ok(())).unwrap();
        let mut trees = |server: &mut AssetServer| {
            field.follow_far(server, &zone, [0.0; 3]);
            field.cells.flush(|_| {});
            field.stats().far_trees
        };
        let initial = trees(&mut server);
        assert!(initial > 0);
        for present in [true, false] {
            write(8, present);
            server.remount("room").unwrap();
            let mut observed = false;
            for _ in 0..1000 {
                server.update();
                server.upload(|_| Ok(()));
                let now = trees(&mut server);
                observed = if present { now > initial } else { now == 0 };
                if observed {
                    break;
                }
                server.wait(std::time::Duration::from_millis(1));
            }
            assert!(observed, "far trees did not follow the edit (present = {present})");
        }
    }

    /// A trip asks for its kinds' meshes as its foliage lands, and a recook may land before it arrives: the field asks
    /// again for the kinds it has now.
    #[test]
    fn a_foliage_recooked_on_the_way_has_its_new_kinds_meshes_asked_for() {
        use sapphire_assets::pack::{Codec, PackAsset, write_pack};
        use sapphire_assets::{AssetBudgets, AssetKind, MemoryPackSource};
        use sapphire_zone::foliage::{CookedFoliageKind, FoliageModel};
        use std::sync::Arc;

        let foliage = AssetId::from_bytes([1; 16]);
        let mesh = |index: u8| AssetId::from_bytes([2 + index; 16]);
        let pack = |kinds: u8| {
            let encode = |id, kind, bytes: &[u8]| {
                PackAsset::encode(id, kind, Codec::None, bytes, Vec::new(), 0).unwrap()
            };
            let kinds = (0..kinds).map(|index| CookedFoliageKind {
                id: sapphire_core::Name::new(&format!("kind {index}")).as_u64(),
                name: format!("kind {index}"),
                model: FoliageModel::Tree(mesh(index)),
                grass: false,
                vine: false,
                impostor: None,
                shed: None,
                palettes: 0,
            });
            let cooked = Foliage { kinds: kinds.collect(), grass: String::new() }.to_cooked().unwrap();
            let meshes = (0..2).map(|index| encode(mesh(index), AssetKind::Mesh, &[0; 64]));
            write_pack(meshes.chain([encode(foliage, AssetKind::Foliage, &cooked)]).collect()).unwrap()
        };
        let source = Arc::new(MemoryPackSource::new());
        source.insert("zone", pack(1));
        let mut server = AssetServer::new(source.clone(), AssetBudgets::UNLIMITED);
        server.mount_now("zone").unwrap();
        let handle = server.load::<Foliage>(foliage).unwrap();
        server.finish(&handle, |_| Ok(())).unwrap();
        let meshes = ask_kind_meshes(&mut server, &handle, LoadPriority::Normal).unwrap().unwrap();
        for recooked in [false, true] {
            if recooked {
                source.insert("zone", pack(2));
                server.remount("zone").unwrap();
                while server.generation(&handle) == 0 {
                    server.update();
                    server.wait(std::time::Duration::from_millis(10));
                }
            }
            let mut field = ZoneField::default();
            field.take(Some(handle.clone()), meshes.clone(), None, None);
            field.follow_foliage(&server);
            assert_eq!(field.meshes.is_empty(), recooked, "asked for again once recooked");
        }
    }

    /// A failed first load leaves the set at the generation the good one after it lands at.
    #[test]
    fn far_trees_that_failed_stand_once_a_good_cook_lands() {
        use sapphire_assets::pack::{Codec, PackAsset};
        use sapphire_assets::{AssetBudgets, AssetKind, MemoryPackSource};
        use sapphire_synthetic_zone::SyntheticZone;
        use std::sync::Arc;

        let source = Arc::new(MemoryPackSource::new());
        let write = |good: bool| {
            let room = SyntheticZone::SMALL;
            let (mut assets, foliage) = room.room_foliage(0);
            let (far, id) = room.room_far_trees(0);
            let broken = || PackAsset::encode(id, AssetKind::Scatter, Codec::None, &[0; 64], Vec::new(), 0);
            assets.push(if good { far } else { broken().unwrap() });
            let bytes = room
                .dressed_room_pack(0, Vec::new(), assets, |look| {
                    look.foliage = Some(foliage);
                    look.far_trees = Some(id);
                })
                .unwrap();
            source.insert("room", bytes);
        };
        write(false);
        let mut server = AssetServer::new(source.clone(), AssetBudgets::UNLIMITED);
        server.mount_now("room").unwrap();
        let zone = server.load::<Zone>(SyntheticZone::room_id(0)).unwrap();
        server.finish(&zone, |_| Ok(())).unwrap();
        let mut field = ZoneField { kinds_set: true, zone_on_stage: true, ..ZoneField::default() };
        field.follow_far(&mut server, &zone, [0.0; 3]);
        server.finish(field.far.as_ref().unwrap(), |_| Ok(())).unwrap_err();
        field.follow_far(&mut server, &zone, [0.0; 3]);
        assert!(!field.far_waits(), "the zone waits for no trees that can't load");
        write(true);
        server.remount("room").unwrap();
        server.finish(field.far.as_ref().unwrap(), |_| Ok(())).unwrap();
        field.follow_far(&mut server, &zone, [0.0; 3]);
        field.cells.flush(|_| {});
        assert!(field.stats().far_trees > 0, "the good cook's trees stand");
    }

    /// Desktop-Low takes the impostor atlases from half the desktop cook's side (M6 W16b); the rest take every
    /// level, the phones too, whose own cook is that half side already.
    #[test]
    fn desktop_low_takes_its_impostor_atlases_from_half_the_side() {
        assert_eq!(atlas_top(TierId::DesktopLow), AtlasTop::Half);
        for tier in [TierId::DesktopHigh, TierId::MobileHigh, TierId::MobileLow] {
            assert_eq!(atlas_top(tier), AtlasTop::Whole, "{tier}");
        }
    }

    /// M6 G4b: the renderer, which doesn't read the zone's format, reads a kind's cooked palettes as the zone does,
    /// slot by slot and past the slots they hold.
    #[test]
    fn the_field_reads_a_kinds_palettes_as_the_zone_cooks_them() {
        use sapphire_zone::foliage::{PALETTE_SLOTS, palette_of};
        for palettes in [0, u32::MAX, 0x1b2d_9ce4] {
            let kind = FieldKind {
                mesh: MeshHandle::from_raw(0),
                casts_shadows: false,
                ring_grass: false,
                impostor: None,
                vine: false,
                palettes,
            };
            for slot in 0..2 * PALETTE_SLOTS {
                let drawn = kind.palette_of(slot as u32);
                assert_eq!(drawn, u32::from(palette_of(palettes, slot)), "{palettes:#x} slot {slot}");
            }
        }
    }
}
