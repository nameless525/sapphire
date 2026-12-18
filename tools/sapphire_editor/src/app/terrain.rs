//! A terrain's edits from the editor's commands (M6 W14): [`Command::TerrainEdit`] strokes the tiles of the current
//! terrain document, or of the current zone's terrain (M6 T13b, opened if it isn't), and [`Command::TerrainTiles`]
//! writes the tiles the current terrain lacks ([`crate::terrain`]). The tiles keep one history with the document, and
//! the document with the zone naming it, and a save and a close of it take them, as a foliage document's do
//! ([`Editor::history_members`]). The brush on the zone's viewport strokes the same way, a dab a stroke
//! ([`crate::brush`]).

use sapphire_assets::AssetId;
use sapphire_document::{Document, Kind};
use sapphire_zone::terrain::edit::{Brush, Edit};
use sapphire_zone::{TerrainDocument, ZoneDocument};

use super::Editor;
#[cfg(doc)]
use crate::commands::Command;
use crate::terrain;

impl Editor {
    /// The current document, if it's a terrain document.
    fn current_terrain(&self) -> Option<AssetId> {
        self.current.filter(|id| self.documents.get::<TerrainDocument>(*id).is_some())
    }

    /// The terrain a stroke paints: the current document if it's a terrain document, else the terrain the current
    /// zone names, opened if it isn't open (M6 T13b); or why there's none.
    pub(super) fn stroked_terrain(&mut self) -> Result<AssetId, String> {
        if let Some(terrain) = self.current_terrain() {
            return Ok(terrain);
        }
        let zone = self.current_zone().ok_or("no terrain document or zone to edit")?;
        let named =
            self.documents.get::<ZoneDocument>(zone).and_then(Document::value).and_then(|zone| zone.terrain);
        let terrain = named.ok_or("the zone names no terrain")?;
        self.open_named(terrain, Kind::Terrain)
    }

    /// Document `id`, a `kind` under the editor's roots, opened beside what's open if it isn't (M6 T13b): what a zone
    /// names that its brush paints, as a zone's colliders open for a drag.
    pub(super) fn open_named(&mut self, id: AssetId, kind: Kind) -> Result<AssetId, String> {
        let check = |path: &std::path::Path| {
            (Kind::of(path) == Some(kind))
                .then_some(id)
                .ok_or_else(|| format!("{id} isn't a {kind:?} document"))
        };
        if let Some(path) = self.documents.path(id) {
            return check(path);
        }
        let path = self.documents.find(id).ok_or_else(|| format!("{id} isn't under the editor's roots"))?;
        check(&path)?;
        let opened = kind.open(&mut self.documents, &path).map_err(|error| error.to_string())?;
        if opened != id {
            return Err(format!("the file for {id} now has ID {opened}"));
        }
        Ok(id)
    }

    pub(super) fn terrain_edit(&mut self, edit: Edit, brush: &Brush) {
        if !self.take_typed() {
            return;
        }
        let id = match self.stroked_terrain() {
            Ok(id) => id,
            Err(why) => return self.refuse(why),
        };
        // A command is a stroke of its own: each tile it writes goes to a game whole.
        self.live_whole.clear();
        let result = terrain::stroke(&mut self.documents, id, edit, brush)
            .map(|stroked| self.live_terrain(id, stroked));
        self.after_property_edit(Some(id), result);
    }

    pub(super) fn terrain_tiles(&mut self, height: f32, layer: u8) {
        let Some(id) = self.current_terrain() else {
            return self.refuse("no terrain document to write tiles for");
        };
        if !self.take_typed() {
            return;
        }
        let result = terrain::write_tiles(&mut self.documents, id, height, layer).map(|_| ());
        self.after_property_edit(Some(id), result);
    }
}
