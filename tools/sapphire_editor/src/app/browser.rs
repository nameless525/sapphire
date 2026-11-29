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
    /// The asset clicked last, whose ID is shown.
    picked: Option<(PathBuf, AssetId)>,
    /// An assembly being dragged from its row.
    pub(super) carried: Option<Carried>,
    /// What [`Command::WhereUsed`] found last.
    pub(super) where_used: Option<WhereUsed>,
}

impl Editor {
    pub(super) fn browser_panel(&mut self, ui: &mut Ui) {
        self.thumbnails.follow(self.content.as_deref(), self.cooks_landed(), &self.documents);
        ui.horizontal(|ui| {
            ui.label("Find");
            ui.add(egui::TextEdit::singleline(&mut self.browser.filter).desired_width(f32::INFINITY));
        });
        let filter = self.browser.filter.to_lowercase();
        let shows = |path: &std::path::Path| {
            filter.is_empty() || path.to_string_lossy().to_lowercase().contains(&filter)
        };
        let mut rows: Vec<(Option<Kind>, PathBuf)> = self
            .documents
            .sidecars()
            .documents()
            .filter(|(path, _)| shows(path))
            .map(|(path, kind)| (Some(kind), path.to_owned()))
            .collect();
        // What's open is listed even if it's outside the roots, or the last look is older than it: one whose
        // name and text say no kind (a material's family the editor doesn't edit, say) apart, not as moves.
        for id in self.documents.ids() {
            if let Some(path) = self.documents.path(id)
                && !rows.iter().any(|(_, listed)| listed == path)
                && shows(path)
            {
                let text = || self.documents.any(id).map(|document| document.text().to_owned());
                rows.push((Kind::of_text(path, text), path.to_owned()));
            }
        }
        let sidecars = self.documents.sidecars();
        let ids: std::collections::BTreeMap<PathBuf, AssetId> = sidecars.assets().collect();
        let others: Vec<(PathBuf, AssetId)> =
            sidecars.assets().filter(|(path, _)| sidecars.kind(path).is_none() && shows(path)).collect();

        let mut open = None;
        let mut pick = None;
        let mut carried = None;
        let bottom = ui.spacing().interact_size.y * 2.5;
        let list_height = if self.browser.where_used.is_some() { 0.6 } else { 1.0 };
        egui::ScrollArea::vertical()
            .id_salt("browser")
            .auto_shrink([false, false])
            .max_height(((ui.available_height() - bottom) * list_height).max(40.0))
            .show(ui, |ui| {
                for kind in Kind::ALL.map(Some).into_iter().chain([None]) {
                    let mut listed: Vec<&PathBuf> =
                        rows.iter().filter(|(of, _)| *of == kind).map(|(_, path)| path).collect();
                    if listed.is_empty() {
                        continue;
                    }
                    listed.sort();
                    ui.label(RichText::new(kind.map_or(NO_KIND, Kind::title)).small().strong());
                    let assembly = kind == Some(Kind::Assembly);
                    for path in listed {
                        let (text, current) = self.browser_row(path);
                        let id = ids.get(path).copied();
                        let response = ui
                            .horizontal(|ui| {
                                if assembly && let Some(id) = id {
                                    self.thumbnail(ui, id);
                                }
                                ui.selectable_label(current, text).on_hover_text(path.display().to_string())
                            })
                            .inner;
                        let response = if assembly { response.interact(Sense::drag()) } else { response };
                        if response.clicked() {
                            open = Some(path.clone());
                            pick = id.map(|id| (path.clone(), id));
                        }
                        if let (true, true, Some(id)) = (assembly, response.drag_started(), id) {
                            carried = Some(Carried { prefab: id, name: file_name(path) });
                        }
                    }
                }
                if !others.is_empty() {
                    egui::CollapsingHeader::new(format!("Other assets ({})", others.len()))
                        .id_salt("other assets")
                        .show_unindented(ui, |ui| {
                            for (path, id) in &others {
                                let picked = self.browser.picked.as_ref().is_some_and(|(at, _)| at == path);
                                let clicked = ui
                                    .horizontal(|ui| {
                                        self.thumbnail(ui, *id);
                                        ui.selectable_label(picked, file_name(path))
                                            .on_hover_text(path.display().to_string())
                                    })
                                    .inner
                                    .clicked();
                                if clicked {
                                    pick = Some((path.clone(), *id));
                                }
                            }
                        });
                }
            });
        if let Some(pick) = pick {
            self.browser.picked = Some(pick);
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
            self.act(Command::Open(path));
        }
    }

    /// A row's thumbnail, asked for only while the row is on the screen, or the room it'll take.
    fn thumbnail(&mut self, ui: &mut Ui, id: AssetId) {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(THUMB, THUMB), Sense::hover());
        if !ui.is_rect_visible(rect) {
            return;
        }
        if let Some(texture) = self.thumbnails.of(id, ui.ctx()) {
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().image(texture, rect, uv, Color32::WHITE);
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
