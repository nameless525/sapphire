//! A zone's terrain on the renderer (M6 W13a): its layer table and its tiles, loaded with the zone, and given to
//! [`Renderer::set_terrain`] once they're in.
//!
//! A zone with terrain names a layer table and a tile a cell in its presentation (`sapphire_zone::terrain`'s
//! [`CookedZoneTerrain`](sapphire_zone::terrain::CookedZoneTerrain)), at its cook's spacing. [`ZoneTerrain`] asks
//! for all of them with the zone, at the zone's priority: a load screen waits for them as it waits for the zone's
//! probe grid, and a zone coming next brings them in before it's ready to arrive in, so neither stalls a frame.
//! The renderer keeps every tile on the CPU and streams them to the GPU as pages by where the eye is (the
//! renderer's `terrain` module); the nature zone's 640 tiles are 26.0 MiB at 1 m (a height, a control word and
//! a tint a sample) and 7.2 MiB at 2 m. Nothing here enters the simulation, which reads the zone's own field.
//!
//! The look (M6 W13b) comes with the table: it holds its layers' textures whole, which the renderer copies into
//! its arrays, and names the terrain material the ground draws with, its dependency, so in when the table is; a
//! table naming none draws with the family's defaults. The renderer keeps the textures for a tier change, as the
//! table's own bytes, shared with the server ([`CpuResident`]): one copy on the CPU, in the server's pool of
//! layer tables.
//!
//! A tile may name a stand-in (`TerrainTileEntry::stand_in`): a mesh the zone places that draws the same ground,
//! which the zone places undrawn while it has terrain
//! ([`Content::zone_streaming_parts`](crate::Content::zone_streaming_parts)). A terrain the renderer refuses
//! draws its stand-ins again, as `--terrain meshes` does: the stage places the zone's cells again with them
//! drawn, and again with them undrawn once a later version is taken ([`StandIns`]).
//!
//! It follows the server's generations: a new version of the table or of any tile (hot reload) lays the field and
//! the pages again from the next content update, as does a new renderer (a tier change, a lost device), which has
//! no terrain until it's given it. A terrain the renderer refuses is logged once a version, and the zone draws
//! its stand-ins in its place. It lies in the zone's space, as a stand in a zone and an arrival place the zone: the look-dev town's
//! zone, the one zone the stage moves, has none.
//!
//! # The ground's layers, off the frame (M6 W13c)
//!
//! A zone whose `surfaces` name a kind for a terrain layer has its footsteps hear the layer under a foot, read from
//! the tiles' control maps ([`GroundLayers`]: 8,450 bytes a 64 m cell, from every tile, 640 for the nature zone).
//! A zone coming next builds them on the job system's async pool once its tiles are in, from the server's own
//! bytes ([`CpuResident`]), and isn't ready to arrive in until they're built, so a trip's swap only takes them
//! ([`GroundBuild`], `Scene::ground_layers`): a warm trip's zone built them under the hub's prefetch, before anyone
//! went. Another zone arriving drops the zones still coming, and their builds' results with them; until then a
//! zone coming holds its layers, which the memory ledger counts. A build that fails warns once and the zone's
//! footsteps hear its terrain's one kind, as a zone naming no layer's do; a zone naming none builds nothing.
//! Under `--terrain meshes` (dev) a zone coming has no terrain, so builds none: a trip's footsteps there hear the
//! terrain's one kind, though a fight's load in the same zone still builds them (`ArenaGround`). A trip turned
//! back leaves its zone coming, layers and all, until another zone arrives (owed: dropping them as it turns).

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use sapphire_assets::material::{Material, TerrainMaterial};
use sapphire_assets::texture::{Swizzle, TextureDesc, TextureFormat};
use sapphire_assets::{AssetId, AssetServer, CpuResident, Handle, LoadError, LoadPriority, LoadState};
use sapphire_render::Renderer;
use sapphire_render::terrain::{
    LayerTextures, TerrainLook, TerrainShape, TerrainTile as DrawnTile, TerrainTiles,
};
use sapphire_zone::terrain::{TerrainLayers, TerrainTile};
use sapphire_zone::{Grid, GroundLayers, Zone, ZoneError};

use crate::LOG_TARGET;

/// How a zone with terrain draws its ground (the sandbox's `--terrain`, the measure of m6-plan's W13 row): as its
/// terrain (the default), the meshes its tiles name as their stand-ins placed undrawn, or as those meshes with no
/// terrain on the renderer ([`Content::set_zone_ground`]). The benchmark's nature zone's stand-ins are its cell
/// meshes, which its probe grid bakes against.
///
/// [`Content::set_zone_ground`]: crate::Content::set_zone_ground
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ZoneGround {
    #[default]
    Terrain,
    Meshes,
}

/// The table and tiles stay the same handles throughout a zone. Its material can change to one
/// with a lower generation, so keep that identity and revision outside the sum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TerrainVersions {
    table_and_tiles: u64,
    material: Option<(AssetId, u32)>,
}

/// A zone's terrain, asked for: see the [module docs](self).
pub(crate) struct ZoneTerrain {
    /// The zone it's of, for the log.
    zone: AssetId,
    layers: Handle<TerrainLayers>,
    /// A tile a cell, in the zone's order.
    tiles: Vec<Handle<TerrainTile>>,
    shape: TerrainShape,
    /// Where each of `tiles` goes in [`TerrainTiles::tiles`], row after row along +Z.
    places: Vec<usize>,
    /// The generations it was last given to a renderer at, or refused at.
    given: Option<(TerrainVersions, bool)>,
    /// The meshes its tiles name as their stand-ins, placed undrawn ([`Self::read_stand_ins`]).
    stand_ins: StandIns,
    /// The terrain material its layer table names, once the table is in (M6 W13b): a dependency of the table, so
    /// in when the table is.
    material: Option<Handle<Material>>,
    priority: LoadPriority,
    /// Each cell a brush pushed live (M6 W14b), its tile as the pushes left it, as its source file: what each push
    /// is laid on, laid again over the cook's after each re-give until a cook equal to it lands (`Self::edit`, a
    /// `dev` build's, or `Self::lay_tiles`).
    #[cfg(any(feature = "dev", feature = "tools"))]
    live: std::collections::BTreeMap<[i32; 2], sapphire_zone::terrain::TileFile>,
    /// Each cell a brush pushed live, as the last push left it, for what reads the ground besides the renderer and
    /// the collision world (M6 W14c): the grass ring, the footsteps' layers and the zone walk's prints. Unlike
    /// `live`, kept as a cook catches up, and dropped once a later one changes the cell again.
    #[cfg(any(feature = "dev", feature = "tools"))]
    pushed: PushedGround,
    /// Its zone's `surfaces` name a kind for one of its layers, so its footsteps read them (M6 W13c).
    names_layers: bool,
}

/// The meshes a zone places undrawn while its terrain draws, sorted, and whether that list moved since the stage
/// last placed its cells: read when the zone opens, dropped when the renderer refuses the terrain (so the zone
/// draws them, as `--terrain meshes` does) and read again when it takes a later version.
#[derive(Debug, Default)]
pub(crate) struct StandIns {
    undrawn: Vec<AssetId>,
    moved: bool,
}

impl StandIns {
    /// Lists `meshes` as the stand-ins, sorted and once each; moved if they differ from the last.
    fn read(&mut self, meshes: impl IntoIterator<Item = AssetId>) {
        let mut undrawn: Vec<AssetId> = meshes.into_iter().collect();
        undrawn.sort_unstable();
        undrawn.dedup();
        if undrawn != self.undrawn {
            self.undrawn = undrawn;
            self.moved = true;
        }
    }

    /// The renderer refused the terrain: its stand-ins draw.
    fn refused(&mut self) {
        if !self.undrawn.is_empty() {
            self.undrawn.clear();
            self.moved = true;
        }
    }

    /// Whether the list moved since the last call: the stage places the zone's cells again if so.
    pub(crate) fn take_moved(&mut self) -> bool {
        std::mem::take(&mut self.moved)
    }
}

impl ZoneTerrain {
    /// Asks for `zone`'s layer table and tiles at `priority`, or `None` for a zone without terrain (or not resident).
    /// Refused when its tiles don't fill the rectangle of cells they span, which the renderer draws.
    pub(crate) fn ask(
        server: &mut AssetServer,
        zone: &Handle<Zone>,
        priority: LoadPriority,
    ) -> Result<Option<Self>, String> {
        let Some(read) = server.get(zone) else { return Ok(None) };
        let presentation = &read.presentation;
        let Some(terrain) = presentation.terrain.as_ref() else { return Ok(None) };
        let coords: Vec<[i32; 2]> =
            terrain.cells.iter().map(|cell| cell.coord.each_ref().map(|value| value.to_native())).collect();
        let shape = shape_of(presentation.grid(), terrain, &coords)?;
        let ids: Vec<AssetId> = terrain.cells.iter().map(|cell| cell.tile).collect();
        let layers = terrain.layers;
        let names_layers = presentation.surfaces.as_ref().is_some_and(|surfaces| !surfaces.layers.is_empty());
        let places = coords
            .iter()
            .map(|&[x, z]| {
                let [i, j] = [x - shape.first[0], z - shape.first[1]].map(|offset| offset as usize);
                j * shape.cells[0] as usize + i
            })
            .collect();
        let failed = |error: LoadError| format!("its terrain didn't load: {error}");
        let layers = server.load_with(layers, priority).map_err(failed)?;
        let tiles = ids
            .into_iter()
            .map(|tile| server.load_with(tile, priority).map_err(failed))
            .collect::<Result<_, _>>()?;
        let stand_ins = StandIns::default();
        Ok(Some(Self {
            zone: zone.id(),
            layers,
            tiles,
            shape,
            places,
            given: None,
            stand_ins,
            material: None,
            priority,
            #[cfg(any(feature = "dev", feature = "tools"))]
            live: std::collections::BTreeMap::new(),
            #[cfg(any(feature = "dev", feature = "tools"))]
            pushed: PushedGround::default(),
            names_layers,
        }))
    }

    /// Whether `other`, asked for from a later version of its zone, is of the same table and tiles, laid the same: what
    /// changed is in their new versions alone, which it follows.
    pub(crate) fn same_as(&self, other: &Self) -> bool {
        self.layers.id() == other.layers.id()
            && self.tiles.iter().map(Handle::id).eq(other.tiles.iter().map(Handle::id))
            && self.shape == other.shape
            && self.places == other.places
            && self.names_layers == other.names_layers
    }

    /// Takes the cells brushes pushed live onto `last`, the terrain this one takes the place of, where both have them
    /// and lie the same: laid over this one's as it's given to the renderer ([`Self::give_live`]).
    #[cfg(any(feature = "dev", feature = "tools"))]
    pub(crate) fn take_live(&mut self, last: Self) {
        let lie = |shape: &TerrainShape| (shape.cell_size, shape.spacing, shape.height_min, shape.height_max);
        if lie(&self.shape) != lie(&last.shape) {
            return;
        }
        let shape = self.shape;
        let has = |[x, z]: [i32; 2]| {
            let [i, j] = [x - shape.first[0], z - shape.first[1]];
            (0..shape.cells[0] as i32).contains(&i) && (0..shape.cells[1] as i32).contains(&j)
        };
        self.live = last.live;
        self.live.retain(|&cell, _| has(cell));
        self.pushed = last.pushed;
        self.pushed.cells.retain(|&cell, _| has(cell));
    }

    /// Whether the table and every tile are in, or why one can't come.
    pub(crate) fn state(&self, server: &AssetServer) -> LoadState {
        let states = std::iter::once(server.state(&self.layers))
            .chain(self.tiles.iter().map(|tile| server.state(tile)));
        let mut ready = LoadState::Ready;
        for state in states {
            match state {
                LoadState::Failed(error) => return LoadState::Failed(error),
                LoadState::Loading => ready = LoadState::Loading,
                LoadState::Ready => {}
            }
        }
        ready
    }

    /// Every tile's cooked bytes, the server's own, for a job to read (M6 W13c): `None` until they're all in, or
    /// once one isn't resident.
    fn resident_tiles(&self, server: &AssetServer) -> Option<Vec<CpuResident<TerrainTile>>> {
        self.tiles.iter().map(|tile| server.cpu_resident(tile)).collect()
    }

    /// The layers its tiles paint, built here on the calling thread (M6 V7: the zone walk's prints, read once as it
    /// stands, after its load has every tile in): `None` for a zone naming no layer's kind, or until every tile is in.
    pub(crate) fn ground_layers_now(&self, server: &AssetServer) -> Option<Result<GroundLayers, ZoneError>> {
        if !self.names_layers {
            return None;
        }
        let tiles = self.resident_tiles(server)?;
        Some(GroundLayers::of_tiles(tiles.iter().map(CpuResident::view)))
    }

    /// The layer table and every tile, for a load screen to wait for.
    pub(crate) fn handles(&self) -> (&Handle<TerrainLayers>, &[Handle<TerrainTile>]) {
        (&self.layers, &self.tiles)
    }

    /// Reads the meshes its tiles name as their stand-ins (`TerrainTileEntry::stand_in`), once they're in: a zone
    /// places them undrawn while it has terrain, since they draw the same ground ([`StandIns`]).
    pub(crate) fn read_stand_ins(&mut self, server: &AssetServer) {
        let tiles = self.tiles.iter().filter_map(|tile| server.get(tile));
        self.stand_ins.read(tiles.filter_map(|tile| tile.stand_in.as_ref().copied()));
    }

    /// The meshes it places undrawn, sorted: its stand-ins, unless the renderer refused its terrain.
    pub(crate) fn stand_ins(&self) -> &[AssetId] {
        &self.stand_ins.undrawn
    }

    /// Whether the meshes it places undrawn moved since the last call ([`StandIns::take_moved`]).
    pub(crate) fn take_stand_ins_moved(&mut self) -> bool {
        self.stand_ins.take_moved()
    }

    fn generations(&self, server: &AssetServer) -> TerrainVersions {
        let tiles = self.tiles.iter().map(|tile| u64::from(server.generation(tile)));
        TerrainVersions {
            table_and_tiles: u64::from(server.generation(&self.layers)) + tiles.sum::<u64>(),
            material: self.material.as_ref().map(|material| (material.id(), server.generation(material))),
        }
    }

    /// Holds the material the resident table names, asking for it when the table names another than it holds
    /// (M6 W13b): whether it's in, or none is named. A table's material is its dependency, so it's in with the
    /// table.
    fn ask_material(&mut self, server: &mut AssetServer) -> Result<bool, String> {
        let Some(table) = server.get(&self.layers) else { return Ok(false) };
        let named = table.material.as_ref().copied();
        if self.material.as_ref().map(Handle::id) != named {
            self.material = named
                .map(|id| server.load_with(id, self.priority))
                .transpose()
                .map_err(|error| format!("its terrain's material didn't load: {error}"))?;
        }
        Ok(self.material.as_ref().is_none_or(|material| server.state(material) == LoadState::Ready))
    }

    /// Gives `renderer` the terrain once it's all in, and again for a new version of any of it or for a renderer
    /// that has none (a new one); a refusal is logged once a version, the renderer draws none and the zone its
    /// stand-ins. Says whether it took a later version of its table or tiles than it had (a cooked pack landing as
    /// the game runs), which the zone's grass is made again for (M6 W14d).
    pub(crate) fn follow(&mut self, server: &mut AssetServer, renderer: &mut Renderer) -> bool {
        if self.state(server) != LoadState::Ready {
            return false;
        }
        match self.ask_material(server) {
            Ok(true) => {}
            Ok(false) => return false,
            Err(error) => {
                if self.given.is_none() {
                    tracing::error!(target: LOG_TARGET, zone = %self.zone, error, "a zone's terrain can't be drawn");
                    self.stand_ins.refused();
                    self.given = Some((self.generations(server), true));
                }
                return false;
            }
        }
        let generations = self.generations(server);
        let Some(later) = give_again(self.given, generations, renderer.has_terrain()) else { return false };
        // A new version, or one taken after a refusal, reads the stand-ins again.
        let reread = self.given.is_some_and(|(given, refused)| given != generations || refused);
        let tiles = self.tiles(server);
        let refused = match tiles
            .map(|tiles| renderer.set_terrain(Some(tiles)).map_err(|error| error.to_string()))
        {
            Ok(Ok(())) => {
                tracing::info!(target: LOG_TARGET, zone = %self.zone, cells = self.tiles.len(), "a zone's terrain is on the renderer");
                if reread {
                    self.read_stand_ins(server);
                }
                #[cfg(any(feature = "dev", feature = "tools"))]
                self.give_live(server, renderer);
                false
            }
            Ok(Err(error)) | Err(error) => {
                tracing::error!(target: LOG_TARGET, zone = %self.zone, error, "a zone's terrain can't be drawn");
                if let Err(error) = renderer.set_terrain(None) {
                    tracing::error!(target: LOG_TARGET, %error, "taking a zone's terrain off the renderer failed");
                }
                self.stand_ins.refused();
                true
            }
        };
        self.given = Some((generations, refused));
        later
    }

    /// Lays a frame of a brush's strokes on the zone's tiles (M6 W14b, a terrain push on the live link): each cell's
    /// tile as the pushes left it (its `live` copy), or as the renderer draws it at the cell's first push, its runs
    /// laid on it in order ([`lay_runs`]), and the new tiles handed to the renderer, which writes each alone
    /// ([`Renderer::edit_terrain`]), then kept as the cells' copies. All or none: refused for another zone, a
    /// terrain not on the renderer, or as [`lay_runs`] refuses. Returns each edited cell's ground as the collision
    /// world takes it (its heights and holes, `field_cell`), always laid on the copies, so a re-give of the cook's
    /// tiles in between never loses a dab from the fight. [`Self::follow`] lays the copies again after each re-give
    /// (a later version of the tiles, or a new renderer: a tier change, a lost device) until a cook equal to them
    /// lands. A cell's first push is laid on the drawn tile with the cook's cover, which the renderer doesn't hold;
    /// each cell's tile as it leaves is kept too for the grass ring, footsteps and prints ([`Self::pushed`], M6
    /// W14c). The navmesh isn't built again.
    #[cfg(feature = "dev")]
    pub(crate) fn edit(
        &mut self,
        edit: &sapphire_livelink::protocol::TerrainEdit,
        server: &AssetServer,
        renderer: &mut Renderer,
    ) -> Result<Vec<sapphire_gameplay::TerrainCellEdit>, String> {
        if edit.zone != self.zone {
            return Err(format!("zone {} isn't the zone on stage, {}", edit.zone, self.zone));
        }
        if !matches!(self.given, Some((_, false))) || !renderer.has_terrain() {
            return Err(format!("zone {}'s terrain isn't on the renderer", self.zone));
        }
        let side = self.shape.side();
        let files = lay_runs(edit, side, self.tiles.len(), &self.live, |cell| {
            renderer.terrain_tile(cell).map(|drawn| source_of(drawn, side, self.cooked_cover(server, cell)))
        })?;
        let cells = files.iter().map(|(cell, file)| ground_of(*cell, file)).collect();
        self.take_tiles(files, renderer)?;
        Ok(cells)
    }

    /// Lays whole tiles on the zone's terrain (M6 W14c: an editor's zone pane, its tiles as their documents hold
    /// them), as `Self::edit` lays a push's: the renderer writes each alone from the next frame on, and each is kept
    /// as its cell's live copy, laid again over each re-give of the cook's until a cook equal to it lands, and as its
    /// pushed ground, which the grass ring places on. All or none: refused for a terrain not on the renderer, or a
    /// tile of another side or of a cell it lacks.
    #[cfg(any(feature = "dev", feature = "tools"))]
    pub(crate) fn lay_tiles(
        &mut self,
        files: Vec<([i32; 2], sapphire_zone::terrain::TileFile)>,
        renderer: &mut Renderer,
    ) -> Result<(), String> {
        if !matches!(self.given, Some((_, false))) || !renderer.has_terrain() {
            return Err(format!("zone {}'s terrain isn't on the renderer", self.zone));
        }
        let side = self.shape.side();
        for ([x, z], file) in &files {
            if file.side != side {
                return Err(format!(
                    "cell ({x}, {z})'s tile is {} samples a side, the cook's {side}",
                    file.side
                ));
            }
            if renderer.terrain_tile([*x, *z]).is_none() {
                return Err(format!("cell ({x}, {z}) isn't its terrain's"));
            }
        }
        self.take_tiles(files, renderer)
    }

    /// Hands `files` to the renderer and keeps them as their cells' live copies and pushed ground.
    #[cfg(any(feature = "dev", feature = "tools"))]
    fn take_tiles(
        &mut self,
        files: Vec<([i32; 2], sapphire_zone::terrain::TileFile)>,
        renderer: &mut Renderer,
    ) -> Result<(), String> {
        let drawn = files.iter().map(|(cell, file)| (*cell, drawn_of(file))).collect();
        renderer.edit_terrain(drawn).map_err(|error| error.to_string())?;
        for (cell, file) in &files {
            self.pushed.lay(*cell, file, &self.shape);
        }
        self.live.extend(files);
        Ok(())
    }

    /// The cells brushes pushed live, as the last push left each (M6 W14c).
    #[cfg(any(feature = "dev", feature = "tools"))]
    pub(crate) fn pushed(&self) -> &PushedGround {
        &self.pushed
    }

    /// The zone it's of.
    #[cfg(feature = "dev")]
    pub(crate) fn zone(&self) -> AssetId {
        self.zone
    }

    /// Cell `cell`'s cover as its cooked tile holds it: `None` for a cell the terrain lacks, or a tile not in.
    #[cfg(any(feature = "dev", feature = "tools"))]
    fn cooked_cover(&self, server: &AssetServer, [x, z]: [i32; 2]) -> Option<Vec<[u8; 2]>> {
        let [i, j] = [x.checked_sub(self.shape.first[0])?, z.checked_sub(self.shape.first[1])?];
        let (i, j) = (usize::try_from(i).ok()?, usize::try_from(j).ok()?);
        if i >= self.shape.cells[0] as usize {
            return None;
        }
        let place = j * self.shape.cells[0] as usize + i;
        let index = self.places.iter().position(|&at| at == place)?;
        Some(server.get(&self.tiles[index])?.cover.to_vec())
    }

    /// After the renderer was given the cook's tiles again (M6 W14b): drops each live copy the cook now equals (it
    /// caught up), and lays the rest again, so the drawing stays what the fight collides with. A refusal, which
    /// would need a terrain of another shape, drops them all.
    #[cfg(any(feature = "dev", feature = "tools"))]
    fn give_live(&mut self, server: &AssetServer, renderer: &mut Renderer) {
        let mut live = std::mem::take(&mut self.live);
        let cover = |cell| self.cooked_cover(server, cell);
        let again = still_live(&mut live, |cell| renderer.terrain_tile(cell).cloned(), cover);
        self.live = live;
        self.drop_overtaken(server, renderer);
        if again.is_empty() {
            return;
        }
        match renderer.edit_terrain(again) {
            Ok(tiles) => {
                tracing::info!(target: LOG_TARGET, zone = %self.zone, tiles, "a zone's live terrain edits laid again over its cook");
            }
            Err(error) => {
                tracing::error!(target: LOG_TARGET, zone = %self.zone, %error, "a zone's live terrain edits can't be laid again");
                self.live.clear();
            }
        }
    }

    /// Drops each pushed cell a cook caught up with that a later cook changed again, whose tile is the ground now.
    #[cfg(any(feature = "dev", feature = "tools"))]
    fn drop_overtaken(&mut self, server: &AssetServer, renderer: &Renderer) {
        let mut pushed = std::mem::take(&mut self.pushed);
        pushed.cells.retain(|&cell, pushed| {
            self.live.contains_key(&cell)
                || renderer.terrain_tile(cell).is_some_and(|tile| {
                    pushed.is_still(cell, tile, self.cooked_cover(server, cell), &self.shape)
                })
        });
        self.pushed = pushed;
    }

    /// The renderer's terrain from the resident table, its material and tiles: each tile's heights, control map
    /// and tint, and the look (the table's textures, tiling and stand-ins, the material's block). Refused for a
    /// tile that isn't of the zone's cook, or a material that isn't a terrain's.
    fn tiles(&self, server: &AssetServer) -> Result<TerrainTiles, String> {
        let resident = server.cpu_resident(&self.layers).ok_or("its layer table isn't resident")?;
        let table = resident.view();
        let params = match &self.material {
            None => TerrainMaterial::default().gpu_params(),
            Some(handle) => {
                let material = server.get(handle).ok_or("its terrain's material isn't resident")?;
                material
                    .terrain_params()
                    .ok_or_else(|| format!("material {} isn't a terrain's", handle.id()))?
            }
        };
        let look = TerrainLook {
            tiling: table.layers.iter().map(|layer| layer.tiling.to_native()).collect(),
            low: table.low.to_vec(),
            low_color: (table.layers.iter())
                .map(|layer| layer.low_color.map(|channel| channel.to_native()))
                .collect(),
            mean: (table.layers.iter()).map(|layer| layer.mean.map(|channel| channel.to_native())).collect(),
            albedo: layer_textures(&resident, &table.albedo)
                .map_err(|error| format!("its albedos: {error}"))?,
            normal: layer_textures(&resident, &table.normal)
                .map_err(|error| format!("its normal maps: {error}"))?,
            params,
        };
        let count = (self.shape.cells[0] * self.shape.cells[1]) as usize;
        let mut tiles = vec![DrawnTile::default(); count];
        let side = self.shape.side();
        for (handle, &place) in self.tiles.iter().zip(&self.places) {
            let tile = server.get(handle).ok_or("a tile isn't resident")?;
            if tile.side.to_native() != side || tile.spacing.to_native() != self.shape.spacing {
                return Err(format!("tile {} isn't of its zone's cook", handle.id()));
            }
            tiles[place] = DrawnTile {
                heights: tile.heights.iter().map(|height| height.to_native()).collect(),
                control: tile.control.iter().map(|control| control.to_native()).collect(),
                tint: tile.tint.to_vec(),
            };
        }
        Ok(TerrainTiles { shape: self.shape, tiles, look })
    }
}

/// The cells brushes pushed live onto the zone on stage's terrain (M6 W14c: a `dev` build's live link, or the tiles an
/// editor's zone pane lays), each as the last push left it: what the grass ring places on in place of the cook's
/// tiles and field, what footsteps' layers and the zone walk's prints read again. Shared between frames and jobs: a
/// push makes a new one, each cell held by an `Arc`, so a copy is cheap. Empty in a build with neither a live link
/// nor the editor's `tools`.
#[derive(Clone, Debug, Default)]
pub(crate) struct PushedGround {
    /// A cell's side in metres, as the pushes' tiles lie: their samples less one, times their spacing.
    size: f32,
    /// Between the pushes' samples, in metres.
    spacing: f32,
    cells: std::collections::BTreeMap<[i32; 2], Arc<PushedCell>>,
}

/// A cell of [`PushedGround`]: made by a push or an editor's tile alone, so never in a game built without a live link.
#[derive(Debug, PartialEq)]
#[cfg_attr(not(feature = "dev"), allow(dead_code))]
pub(crate) struct PushedCell {
    /// Its heights and holes as the simulation's field holds a cell, the field this one cell.
    field: sapphire_zone::terrain::CookedTerrainField,
    /// A sample's cover, and its control map's low 16 bits (the layers), row after row along +Z.
    cover: Vec<[u8; 2]>,
    control: Vec<u16>,
}

impl PushedCell {
    /// `file` as cell `cell`'s, on a terrain of `shape`.
    #[cfg(any(feature = "dev", feature = "tools"))]
    fn of([x, z]: [i32; 2], file: &sapphire_zone::terrain::TileFile, shape: &TerrainShape) -> Self {
        let field = sapphire_zone::terrain::CookedTerrainField {
            spacing: shape.spacing,
            side: file.side,
            height_min: shape.height_min,
            height_max: shape.height_max,
            cells: vec![sapphire_zone::terrain::field_cell(sapphire_zone::CellCoord { x, z }, file)],
        };
        let control = file.control.iter().map(|bits| *bits as u16).collect();
        Self { field, cover: file.cover.clone(), control }
    }

    /// Whether the cook's tile of cell `cell`, `drawn` with cover `cover`, is this still.
    #[cfg(any(feature = "dev", feature = "tools"))]
    fn is_still(
        &self,
        cell: [i32; 2],
        drawn: &DrawnTile,
        cover: Option<Vec<[u8; 2]>>,
        shape: &TerrainShape,
    ) -> bool {
        Self::of(cell, &source_of(drawn, shape.side(), cover), shape) == *self
    }
}

impl PushedGround {
    /// Keeps `file` as cell `cell`'s, on a terrain of `shape`.
    #[cfg(any(feature = "dev", feature = "tools"))]
    pub(crate) fn lay(
        &mut self,
        cell: [i32; 2],
        file: &sapphire_zone::terrain::TileFile,
        shape: &TerrainShape,
    ) {
        self.size = file.side.saturating_sub(1) as f32 * shape.spacing;
        self.spacing = shape.spacing;
        self.cells.insert(cell, Arc::new(PushedCell::of(cell, file, shape)));
    }

    /// Whether no cell was pushed.
    #[cfg(feature = "dev")]
    pub(crate) fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Between its samples, in metres: how far past a cell a point's ground reads it (a normal's neighbours).
    pub(crate) fn spacing(&self) -> f32 {
        self.spacing
    }

    /// The pushed cell world `(x, z)` lies in, if any.
    fn cell_at(&self, x: f32, z: f32) -> Option<&PushedCell> {
        if self.cells.is_empty() || !(x.is_finite() && z.is_finite()) {
            return None;
        }
        let cell = [(x / self.size).floor() as i32, (z / self.size).floor() as i32];
        self.cells.get(&cell).map(AsRef::as_ref)
    }

    /// The ground's height at world `(x, z)` where a pushed cell holds it (`Some`, itself `None` over a hole), by
    /// the field's own arithmetic ([`CookedTerrainField::height_at`]); `None` off every pushed cell, where the
    /// cook's field says.
    ///
    /// [`CookedTerrainField::height_at`]: sapphire_zone::terrain::CookedTerrainField::height_at
    pub(crate) fn height_at(&self, x: f32, z: f32) -> Option<Option<f32>> {
        self.cell_at(x, z).map(|cell| cell.field.height_at(x, z))
    }

    /// The cover at world `(x, z)` where a pushed cell holds it, the sample nearest it as
    /// `sapphire_zone::foliage::TileCover` reads a cooked tile's; `None` off every pushed cell.
    pub(crate) fn cover_at(&self, x: f32, z: f32) -> Option<[u8; 2]> {
        let cell = self.cell_at(x, z)?;
        let side = cell.field.side;
        let corner = cell.field.cells[0].coord;
        let sample = |at: f32, corner: i32| {
            let local = (at - corner as f32 * self.size) / self.spacing;
            (local.round().max(0.0) as u32).min(side - 1)
        };
        let (i, j) = (sample(x, corner[0]), sample(z, corner[1]));
        cell.cover.get((j * side + i) as usize).copied()
    }

    /// Each pushed cell's `[x, z]` and its control map's low 16 bits, for footsteps' layers.
    #[cfg(feature = "dev")]
    pub(crate) fn controls(&self) -> impl Iterator<Item = ([i32; 2], &[u16])> {
        self.cells.iter().map(|(cell, pushed)| (*cell, &pushed.control[..]))
    }

    /// Each pushed cell's ground as the collision world takes it (M6 W14d), in the cells' order: what a fight
    /// started, restarted or entered over them is handed ([`sapphire_gameplay::Simulation::edit_terrain`]).
    #[cfg(feature = "dev")]
    pub(crate) fn cell_edits(&self) -> Vec<sapphire_gameplay::TerrainCellEdit> {
        let edits = self.cells.values().flat_map(|pushed| &pushed.field.cells);
        let edit = |cell: &sapphire_zone::terrain::CookedFieldCell| sapphire_gameplay::TerrainCellEdit {
            cell: cell.coord,
            heights: cell.heights.clone(),
            holes: cell.holes.clone(),
        };
        edits.map(edit).collect()
    }
}

/// A zone coming next's ground layers, built on a job from its tiles (the
/// [module docs](self#the-grounds-layers-off-the-frame-m6-w13c)).
#[derive(Debug, Default)]
pub(crate) enum GroundBuild {
    /// Not started: its terrain isn't in yet.
    #[default]
    Unasked,
    /// On the async compute pool.
    Building(Receiver<Result<GroundLayers, String>>),
    /// Done: `None` for a zone naming no layer's kind, or a build that failed.
    Built(Option<Arc<GroundLayers>>),
}

impl GroundBuild {
    /// Starts building the layers `tiles` paint on the job system's async pool, which [`Self::follow`] picks up.
    fn start(tiles: Vec<CpuResident<TerrainTile>>) -> Self {
        let (sender, receiver) = mpsc::sync_channel(1);
        sapphire_jobs::spawn_async(move || {
            let built = GroundLayers::of_tiles(tiles.iter().map(CpuResident::view));
            // The zone may have gone, and its receiver with it: then nobody wants them.
            let _ = sender.send(built.map_err(|error| error.to_string()));
        });
        Self::Building(receiver)
    }

    /// Follows the build for `terrain`, whose table and tiles are in: starts it for a zone naming a layer's kind,
    /// and takes it once it's done. Whether it's done, or nothing need be built. A build that fails is warned of
    /// here, once.
    pub(crate) fn follow(&mut self, terrain: &ZoneTerrain, server: &AssetServer) -> bool {
        if let Self::Unasked = self {
            if !terrain.names_layers {
                *self = Self::Built(None);
                return true;
            }
            *self = match terrain.resident_tiles(server) {
                Some(tiles) => Self::start(tiles),
                None => Self::Building(failed("a tile's bytes aren't resident")),
            };
        }
        let Self::Building(receiver) = self else { return true };
        let built = match receiver.try_recv() {
            Ok(built) => built,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("its build stopped".to_owned()),
        };
        *self = Self::Built(match built {
            Ok(layers) => Some(Arc::new(layers)),
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, zone = %terrain.zone, error, "footsteps on a zone's terrain hear its one kind");
                None
            }
        });
        true
    }

    /// The layers, once built: `None` for a zone naming none, a build that failed or one not done.
    pub(crate) fn layers(&self) -> Option<&Arc<GroundLayers>> {
        match self {
            Self::Built(layers) => layers.as_ref(),
            Self::Unasked | Self::Building(_) => None,
        }
    }

    /// Takes the layers, once built ([`Self::layers`]).
    pub(crate) fn take(&mut self) -> Option<Arc<GroundLayers>> {
        match std::mem::take(self) {
            Self::Built(layers) => layers,
            Self::Unasked | Self::Building(_) => None,
        }
    }
}

/// A build that failed before it started, as [`GroundBuild::follow`] reads one that failed on its job.
fn failed(error: &str) -> Receiver<Result<GroundLayers, String>> {
    let (sender, receiver) = mpsc::sync_channel(1);
    let _ = sender.send(Err(error.to_owned()));
    receiver
}

/// The cooked table's bytes, as the renderer's layers lie in them.
struct TableBytes(CpuResident<TerrainLayers>);

impl AsRef<[u8]> for TableBytes {
    fn as_ref(&self) -> &[u8] {
        self.0.cooked_bytes()
    }
}

/// A cooked table's slot of textures as the renderer takes them, `cooked` read from `resident`, whose bytes the
/// layers stay in: refused for a format or swizzle it can't read.
fn layer_textures(
    resident: &CpuResident<TerrainLayers>,
    cooked: &sapphire_zone::terrain::ArchivedLayerTextures,
) -> Result<LayerTextures, String> {
    let format = cooked.format.to_native();
    let format =
        TextureFormat::from_vk_format(format).ok_or(format!("format {format} isn't one this reads"))?;
    let swizzle = Swizzle::from_ktx(&cooked.swizzle).ok_or("its swizzle isn't one this reads")?;
    let desc = TextureDesc {
        format,
        width: cooked.width.to_native(),
        height: cooked.height.to_native(),
        mip_level_count: cooked.levels.to_native(),
        swizzle,
    };
    // Each layer's place in the table's bytes, which its archived slice lies within.
    let bytes = resident.cooked_bytes();
    let start = bytes.as_ptr() as usize;
    let layers = cooked
        .layers
        .iter()
        .map(|layer| {
            let at =
                (layer.as_ptr() as usize).checked_sub(start).filter(|at| at + layer.len() <= bytes.len());
            at.map(|at| at..at + layer.len()).ok_or("a layer lies outside its table")
        })
        .collect::<Result<_, _>>()?;
    Ok(LayerTextures { desc, bytes: Arc::new(TableBytes(resident.clone())), layers })
}

/// The rectangle `coords` span on `grid`, at `terrain`'s spacing and heights: refused unless they fill it, each
/// cell once.
fn shape_of(
    grid: Grid,
    terrain: &sapphire_zone::terrain::ArchivedCookedZoneTerrain,
    coords: &[[i32; 2]],
) -> Result<TerrainShape, String> {
    let (first, cells) = span(coords)?;
    Ok(TerrainShape {
        first,
        cells,
        cell_size: grid.cell_size,
        spacing: terrain.spacing.to_native(),
        height_min: terrain.height_min.to_native(),
        height_max: terrain.height_max.to_native(),
    })
}

/// The first cell and the cells across and down that a terrain's tiles at `coords` cover: refused unless they
/// fill that rectangle, each once.
fn span(coords: &[[i32; 2]]) -> Result<([i32; 2], [u32; 2]), String> {
    let least = |axis: usize| coords.iter().map(|coord| coord[axis]).min();
    let most = |axis: usize| coords.iter().map(|coord| coord[axis]).max();
    let (Some(x0), Some(z0), Some(x1), Some(z1)) = (least(0), least(1), most(0), most(1)) else {
        return Err("its terrain has no cells".to_owned());
    };
    let width = x1.abs_diff(x0).checked_add(1).ok_or("its terrain is too wide")?;
    let depth = z1.abs_diff(z0).checked_add(1).ok_or("its terrain is too deep")?;
    let cells = [width, depth];
    let area = u64::from(width) * u64::from(depth);
    if area > coords.len() as u64 {
        return Err(format!("its terrain's {} cells don't fill the {cells:?} they span", coords.len()));
    }
    // At most one flag per input. Extra coordinates still identify the duplicate below.
    let mut seen = vec![false; area as usize];
    for &[x, z] in coords {
        let place = z.abs_diff(z0) as usize * cells[0] as usize + x.abs_diff(x0) as usize;
        if std::mem::replace(&mut seen[place], true) {
            return Err(format!("its terrain has cell ({x}, {z}) twice"));
        }
    }
    Ok(([x0, z0], cells))
}

/// Lays a push's runs (M6 W14b) on `live`'s tiles, a cell's tile from `drawn` where `live` has none: all or none,
/// each cell's runs in order (`apply_writes`, each checked as a file's write). Refused for tiles not `side` samples a
/// side (a mobile cook's are half the source's), more tiles than the terrain's `cells`, a cell named twice, a cell
/// `drawn` lacks or a run its file refuses. Returns each cell's new file, in the push's order.
#[cfg(feature = "dev")]
pub(crate) fn lay_runs(
    edit: &sapphire_livelink::protocol::TerrainEdit,
    side: u32,
    cells: usize,
    live: &std::collections::BTreeMap<[i32; 2], sapphire_zone::terrain::TileFile>,
    drawn: impl Fn([i32; 2]) -> Option<sapphire_zone::terrain::TileFile>,
) -> Result<Vec<([i32; 2], sapphire_zone::terrain::TileFile)>, String> {
    use sapphire_zone::terrain::edit::{Write, apply_writes};

    if edit.side != side {
        return Err(format!("its tiles are {} samples a side, and the zone's cook's {side}", edit.side));
    }
    if edit.tiles.len() > cells {
        return Err(format!("it names {} tiles, and the terrain has {cells}", edit.tiles.len()));
    }
    let mut files: Vec<([i32; 2], sapphire_zone::terrain::TileFile)> = Vec::with_capacity(edit.tiles.len());
    for tile in &edit.tiles {
        let [x, z] = tile.cell;
        if files.iter().any(|(cell, _)| *cell == tile.cell) {
            return Err(format!("it names cell ({x}, {z}) twice"));
        }
        let mut file = match live.get(&tile.cell) {
            Some(file) => file.clone(),
            None => drawn(tile.cell).ok_or_else(|| format!("cell ({x}, {z}) isn't its terrain's"))?,
        };
        let writes: Vec<Write> = tile
            .writes
            .iter()
            .map(|write| Write { at: write.at as usize, bytes: write.bytes.clone() })
            .collect();
        apply_writes(&mut file, &writes).map_err(|error| format!("cell ({x}, {z}): {error}"))?;
        files.push((tile.cell, file));
    }
    Ok(files)
}

/// The tiles of `live` the cook's differ from, to lay again after a re-give (M6 W14b): the renderer's (`drawn`) and
/// the cook's `cover`, which the renderer doesn't hold. The rest, the cook having caught up with them or the terrain
/// lacking them, are dropped from `live`.
#[cfg(any(feature = "dev", feature = "tools"))]
fn still_live(
    live: &mut std::collections::BTreeMap<[i32; 2], sapphire_zone::terrain::TileFile>,
    drawn: impl Fn([i32; 2]) -> Option<DrawnTile>,
    cover: impl Fn([i32; 2]) -> Option<Vec<[u8; 2]>>,
) -> Vec<([i32; 2], DrawnTile)> {
    live.retain(|&cell, file| {
        drawn(cell).is_some_and(|tile| {
            tile.heights != file.heights
                || tile.control != file.control
                || tile.tint != file.tint
                || cover(cell).is_none_or(|cover| cover != file.cover)
        })
    });
    live.iter().map(|(cell, file)| (*cell, drawn_of(file))).collect()
}

/// A drawn tile as a source file of `side` samples a side, its cover `cover` (the cook's: the renderer holds
/// none), or none where that's missing or of another size.
#[cfg(any(feature = "dev", feature = "tools"))]
fn source_of(drawn: &DrawnTile, side: u32, cover: Option<Vec<[u8; 2]>>) -> sapphire_zone::terrain::TileFile {
    let samples = drawn.heights.len();
    sapphire_zone::terrain::TileFile {
        side,
        control: drawn.control.clone(),
        tint: drawn.tint.clone(),
        heights: drawn.heights.clone(),
        cover: cover.filter(|cover| cover.len() == samples).unwrap_or_else(|| vec![[0; 2]; samples]),
    }
}

/// A source file's tile as the renderer draws it.
#[cfg(any(feature = "dev", feature = "tools"))]
fn drawn_of(file: &sapphire_zone::terrain::TileFile) -> DrawnTile {
    DrawnTile { heights: file.heights.clone(), control: file.control.clone(), tint: file.tint.clone() }
}

/// A source file's ground as the collision world takes it: its heights and holes (`field_cell`).
#[cfg(feature = "dev")]
fn ground_of(
    [x, z]: [i32; 2],
    file: &sapphire_zone::terrain::TileFile,
) -> sapphire_gameplay::TerrainCellEdit {
    let cell = sapphire_zone::terrain::field_cell(sapphire_zone::CellCoord { x, z }, file);
    sapphire_gameplay::TerrainCellEdit { cell: cell.coord, heights: cell.heights, holes: cell.holes }
}

/// Whether a terrain last given (or refused) at `given`'s versions is given again at `generations`, a renderer
/// holding a terrain or not: `None` when it holds these already, or they were refused; else whether they're a later
/// version than it gave (a cooked pack landing), not the first give nor the same versions given again to a renderer
/// that lost its terrain (a new device).
fn give_again(
    given: Option<(TerrainVersions, bool)>,
    generations: TerrainVersions,
    has_terrain: bool,
) -> Option<bool> {
    match given {
        Some((given, refused)) if given == generations && (refused || has_terrain) => None,
        _ => Some(given.is_some_and(|(given, _)| given != generations)),
    }
}

#[cfg(test)]
mod tests {
    use sapphire_assets::AssetId;

    use super::{StandIns, give_again, span};

    /// A push's runs (M6 W14b) for cell `cell`: each `(sample, height)` written into the heights channel.
    #[cfg(feature = "dev")]
    fn raise(cell: [i32; 2], samples: &[(usize, u16)]) -> sapphire_livelink::protocol::TileWrites {
        let heights = sapphire_zone::terrain::tile::channel_offsets(SIDE)[2];
        let writes = samples
            .iter()
            .map(|&(sample, height)| sapphire_livelink::protocol::TileWrite {
                at: (heights + 2 * sample) as u32,
                bytes: height.to_le_bytes().to_vec(),
            })
            .collect();
        sapphire_livelink::protocol::TileWrites { cell, writes }
    }

    #[cfg(feature = "dev")]
    const SIDE: u32 = 5;

    /// The cook's tile: flat, one layer, no tint.
    #[cfg(feature = "dev")]
    fn cooked() -> sapphire_zone::terrain::TileFile {
        let samples = (SIDE * SIDE) as usize;
        sapphire_zone::terrain::TileFile {
            side: SIDE,
            control: vec![0; samples],
            tint: vec![[255; 4]; samples],
            heights: vec![100; samples],
            cover: vec![[0; 2]; samples],
        }
    }

    #[cfg(feature = "dev")]
    fn push(tiles: Vec<sapphire_livelink::protocol::TileWrites>) -> sapphire_livelink::protocol::TerrainEdit {
        sapphire_livelink::protocol::TerrainEdit { zone: AssetId::from_bytes([7; 16]), side: SIDE, tiles }
    }

    /// The cook's tiles of a 2 × 1 terrain, as the renderer would hold them after a re-give.
    #[cfg(feature = "dev")]
    fn drawn(cell: [i32; 2]) -> Option<sapphire_zone::terrain::TileFile> {
        (cell == [0, 0] || cell == [1, 0]).then(cooked)
    }

    /// Their cover, as the cook has it.
    #[cfg(feature = "dev")]
    fn cover(cell: [i32; 2]) -> Option<Vec<[u8; 2]>> {
        drawn(cell).map(|file| file.cover)
    }

    /// M6 W14b, a fix after its review: a push is laid on the tiles as the pushes left them, never on the tile the
    /// renderer draws now, so the cook's tiles given again between two pushes (a pack landing from an older save, a
    /// tier change) lose no dab, from the drawing (laid again) or from the fight (each cell's ground has both).
    #[cfg(feature = "dev")]
    #[test]
    fn a_push_is_laid_on_the_live_tiles_and_laid_again_over_an_older_cook() {
        use std::collections::BTreeMap;

        use super::{ground_of, lay_runs, still_live};

        // A drawn tile is its source file with the cook's cover, which the renderer doesn't hold (M6 W14c: grass
        // reads it), or none where there's none: what a cell's first push starts from.
        assert_eq!(super::source_of(&super::drawn_of(&cooked()), SIDE, None), cooked());
        let covered = sapphire_zone::terrain::TileFile { cover: vec![[200, 1]; 25], ..cooked() };
        let kept = super::source_of(&super::drawn_of(&covered), SIDE, Some(covered.cover.clone()));
        assert_eq!(kept, covered, "the cook's cover kept");
        let mut live = BTreeMap::new();
        let first = lay_runs(&push(vec![raise([0, 0], &[(0, 1000)])]), SIDE, 2, &live, drawn).expect("taken");
        live.extend(first);
        // The renderer took the cook's tiles again: the edited tile differs from them, so it's laid again.
        let again = still_live(&mut live, |cell| drawn(cell).map(|file| super::drawn_of(&file)), cover);
        assert_eq!(again.len(), 1);
        assert_eq!((again[0].0, again[0].1.heights[0]), ([0, 0], 1000));
        // A later push lands on the live tile, not the cook's: both dabs hold, drawn and collided.
        let second =
            lay_runs(&push(vec![raise([0, 0], &[(1, 2000)])]), SIDE, 2, &live, drawn).expect("taken");
        assert_eq!(&second[0].1.heights[..3], &[1000, 2000, 100]);
        let ground = ground_of(second[0].0, &second[0].1);
        assert_eq!((ground.cell, &ground.heights[..3]), ([0, 0], &[1000, 2000, 100][..]));
        live.extend(second);
        // A cook that caught up drops the tile: nothing to lay again, and the next push starts from the cook's.
        let caught_up = live[&[0, 0]].clone();
        let again =
            still_live(&mut live, |_| Some(super::drawn_of(&caught_up)), |_| Some(caught_up.cover.clone()));
        assert!(again.is_empty());
        assert!(live.is_empty());
    }

    /// A pushed cell the cook caught up with is the ground the cook has until a later cook changes it again, in its
    /// heights, its layers or its cover.
    #[cfg(any(feature = "dev", feature = "tools"))]
    #[test]
    fn a_later_cook_overtakes_a_pushed_cell_it_caught_up_with() {
        use sapphire_render::terrain::TerrainShape;
        use sapphire_zone::terrain::{Control, TileFile};

        let shape = TerrainShape {
            first: [0, 0],
            cells: [2, 1],
            cell_size: 16.0,
            spacing: 1.0,
            height_min: 0.0,
            height_max: 100.0,
        };
        let file = TileFile::filled(shape.side(), Control::default(), [255; 4], 6_554, [255, 0]);
        let pushed = super::PushedCell::of([1, 0], &file, &shape);
        let still = |file: &TileFile| {
            pushed.is_still([1, 0], &super::drawn_of(file), Some(file.cover.clone()), &shape)
        };
        assert!(still(&file), "the cook caught up");
        let mut later = file.clone();
        later.heights[0] += 1;
        assert!(!still(&later), "its heights");
        let mut later = file.clone();
        later.control[0] = Control { base: 1, ..Control::default() }.pack();
        assert!(!still(&later), "its layers");
        let mut later = file.clone();
        later.cover[0] = [0, 0];
        assert!(!still(&later), "its cover");
    }

    /// Grass painted alone changes nothing the renderer draws, but the tile is still ahead of its cook: dropped, the
    /// next push would start from the cook's cover and take the grass painted before it away.
    #[cfg(feature = "dev")]
    #[test]
    fn a_push_of_cover_alone_outlives_the_cook_given_again() {
        use std::collections::BTreeMap;

        use super::{lay_runs, still_live};

        let paint = |sample: usize| {
            let at = sapphire_zone::terrain::tile::channel_offsets(SIDE)[3] + 2 * sample;
            let write = sapphire_livelink::protocol::TileWrite { at: at as u32, bytes: vec![255, 1] };
            push(vec![sapphire_livelink::protocol::TileWrites { cell: [0, 0], writes: vec![write] }])
        };
        let mut live = BTreeMap::new();
        live.extend(lay_runs(&paint(0), SIDE, 2, &live, drawn).expect("taken"));
        still_live(&mut live, |cell| drawn(cell).map(|file| super::drawn_of(&file)), cover);
        let second = lay_runs(&paint(1), SIDE, 2, &live, drawn).expect("taken");
        assert_eq!(&second[0].1.cover[..3], &[[255, 1], [255, 1], [0, 0]], "both dabs");
        // A cook with the same cover has caught up.
        let caught_up = live[&[0, 0]].clone();
        still_live(&mut live, |_| Some(super::drawn_of(&caught_up)), |_| Some(caught_up.cover.clone()));
        assert!(live.is_empty());
    }

    /// M6 W14b, a fix after its review: refused whole, before anything is laid, for another side, more tiles than the
    /// terrain has, a cell named twice (each would start from the same tile, and a frame of them could hold any
    /// number), a cell the terrain lacks, and a run past its tile.
    #[cfg(feature = "dev")]
    #[test]
    fn a_push_is_refused_whole_for_a_repeated_cell_or_more_tiles_than_the_terrain() {
        use std::collections::BTreeMap;

        use super::lay_runs;

        let live = BTreeMap::new();
        let refused = |edit: sapphire_livelink::protocol::TerrainEdit| {
            lay_runs(&edit, SIDE, 2, &live, drawn).expect_err("refused")
        };
        let halved =
            sapphire_livelink::protocol::TerrainEdit { side: 3, ..push(vec![raise([0, 0], &[(0, 1)])]) };
        assert!(refused(halved).contains("3 samples a side"));
        let many = push(vec![raise([0, 0], &[]), raise([1, 0], &[]), raise([2, 0], &[])]);
        assert!(refused(many).contains("3 tiles, and the terrain has 2"));
        let twice = push(vec![raise([0, 0], &[(0, 1)]), raise([0, 0], &[(1, 2)])]);
        assert!(refused(twice).contains("cell (0, 0) twice"));
        assert!(refused(push(vec![raise([5, 5], &[(0, 1)])])).contains("cell (5, 5) isn't its terrain's"));
        let end = sapphire_zone::terrain::tile::file_len(SIDE) as u32;
        let past = sapphire_livelink::protocol::TileWrites {
            cell: [1, 0],
            writes: vec![sapphire_livelink::protocol::TileWrite { at: end - 1, bytes: vec![0; 2] }],
        };
        assert!(refused(push(vec![past])).contains("cell (1, 0)"));
    }

    #[test]
    fn a_refused_terrain_draws_its_stand_ins_and_a_taken_one_hides_them_again() {
        let [a, b] = [AssetId::from_bytes([1; 16]), AssetId::from_bytes([2; 16])];
        let mut stand_ins = StandIns::default();
        stand_ins.read([b, a, b]);
        assert_eq!(stand_ins.undrawn, [a, b]);
        assert!(stand_ins.take_moved() && !stand_ins.take_moved());
        // The same list read again moves nothing: the cells stay as they were placed.
        stand_ins.read([a, b]);
        assert!(!stand_ins.take_moved());
        // A refusal draws them: the stage places the cells again.
        stand_ins.refused();
        assert!(stand_ins.undrawn.is_empty() && stand_ins.take_moved());
        stand_ins.refused();
        assert!(!stand_ins.take_moved());
        // The next version the renderer takes hides them again.
        stand_ins.read([a, b]);
        assert_eq!(stand_ins.undrawn, [a, b]);
        assert!(stand_ins.take_moved());
    }

    #[test]
    fn a_terrain_spans_the_rectangle_its_cells_fill_each_once() {
        let coords = [[-1, 2], [0, 2], [1, 2], [-1, 3], [0, 3], [1, 3]];
        assert_eq!(span(&coords), Ok(([-1, 2], [3, 2])));
        // In any order.
        let mut shuffled = coords;
        shuffled.reverse();
        assert_eq!(span(&shuffled), Ok(([-1, 2], [3, 2])));
        assert!(span(&[]).unwrap_err().contains("no cells"));
        assert!(span(&[[0, 0], [1, 0], [0, 0]]).unwrap_err().contains("(0, 0) twice"));
        assert!(span(&[[0, 0], [1, 1]]).unwrap_err().contains("don't fill"));
        assert!(span(&[[-30_000, -30_000], [30_000, 30_000]]).unwrap_err().contains("don't fill"));
        assert!(span(&[[i32::MIN, 0], [i32::MAX, 0]]).is_err());
    }

    /// M6 W14d (a fix after its first review): a terrain's follow says it took a later version once, when its versions
    /// move (a cooked pack landing), and never for the first give, the same versions given again to a renderer that
    /// lost its terrain (a new device), or versions it holds or refused.
    #[test]
    fn a_later_version_is_said_once_and_a_new_device_is_not_a_later_version() {
        let old = super::TerrainVersions { table_and_tiles: 7, material: None };
        let new = super::TerrainVersions { table_and_tiles: 8, material: None };
        assert_eq!(give_again(None, old, false), Some(false), "the first give");
        assert_eq!(give_again(Some((old, false)), old, true), None, "held already");
        assert_eq!(give_again(Some((old, true)), old, false), None, "refused at these versions");
        assert_eq!(
            give_again(Some((old, false)), old, false),
            Some(false),
            "a new device: the same versions again"
        );
        assert_eq!(give_again(Some((old, false)), new, true), Some(true), "a cooked pack landed");
        assert_eq!(give_again(Some((old, true)), new, false), Some(true), "a later version after a refusal");
        assert_eq!(give_again(Some((new, false)), new, true), None, "once");
    }

    #[test]
    fn switching_materials_cannot_hide_a_table_and_tile_edit() {
        let [a, b] = [AssetId::from_bytes([1; 16]), AssetId::from_bytes([2; 16])];
        let old = super::TerrainVersions { table_and_tiles: 0, material: Some((a, 2)) };
        for material in [None, Some((b, 0))] {
            let new = super::TerrainVersions { table_and_tiles: 2, material };
            assert_eq!(give_again(Some((old, false)), new, true), Some(true));
            assert_eq!(give_again(Some((new, false)), new, true), None);
        }
        let replaced = super::TerrainVersions { material: Some((b, 2)), ..old };
        assert_eq!(give_again(Some((old, false)), replaced, true), Some(true));
    }
}
