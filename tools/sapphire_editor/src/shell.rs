//! The docked panes: what's where, which tab shows, and a layout that lasts.
//!
//! `egui_tiles` does the docking. Every pane has a tab, even one alone, so it has something to drag and close
//! by. A pane closed here isn't gone: [`Shell::open`] brings it back. What a pane draws is [`PaneUi`]'s, so the
//! layout is tested without an editor behind it.
//!
//! A layout is RON and isn't a document: `Tiles` keeps a hash map, so its bytes vary, and nothing commits one.
//! One that doesn't read is refused, and leaves the layout there.

use egui_tiles::{Container, LinearDir, Tile, TileId, Tiles, Tree, UiResponse};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// What a pane shows. There's one of each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Pane {
    /// Every document and asset under the roots.
    Browser,
    /// The moves of the document on the timeline.
    Moves,
    /// The placements of the zone being edited.
    Zone,
    /// T3's timeline.
    Timeline,
    /// The tracks of the timeline document being edited, and its playhead.
    Sequencer,
    /// How the look-dev stage shows the day or light rigs being edited, and their keys (M6 T15a).
    Look,
    /// How the screen being edited previews, and what its paths read.
    Screen,
    /// The simulation's run of the selected move.
    Preview,
    /// The real renderer, on the arena.
    Viewport,
    /// The entry selected on the timeline.
    Inspector,
    /// Every property of the current document, whatever its kind.
    Properties,
    /// A device's cvars.
    Cvars,
    /// What a device says.
    Device,
    /// What's wrong with the open documents and the last cook, by document and field (M6 T6).
    Problems,
    /// Every cue and bus, and beside them the slot audition fills (M6 T18).
    Audio,
    /// The animation graph being edited on the node canvas, with what the viewport's character plays in it
    /// (M6 T17b).
    Graph,
    /// The effects of the library being edited, their layers and curves, and how the look-dev stage plays one
    /// (M6 T14).
    Effects,
    /// A weather library's states and the zone's schedule and regions over them, scrubbed through a day on the
    /// look-dev stage with the atmosphere volumes' looks (M6 Y8).
    Weather,
    /// A foliage document's kinds, layers and rules, and a cell's plan as the last cook placed it (M6 G7).
    Foliage,
    /// The current zone's water: its bodies, their materials' waves and probes, its rivers as the last cook read
    /// them, and the water's debug views (M6 H7).
    Water,
}

impl Pane {
    /// Whether it shows the moves on the timeline: the list of its moves, the timeline itself or its preview. A press
    /// in one gives the timeline its keys.
    #[must_use]
    pub const fn shows_the_moves(self) -> bool {
        matches!(self, Self::Moves | Self::Timeline | Self::Preview)
    }

    pub const ALL: [Self; 20] = [
        Self::Browser,
        Self::Moves,
        Self::Zone,
        Self::Timeline,
        Self::Sequencer,
        Self::Look,
        Self::Screen,
        Self::Preview,
        Self::Viewport,
        Self::Inspector,
        Self::Properties,
        Self::Cvars,
        Self::Device,
        Self::Problems,
        Self::Audio,
        Self::Graph,
        Self::Effects,
        Self::Weather,
        Self::Foliage,
        Self::Water,
    ];

    /// Its tab's title.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Browser => "Assets",
            Self::Moves => "Moves",
            Self::Zone => "Zone",
            Self::Timeline => "Timeline",
            Self::Sequencer => "Sequencer",
            Self::Look => "Look",
            Self::Screen => "Screen",
            Self::Preview => "Preview",
            Self::Viewport => "Viewport",
            Self::Inspector => "Inspector",
            Self::Properties => "Properties",
            Self::Cvars => "Cvars",
            Self::Device => "Device",
            Self::Problems => "Problems",
            Self::Audio => "Audio",
            Self::Graph => "Graph",
            Self::Effects => "Effects",
            Self::Weather => "Weather",
            Self::Foliage => "Foliage",
            Self::Water => "Water",
        }
    }
}

/// What draws the panes.
pub trait PaneUi {
    fn pane_ui(&mut self, ui: &mut egui::Ui, pane: Pane);

    /// A pane's tab was asked to close by its button: whether it closes now. The editor says no and closes it
    /// by its command, once the panes have drawn.
    fn close_asked(&mut self, _pane: Pane) -> bool {
        true
    }
}

/// A layout that can't be read or written.
#[derive(Debug, thiserror::Error)]
pub enum LayoutError {
    #[error("writing the layout: {0}")]
    Write(#[from] ron::Error),
    #[error("reading the layout: {0}")]
    Read(#[from] ron::error::SpannedError),
    #[error("invalid layout: {0}")]
    Invalid(&'static str),
}

/// The docked panes.
#[derive(Debug)]
pub struct Shell {
    pub tree: Tree<Pane>,
}

impl Shell {
    /// The first layout: documents, and moves, a zone's placements, a screen's preview, the look pane, the effects
    /// pane or the weather pane, on the left, the preview (or the viewport, or the audio pane) over the timeline or the
    /// sequencer beside the graph pane, and what's selected and what the device says on the right.
    #[must_use]
    pub fn new() -> Self {
        const LEFT: f32 = 0.16;
        const RIGHT: f32 = 0.22;
        const TIMELINE: f32 = 0.42;
        let mut tiles = Tiles::default();
        let browser = tiles.insert_pane(Pane::Browser);
        let moves = tiles.insert_pane(Pane::Moves);
        let zone = tiles.insert_pane(Pane::Zone);
        let screen = tiles.insert_pane(Pane::Screen);
        let look = tiles.insert_pane(Pane::Look);
        let effects = tiles.insert_pane(Pane::Effects);
        let weather = tiles.insert_pane(Pane::Weather);
        let foliage = tiles.insert_pane(Pane::Foliage);
        let water = tiles.insert_pane(Pane::Water);
        let lists = tiles.insert_tab_tile(vec![moves, zone, screen, look, effects, weather, foliage, water]);
        let left = tiles.insert_vertical_tile(vec![browser, lists]);
        // The preview stays in front: a viewport makes a stage when it's first shown, and no sooner.
        let preview = tiles.insert_pane(Pane::Preview);
        let viewport = tiles.insert_pane(Pane::Viewport);
        let audio = tiles.insert_pane(Pane::Audio);
        let preview = tiles.insert_tab_tile(vec![preview, viewport, audio]);
        let timeline = tiles.insert_pane(Pane::Timeline);
        let sequencer = tiles.insert_pane(Pane::Sequencer);
        let timeline = tiles.insert_tab_tile(vec![timeline, sequencer]);
        // The graph pane has a tile of its own, so the viewport's character plays beside it (M6 T17b).
        let graph = tiles.insert_pane(Pane::Graph);
        let below = tiles.insert_horizontal_tile(vec![timeline, graph]);
        share(&mut tiles, below, &[(timeline, 0.55), (graph, 0.45)]);
        let middle = tiles.insert_vertical_tile(vec![preview, below]);
        share(&mut tiles, middle, &[(preview, 1.0 - TIMELINE), (below, TIMELINE)]);
        let side = vec![
            tiles.insert_pane(Pane::Inspector),
            tiles.insert_pane(Pane::Properties),
            tiles.insert_pane(Pane::Cvars),
            tiles.insert_pane(Pane::Problems),
        ];
        let side = tiles.insert_tab_tile(side);
        let device = tiles.insert_pane(Pane::Device);
        let right = tiles.insert_vertical_tile(vec![side, device]);
        share(&mut tiles, right, &[(side, 0.65), (device, 0.35)]);
        let root = tiles.insert_horizontal_tile(vec![left, middle, right]);
        share(&mut tiles, root, &[(left, LEFT), (middle, 1.0 - LEFT - RIGHT), (right, RIGHT)]);
        Self { tree: Tree::new(egui::Id::unique("shell"), root, tiles) }
    }

    /// Nothing at all, standing in while a pass has the real one out: see [`Self::ui`]'s callers.
    #[must_use]
    pub(crate) fn taken() -> Self {
        Self { tree: Tree::empty(egui::Id::unique("no shell")) }
    }

    /// A pane's tile, if it's open.
    #[must_use]
    pub fn find(&self, pane: Pane) -> Option<TileId> {
        self.tree.tiles.find_pane(&pane)
    }

    /// Whether it's showing or a tab away.
    #[must_use]
    pub fn is_open(&self, pane: Pane) -> bool {
        self.find(pane).is_some()
    }

    /// Splits `target`'s tile in two along `direction`, with `pane` as its second half, closing it wherever it
    /// was. Nothing happens if that's `target` itself.
    pub fn split(&mut self, target: TileId, pane: Pane, direction: LinearDir) {
        if self.find(pane) == Some(target) {
            return;
        }
        self.close(pane);
        let Some(tile) = self.tree.tiles.remove(target) else { return };
        let moved = self.tree.tiles.insert_new(tile);
        let added = self.tree.tiles.insert_pane(pane);
        let container = Container::new_linear(direction, vec![moved, added]);
        // The tile keeps its ID, so whatever holds it, the root included, holds the split now.
        self.tree.tiles.insert(target, Tile::Container(container));
    }

    /// Brings `pane` back, or shows it if it's a tab away; one the layout doesn't have goes beside the tile that
    /// holds `beside` (T17b: Graph beside the timeline's tabs, for a layout saved before it or with it closed),
    /// sharing it half and half, or at the root without one.
    pub fn open_beside(&mut self, pane: Pane, beside: Pane) {
        if self.find(pane).is_some() {
            self.open(pane);
            return;
        }
        let Some(tile) = self.find(beside) else {
            self.open(pane);
            return;
        };
        let target = self.tree.tiles.parent_of(tile).unwrap_or(tile);
        self.split(target, pane, LinearDir::Horizontal);
    }

    /// Brings a pane back, or shows it if it's a tab away. A new one goes at the end of what's at the root.
    pub fn open(&mut self, pane: Pane) {
        if let Some(tile) = self.find(pane) {
            let _ = self.tree.make_active(|id, _| id == tile);
            return;
        }
        let added = self.tree.tiles.insert_pane(pane);
        match self.tree.root() {
            None => self.tree.root = Some(added),
            Some(root) => {
                if let Some(Tile::Container(container)) = self.tree.tiles.get_mut(root) {
                    container.add_child(added);
                } else {
                    let holder = self.tree.tiles.insert_horizontal_tile(vec![root, added]);
                    self.tree.root = Some(holder);
                }
            }
        }
    }

    /// Closes a pane.
    pub fn close(&mut self, pane: Pane) {
        if let Some(tile) = self.find(pane) {
            self.tree.remove_recursively(tile);
        }
    }

    /// The layout as RON.
    pub fn save_layout(&self) -> Result<String, LayoutError> {
        Ok(ron::ser::to_string_pretty(&self.tree, ron::ser::PrettyConfig::new())?)
    }

    /// Takes a layout saved by [`Self::save_layout`]. One that doesn't read leaves this one.
    pub fn restore_layout(&mut self, layout: &str) -> Result<(), LayoutError> {
        let tree: Tree<Pane> = ron::from_str(layout)?;
        let mut visited = HashSet::new();
        let mut panes = HashSet::new();
        let mut pending: Vec<TileId> = tree.root().into_iter().collect();
        while let Some(id) = pending.pop() {
            if !visited.insert(id) {
                return Err(LayoutError::Invalid("a tile has more than one parent or forms a cycle"));
            }
            match tree.tiles.get(id) {
                None => return Err(LayoutError::Invalid("a referenced tile is missing")),
                Some(Tile::Pane(pane)) => {
                    if !panes.insert(*pane) {
                        return Err(LayoutError::Invalid("a pane occurs more than once"));
                    }
                }
                Some(Tile::Container(container)) => pending.extend(container.children().copied()),
            }
        }
        if visited.len() != tree.tiles.iter().count() {
            return Err(LayoutError::Invalid("some tiles aren't reachable from the root"));
        }
        self.tree = tree;
        Ok(())
    }

    /// Draws the panes.
    pub fn ui(&mut self, ui: &mut egui::Ui, panes: &mut dyn PaneUi) {
        let mut behavior = Behavior { panes };
        self.tree.ui(&mut behavior, ui);
    }
}

impl Default for Shell {
    fn default() -> Self {
        Self::new()
    }
}

/// Gives a linear container's children their shares.
fn share(tiles: &mut Tiles<Pane>, container: TileId, shares: &[(TileId, f32)]) {
    if let Some(Tile::Container(Container::Linear(linear))) = tiles.get_mut(container) {
        for (child, share) in shares {
            linear.shares.set_share(*child, *share);
        }
    }
}

struct Behavior<'a> {
    panes: &'a mut dyn PaneUi,
}

impl egui_tiles::Behavior<Pane> for Behavior<'_> {
    fn pane_ui(&mut self, ui: &mut egui::Ui, _tile: TileId, pane: &mut Pane) -> UiResponse {
        self.panes.pane_ui(ui, *pane);
        UiResponse::None
    }

    fn tab_title_for_pane(&mut self, pane: &Pane) -> egui::WidgetText {
        pane.title().into()
    }

    fn is_tab_closable(&self, _tiles: &Tiles<Pane>, _tile: TileId) -> bool {
        true
    }

    fn on_tab_close(&mut self, tiles: &mut Tiles<Pane>, tile: TileId) -> bool {
        match tiles.get(tile) {
            Some(Tile::Pane(pane)) => self.panes.close_asked(*pane),
            _ => true,
        }
    }

    /// Tabs over a single pane too, so every pane has something to drag and close by.
    fn simplification_options(&self) -> egui_tiles::SimplificationOptions {
        egui_tiles::SimplificationOptions {
            all_panes_must_have_tabs: true,
            ..egui_tiles::SimplificationOptions::default()
        }
    }
}
