//! The asset browser: what's under the roots, as the set's last look found it, which a timer keeps fresh.
//!
//! Documents open with a click, each as its kind. Every other asset with a sidecar is listed too, for finding
//! one and reading its ID, since that's what a document refers to it by. A click picks a row's asset, whose ID
//! shows under the list with a button that lists where it's used ([`crate::commands::Command::WhereUsed`], M6
//! T10). Nothing here reads a file but those: the thumbnails are [`crate::thumbs`]'s, and where-used reads the
//! documents once it's asked.
//!
//! **Thumbnails (M6 T10):** an assembly's row and every other asset's show a thumbnail once the cook's index
//! says what to draw it from and a frame has drawn it ([`crate::thumbs`]); a row asks only while it's on the
//! screen. With no cook, rows are names alone.
//!
//! **The rows (M6 T12b)** are kept by kind, sorted, each with its ID, once a look at the roots, a filter and what's
//! open ([`Listing`]), and a pass builds only those that show (`ScrollArea::show_rows`, every row one height): a
//! district's folder has thousands. A look that found nothing new makes them again no more (M6 T12g: the set's
//! [`sapphire_document::DocumentSet::look_changes`], not its looks), which was about 1 ms each 5 s at the
//! district's.
//!
//! **Drag to place (M6 T10):** an assembly's row can be dragged onto the viewport of a zone, which places it
//! there ([`super::place`]).

use std::path::PathBuf;

use egui::{Color32, RichText, Sense, Ui};
use sapphire_assets::AssetId;
use sapphire_document::Kind;

use super::Editor;
use super::place::{Carried, WhereUsed};
use crate::commands::Command;

/// The heading of what's open but of no kind the editor edits.
const NO_KIND: &str = "Open, of no kind";

/// A thumbnail's side in a row, in points.
const THUMB: f32 = 24.0;

/// What the browser keeps between passes.
#[derive(Debug, Default)]
pub(super) struct Browser {
    filter: String,
    /// The rows, as the last look, filter and documents open list them.
    listing: Listing,
    /// Whether the other assets are listed: their heading's toggle.
    others_open: bool,
    /// Rows built, over every pass: those that showed ([`crate::timing::Work::browser_rows`]).
    pub(super) built: u64,
    /// Listings made, over every pass ([`crate::timing::Work::listings_made`]).
    pub(super) listings: u64,
    /// The asset clicked last, whose ID is shown.
    picked: Option<(PathBuf, AssetId)>,
    /// An assembly being dragged from its row.
    pub(super) carried: Option<Carried>,
    /// What [`Command::WhereUsed`] found last.
    pub(super) where_used: Option<WhereUsed>,
}

/// What a listing is made from: when any of it differs, it's made again.
#[derive(Debug, PartialEq, Eq)]
struct MadeOf {
    /// The changes to the set's look at the roots ([`sapphire_document::DocumentSet::look_changes`]): a look that
    /// found nothing new moves none (M6 T12g).
    look_changes: u64,
    filter: String,
    others_open: bool,
    /// What's open, by ID and path: listed even if it's outside the roots.
    open: Vec<(AssetId, PathBuf)>,
}

/// The browser's rows, in order, and what they were made from.
#[derive(Debug, Default)]
pub(super) struct Listing {
    made_of: Option<MadeOf>,
    rows: Vec<Row>,
}

/// One of the browser's rows.
#[derive(Debug)]
enum Row {
    /// A kind's heading, or that of what's open but of no kind.
    Kind(Option<Kind>),
    /// A document, with its sidecar's ID if it has one: an assembly's row shows a thumbnail and drags.
    Document { path: PathBuf, id: Option<AssetId>, assembly: bool },
    /// The other assets' heading, with how many there are.
    Others(usize),
    /// An asset with a sidecar that's no document.
    Other { path: PathBuf, id: AssetId },
}

impl Editor {
    /// The browser's rows, made again only when the look at the roots, the filter or what's open has changed.
    fn browser_listing(&mut self) {
        let made_of = MadeOf {
            look_changes: self.documents.look_changes(),
            filter: self.browser.filter.to_lowercase(),
            others_open: self.browser.others_open,
            open: self
                .documents
                .ids()
                .filter_map(|id| Some((id, self.documents.path(id)?.to_owned())))
                .collect(),
        };
        if self.browser.listing.made_of.as_ref() == Some(&made_of) {
            return;
        }
        let filter = &made_of.filter;
        let shows = |path: &std::path::Path| {
            filter.is_empty() || path.to_string_lossy().to_lowercase().contains(filter)
        };
        let sidecars = self.documents.sidecars();
        let mut found: Vec<(Option<Kind>, &std::path::Path)> = sidecars
            .documents()
            .filter(|(path, _)| shows(path))
            .map(|(path, kind)| (Some(kind), path))
            .collect();
        // What's open is listed even if it's outside the roots, or the last look is older than it: one whose
        // name and text say no kind (a material's family the editor doesn't edit, say) apart, not as moves.
        for (id, path) in &made_of.open {
            if sidecars.kind(path).is_none() && shows(path) && !found.iter().any(|(_, listed)| listed == path)
            {
                let text = || self.documents.any(*id).map(|document| document.text().to_owned());
                found.push((Kind::of_text(path, text), path));
            }
        }
        // Sorted by kind in the browser's order, then by path.
        let order = |kind: Option<Kind>| {
            kind.map_or(Kind::ALL.len(), |kind| {
                Kind::ALL.iter().position(|of| *of == kind).unwrap_or(Kind::ALL.len())
            })
        };
        found.sort_by(|(a, at), (b, bt)| order(*a).cmp(&order(*b)).then_with(|| at.cmp(bt)));
        let ids: std::collections::BTreeMap<PathBuf, AssetId> = sidecars.assets().collect();
        let mut rows = Vec::with_capacity(found.len() + Kind::ALL.len());
        let mut heading = None;
        for (kind, path) in found {
            if heading != Some(kind) {
                heading = Some(kind);
                rows.push(Row::Kind(kind));
            }
            let id = ids.get(path).copied();
            rows.push(Row::Document { path: path.to_owned(), id, assembly: kind == Some(Kind::Assembly) });
        }
        let others: Vec<(PathBuf, AssetId)> =
            ids.into_iter().filter(|(path, _)| sidecars.kind(path).is_none() && shows(path)).collect();
        if !others.is_empty() {
            rows.push(Row::Others(others.len()));
            if made_of.others_open {
                rows.extend(others.into_iter().map(|(path, id)| Row::Other { path, id }));
            }
        }
        self.browser.listing = Listing { made_of: Some(made_of), rows };
        self.browser.listings += 1;
    }

    pub(super) fn browser_panel(&mut self, ui: &mut Ui) {
        self.thumbnails.follow(self.content.as_deref(), self.cooks_landed(), &self.documents);
        ui.horizontal(|ui| {
            ui.label("Find");
            ui.add(egui::TextEdit::singleline(&mut self.browser.filter).desired_width(f32::INFINITY));
        });
        self.browser_listing();
        let listing = std::mem::take(&mut self.browser.listing);
        let mut open = None;
        let mut pick = None;
        let mut carried = None;
        let mut others_open = self.browser.others_open;
        let bottom = ui.spacing().interact_size.y * 2.5;
        let available = ui.available_height() - bottom;
        let list_height = if self.browser.where_used.is_some() {
            // Leave room for the fixed results heading even in a short dock.
            (available - 1.5 * ui.spacing().interact_size.y) * 0.55
        } else {
            available
        };
        // Every row one height, a thumbnail's, so the list scrolls by rows and builds only those that show.
        let height = THUMB.max(ui.spacing().interact_size.y);
        egui::ScrollArea::vertical()
            .id_salt("browser")
            .auto_shrink([false, false])
            .min_scrolled_height(20.0)
            .max_height(list_height.max(20.0))
            .show_rows(ui, height, listing.rows.len(), |ui, shown| {
                self.browser.built += shown.len() as u64;
                // A row's height whatever it holds, so the rows below stand where the scroll counts them.
                let row_ui = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui) -> egui::Response| {
                    ui.horizontal(|ui| {
                        ui.set_min_height(height);
                        add(ui)
                    })
                    .inner
                };
                for row in &listing.rows[shown] {
                    match row {
                        Row::Kind(kind) => {
                            row_ui(ui, &mut |ui| {
                                ui.label(RichText::new(kind.map_or(NO_KIND, Kind::title)).small().strong())
                            });
                        }
                        Row::Document { path, id, assembly } => {
                            let (text, current) = self.browser_row(path);
                            let response = row_ui(ui, &mut |ui| {
                                if *assembly && let Some(id) = id {
                                    self.thumbnail(ui, *id);
                                }
                                ui.selectable_label(current, text.clone())
                                    .on_hover_text(path.display().to_string())
                            });
                            let response =
                                if *assembly { response.interact(Sense::drag()) } else { response };
                            if response.clicked() {
                                open = Some(path.clone());
                                pick = id.map(|id| (path.clone(), id));
                            }
                            if let (true, true, Some(id)) = (*assembly, response.drag_started(), id) {
                                carried = Some(Carried { prefab: *id, name: file_name(path) });
                            }
                        }
                        Row::Others(count) => {
                            row_ui(ui, &mut |ui| {
                                ui.toggle_value(
                                    &mut others_open,
                                    RichText::new(format!("Other assets ({count})")).small().strong(),
                                )
                            });
                        }
                        Row::Other { path, id } => {
                            let picked = self.browser.picked.as_ref().is_some_and(|(at, _)| at == path);
                            let clicked = row_ui(ui, &mut |ui| {
                                self.thumbnail(ui, *id);
                                ui.selectable_label(picked, file_name(path))
                                    .on_hover_text(path.display().to_string())
                            })
                            .clicked();
                            if clicked {
                                pick = Some((path.clone(), *id));
                            }
                        }
                    }
                }
            });
        self.browser.listing = listing;
        self.browser.others_open = others_open;
        // A clicked document might still have no indexed sidecar. Never keep the previous
        // asset's Where used button on that row.
        if open.is_some() || pick.is_some() {
            self.browser.picked = pick;
        }
        if carried.is_some() {
            self.browser.carried = carried;
        }
        let mut where_used = None;
        if let Some((path, id)) = &self.browser.picked {
            ui.horizontal(|ui| {
                // The button first: an ID is wider than a narrow panel, and its end is cut.
                if ui.small_button("Where used").clicked() {
                    where_used = Some(*id);
                }
                let text = format!("{}: {id}", file_name(path));
                ui.add(
                    egui::Label::new(RichText::new(text).small().color(Color32::from_gray(170))).truncate(),
                );
            });
        }
        let stats = self.documents.stats();
        ui.label(
            RichText::new(format!(
                "{} open, {} unsaved, {} KiB of history",
                stats.open,
                stats.dirty,
                stats.history_bytes / 1024
            ))
            .small()
            .color(Color32::from_gray(140)),
        );
        self.where_used_list(ui);
        if let Some(id) = where_used {
            self.act(Command::WhereUsed(id));
        }
        if let Some(path) = open {
            self.ask(Command::Open(path));
        }
    }

    /// A row's thumbnail, asked for only while the row is on the screen, or the room it'll take.
    fn thumbnail(&mut self, ui: &mut Ui, id: AssetId) {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(THUMB, THUMB), Sense::hover());
        if !ui.is_rect_visible(rect) {
            return;
        }
        if let Some(shown) = self.thumbnails.shown(id, ui.ctx()) {
            shown.paint(ui.painter(), rect);
        }
        // Why there's none, if there isn't: the row's own reason, or the browser's.
        if let Some(why) = self.thumbnails.why(id) {
            ui.painter().rect_stroke(
                rect.shrink(2.0),
                2.0,
                (1.0, Color32::from_gray(90)),
                egui::StrokeKind::Inside,
            );
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, why.clone()));
            response.on_hover_text(why);
        }
    }

    /// A row's words, with what's true of it if it's open, and whether it's the current document.
    fn browser_row(&self, path: &std::path::Path) -> (RichText, bool) {
        let name = file_name(path);
        let id = self.documents.ids().find(|id| self.documents.path(*id) == Some(path));
        let Some(id) = id else { return (RichText::new(name), false) };
        let conflict = self.documents.conflict(id).is_some();
        let dirty = self.documents.is_dirty(id);
        let text = match (conflict, dirty) {
            (true, _) => RichText::new(format!("{name} !")).color(Color32::from_rgb(255, 170, 90)),
            (false, true) => RichText::new(format!("{name} *")),
            (false, false) => RichText::new(name),
        };
        (text, self.current == Some(id))
    }
}

/// A file's name, or its whole path if it has none.
fn file_name(path: &std::path::Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Options;
    use crate::edits::test_files::PLAYER;

    /// A script's paths climb out of its own folder, and the look at the roots finds files by their plain ones.
    #[test]
    fn a_document_opened_by_a_climbing_path_has_one_row() {
        let folder = std::env::temp_dir().join(format!("sapphire_editor_one_row_{}", std::process::id()));
        std::fs::create_dir_all(folder.join("moves")).expect("a folder");
        std::fs::create_dir_all(folder.join("scripts")).expect("a folder");
        for name in ["a.moves.ron", "b.moves.ron"] {
            std::fs::write(folder.join("moves").join(name), PLAYER).expect("a document");
        }
        let first = folder.join("moves").join("a.moves.ron");
        let mut editor = Editor::new(Options { file: Some(first), ..Options::default() });
        editor.settle_roots();
        editor.open(&folder.join("scripts").join("..").join("moves").join("b.moves.ron"));
        editor.settle_roots();
        editor.browser_listing();
        let mut listed: Vec<String> = (editor.browser.listing.rows.iter())
            .filter_map(|row| match row {
                Row::Document { path, .. } => Some(file_name(path)),
                _ => None,
            })
            .collect();
        listed.sort();
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(listed, ["a.moves.ron", "b.moves.ron"]);
    }
}
