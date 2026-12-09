//! A terrain's edits from the editor's commands (M6 W14): [`Command::TerrainEdit`] strokes the current terrain
//! document's tiles, and [`Command::TerrainTiles`] writes the tiles it lacks ([`crate::terrain`]). The tiles keep
//! one history with the document, and a save and a close of it take them, as a foliage document's do
//! ([`Editor::history_members`]). No pane yet: T13b's brush draws a stroke on the viewport.

use sapphire_assets::AssetId;
use sapphire_zone::TerrainDocument;
use sapphire_zone::terrain::edit::{Brush, Edit};

use super::Editor;
#[cfg(doc)]
use crate::commands::Command;
use crate::terrain;

impl Editor {
    /// The current document, if it's a terrain document.
    fn current_terrain(&self) -> Option<AssetId> {
        self.current.filter(|id| self.documents.get::<TerrainDocument>(*id).is_some())
    }

    pub(super) fn terrain_edit(&mut self, edit: Edit, brush: &Brush) {
        let Some(id) = self.current_terrain() else {
            return self.refuse("no terrain document to edit");
        };
        if !self.take_typed() {
            return;
        }
        let result = terrain::stroke(&mut self.documents, id, edit, brush).map(|_| ());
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
