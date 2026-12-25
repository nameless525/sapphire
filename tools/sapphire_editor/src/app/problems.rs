//! The problems pane (M6 T6): what's wrong with the open documents and the last cook, a row each, by document and
//! field ([`sapphire_document::problem`]). A parse failure and a check's issue come from each open document, a
//! refusal from the cook; one fault two of them find is one row. The list is made again when a document opens,
//! closes or is saved, and when a cook ends, not as text is typed.
//!
//! A row's click is a command, [`Command::SelectField`]: the document and the field's path as its RON spells it,
//! so a script can go where a click goes and a test can say where that is ([`Editor::selected_field`]). It goes to
//! the document, opening it if it isn't open, and Properties marks the field's row and opens the rows above it.

use std::path::Path;

use egui::{Color32, RichText, Ui};
use sapphire_assets::AssetId;
use sapphire_document::problem::{self, At, Problem};
use sapphire_document::{ObjectId, PropertyPath, Step, walk};

use super::Editor;
use crate::commands::{Command, Picked};

impl Editor {
    /// What's wrong now, as the pane lists it: by document, a row each.
    #[must_use]
    pub fn content_problems(&self) -> &[Problem] {
        &self.problems
    }

    /// The command a row of the pane runs: going to its field, or to its document if it's on no field.
    #[must_use]
    pub fn problem_command(problem: &Problem) -> Command {
        match &problem.at {
            At::Field(field) => {
                Command::SelectField(Picked { document: problem.document.clone(), path: field.clone() })
            }
            At::Document(_) => Command::Open(problem.document.clone()),
        }
    }

    /// The field [`Command::SelectField`] last went to, as the document's own path to it, while it's there.
    #[must_use]
    pub fn selected_field(&self) -> Option<&ObjectId> {
        self.field.as_ref()
    }

    /// Makes the list again, from the open documents and the last cook.
    pub(super) fn refresh_problems(&mut self) {
        let mut found = Vec::new();
        let ids: Vec<AssetId> = self.documents.ids().collect();
        for id in ids {
            let (Some(document), Some(path)) = (self.documents.any(id), self.documents.path(id)) else {
                continue;
            };
            match document.failure_message() {
                Some(failure) => found.push(Problem::parse(path, document.text(), &failure)),
                None => found.extend(document.issues().iter().map(|issue| Problem::check(path, issue))),
            }
        }
        if let Some(refusal) = self.cook_refusal() {
            let open = self.refused.and_then(|id| self.documents.path(id)).map(Path::to_owned);
            // A row for each refusal the cook names: a zone's navigation names every point it refuses (M6 T11).
            for refused in refusal.all() {
                // The first's source is the document the editor found open, and so is any other of that source.
                let open = open.clone().filter(|_| refused.source == refusal.source);
                let document =
                    open.or(refused.source).unwrap_or_else(|| self.content.clone().unwrap_or_default());
                found.push(Problem::cook(&document, refused.field.as_deref(), &refused.message));
            }
        }
        self.problems = problem::deduplicated(found);
        self.graph_problems_changed();
    }

    /// [`Command::SelectField`]: goes to `picked`'s document, opening it if it isn't, and to its field, and selects
    /// the entry the field is of, where it's of one (M6 T9b), so the viewport's mark, the gizmo and the zone pane's
    /// row are on it too: the entry, by its key, not a part of it such as a probe's box.
    pub(super) fn select_field(&mut self, picked: &Picked) {
        // Typed in the document this leaves, so it goes in there first, or the field it's in would take the editor back.
        if !self.take_typed() {
            return self.refuse("fix or drop the typed value before going to another field");
        }
        let written = match picked.path.parse::<PropertyPath>() {
            Ok(path) => path,
            Err(error) => return self.refuse(format!("`{}` isn't a path: {error}", picked.path)),
        };
        let id = match self.open_at(&picked.document) {
            Some(id) => id,
            None => {
                self.open(&picked.document);
                match self.open_at(&picked.document) {
                    Some(id) => id,
                    None => return,
                }
            }
        };
        // A document that doesn't read has no value to follow the path through: its field is the text's.
        let walked = (self.documents.any(id).and_then(|document| document.value_reflect()))
            .map(|value| walk::named(value, &written));
        // The top-level entry, by its key: a field of a list nested inside one is still the entry's.
        let entry = walked.as_ref().and_then(|walked| walked.as_ref().ok()).and_then(|path| {
            let at = path.steps().iter().position(|step| matches!(step, Step::Key(_)))?;
            Some(
                path.steps()[..=at]
                    .iter()
                    .cloned()
                    .fold(PropertyPath::root(), |entry, step| entry.join(step)),
            )
        });
        // A layer's entry with its zone open is shown in the zone, selected in the layer (M6 T8b), so the zone
        // pane, the marks and the gizmo are on it. Anything else of a layer, or a layer that doesn't read, is
        // shown in the layer itself, its field revealed and marked, as any document's is.
        let zone = (entry.as_ref())
            .and_then(|_| sapphire_document::zone::zone_of(&self.documents, id))
            .filter(|zone| *zone != id);
        if matches!(walked, Some(Err(_))) && self.current != Some(id) {
            // Refused below, so what a recording keeps is an `Open` of where it went: it does what that does, moves put
            // on the timeline among it. A graph's layout alone is no kind to open, so there it goes nowhere.
            if let Some(path) = self.documents.path(id).map(Path::to_owned)
                && !sapphire_document::graph_layout::is_layout(&path)
            {
                self.open(&path);
            }
        } else {
            self.go_to(zone.unwrap_or(id));
        }
        self.graph_select_field(id, &picked.path);
        if zone.is_none() {
            self.shell.open(crate::shell::Pane::Properties);
        }
        match walked {
            None => self.field = Some(ObjectId { document: id, path: written }),
            Some(Ok(path)) => {
                if let Some(entry) = entry {
                    self.selection = vec![ObjectId { document: id, path: entry }];
                }
                self.field = Some(ObjectId { document: id, path });
                self.properties.reveal = true;
            }
            Some(Err(error)) => {
                self.field = None;
                self.refuse(format!("the document has no field `{written}`: {error}"));
            }
        }
    }

    /// Lets go of a selected field whose document closed or whose path stopped reading. One whose document doesn't
    /// read stays, on the text's path, until it does.
    pub(super) fn prune_field(&mut self) {
        let gone = self.field.as_ref().is_some_and(|field| match self.documents.any(field.document) {
            None => true,
            Some(document) => {
                document.value_reflect().is_some_and(|value| walk::get(value, &field.path).is_err())
            }
        });
        if gone {
            self.field = None;
        }
    }

    pub(super) fn problems_panel(&mut self, ui: &mut Ui) {
        if self.problems.is_empty() {
            ui.label("No problems in the open documents or the last cook.");
            return;
        }
        let mut asked = None;
        egui::ScrollArea::vertical().id_salt("problems").auto_shrink([false, false]).show(ui, |ui| {
            for (document, rows) in problem::grouped(&self.problems) {
                let name = document.file_name().map_or_else(
                    || document.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                );
                ui.label(RichText::new(name).strong()).on_hover_text(document.display().to_string());
                for row in rows {
                    let text = row.to_string();
                    let color = match row.at {
                        At::Field(_) => Color32::from_rgb(255, 130, 115),
                        At::Document(_) => Color32::from_rgb(240, 170, 120),
                    };
                    let label = ui.selectable_label(false, RichText::new(&text).color(color));
                    if label.on_hover_text(&row.message).clicked() {
                        asked = Some(Self::problem_command(row));
                    }
                }
            }
        });
        if let Some(command) = asked {
            self.ask(command);
        }
    }
}
