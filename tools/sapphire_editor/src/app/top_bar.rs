//! The top bar: the current document's name, save, undo and redo, the panes, the device's address, how the last
//! cook went, and the questions a quit, a close, a conflict, the journal's offers or a refused value asks.

use super::*;

impl Editor {
    pub(super) fn top_bar(&mut self, ui: &mut Ui) {
        ui.add_space(3.0);
        ui.horizontal_wrapped(|ui| {
            let name = self
                .current
                .and_then(|id| self.documents.path(id)?.file_name())
                .map_or_else(|| "no file".to_owned(), |name| name.to_string_lossy().into_owned());
            let title = if self.unsaved() { format!("{name} *") } else { name };
            ui.label(RichText::new(title).strong());

            let has_file = self.current.is_some();
            if ui
                .add_enabled(has_file, egui::Button::new("Save and push"))
                .on_hover_text("Cmd+S, or Ctrl+S")
                .clicked()
            {
                self.act(Command::SaveAndPush);
            }
            // What an undo and a redo take: a zone's and its layers' newest (M6 T8b), wherever it is.
            let (undo, redo) = self.history_labels();
            // History's floor is worth a click: it says why there's nothing there.
            let undoes = self.current.map(|id| self.history_target(id, false));
            let floor = undoes.and_then(|id| self.documents.file(id)?.why_no_undo());
            let hover = undo.clone().or_else(|| floor.clone()).unwrap_or_default();
            if ui
                .add_enabled(undo.is_some() || floor.is_some(), egui::Button::new("Undo"))
                .on_hover_text(hover)
                .clicked()
            {
                self.act(Command::Undo);
            }
            if ui
                .add_enabled(redo.is_some(), egui::Button::new("Redo"))
                .on_hover_text(redo.unwrap_or_default())
                .clicked()
            {
                self.act(Command::Redo);
            }
            if ui.add_enabled(has_file, egui::Button::new("Close file")).clicked() {
                self.act(Command::Close);
            }
            ui.menu_button("Panes", |ui| {
                for pane in Pane::ALL {
                    let mut open = self.shell.is_open(pane);
                    if ui.checkbox(&mut open, pane.title()).changed() {
                        self.act(if open { Command::OpenPane(pane) } else { Command::ClosePane(pane) });
                    }
                }
            });
            ui.separator();
            let device = self.link.device();
            let (dot, words) = match device {
                Some(status) => {
                    (Color32::from_rgb(96, 214, 110), format!("{} ({})", status.app, status.platform))
                }
                None => (Color32::from_gray(110), "no device".to_owned()),
            };
            let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
            ui.painter().circle_filled(dot_rect.center(), 4.5, dot);
            let address = ui.add(TextEdit::singleline(&mut self.address_text).desired_width(130.0));
            // An address unchanged is no change, however often the field lets go.
            let text = self.address_text.trim();
            if address.lost_focus()
                && !text.is_empty()
                && !text.parse().is_ok_and(|target| Some(target) == self.link.address())
            {
                self.act(Command::Link(text.to_owned()));
            }
            ui.label(words);
            ui.separator();
            self.cook_status(ui);
            let counts = self.thumbnails.counts();
            if counts.shown + counts.waiting + counts.failed > 0 {
                ui.separator();
                let text = format!(
                    "thumbnails {} shown, {} waiting, {} failed",
                    counts.shown, counts.waiting, counts.failed
                );
                ui.label(RichText::new(text).small().color(Color32::from_gray(150)));
            }
        });
        if self.quit == Quit::Asking {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(Color32::from_rgb(255, 170, 90), "You have edits that aren't saved.");
                if ui.button("Save and quit").clicked() {
                    self.act(Command::SaveAndQuit);
                }
                if ui.button("Quit without saving").clicked() {
                    self.act(Command::QuitWithoutSaving);
                }
                if ui.button("Keep editing").clicked() {
                    self.act(Command::CancelQuit);
                }
            });
        }
        if self.closing.is_some() {
            let note = self.closing_note();
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(Color32::from_rgb(255, 170, 90), "You have edits that aren't saved.");
                // Each document a step joined to the zone that stays open (M6 T8b).
                if let Some(note) = note {
                    ui.label(note);
                }
                if ui.button("Save and close").clicked() {
                    self.act(Command::SaveAndClose);
                }
                if ui.button("Close without saving").clicked() {
                    self.act(Command::CloseWithoutSaving);
                }
                if ui.button("Keep editing").clicked() {
                    self.act(Command::CancelClose);
                }
            });
        }
        let mut picked = None;
        if let Some(journal) = &self.journal {
            for offer in journal.offers() {
                ui.push_id(&offer.key, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let path = &offer.entry.path;
                        let name = path.file_name().unwrap_or_default().to_string_lossy();
                        ui.colored_label(
                            Color32::from_rgb(255, 170, 90),
                            format!(
                                "{name} · unsaved · {} · {}",
                                offer_preview(offer),
                                offer.key.split_once(':').map_or(offer.key.as_str(), |(session, _)| session)
                            ),
                        )
                        .on_hover_text(format!(
                            "{}\nOffer {}",
                            path.display(),
                            offer.key
                        ));
                        if ui.button("Take them back").clicked() {
                            picked = Some(Command::RecoverOffer(offer.key.clone()));
                        }
                        if ui.button("Let them go").clicked() {
                            picked = Some(Command::DropRecoveredOffer(offer.key.clone()));
                        }
                    })
                });
            }
        }
        if let Some(command) = picked {
            self.act(command);
        }
        self.tile_conflicts(ui);
        let conflict = self.current().and_then(|file| file.conflict()).map(|conflict| match conflict {
            Conflict::Text(_) => ("The file changed on disk, and you have edits here.", true),
            Conflict::NotText => {
                ("The file on disk isn't text any more. Keeping yours replaces it at the next save.", false)
            }
        });
        if let Some((said, can_take)) = conflict {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(Color32::from_rgb(255, 170, 90), said);
                if can_take && ui.button("Take the file's").clicked() {
                    self.act(Command::TakeFile);
                }
                if can_take
                    && ui
                        .button("Mine on top of the file's")
                        .on_hover_text("Each edit that still fits goes back. Recovered edits must all fit.")
                        .clicked()
                {
                    self.act(Command::MineOnTop);
                }
                if ui.button("Keep mine").clicked() {
                    self.act(Command::KeepMine);
                }
            });
        }
        if let Some(typed) = &self.typed
            && let Some(why) = &typed.refused
        {
            let entry = match &typed.at {
                TypedAt::Entry { entry, .. } => Some(*entry),
                TypedAt::Property { .. } | TypedAt::Shared { .. } | TypedAt::Hex { .. } => None,
            };
            let said = match entry {
                Some(entry) => format!(
                    "`{}` can't go in {} {}'s {}, and nothing else can until it's fixed or dropped: {why}",
                    typed.text,
                    timeline::title(entry.track),
                    entry.index,
                    typed.at.label(),
                ),
                None => format!(
                    "`{}` can't go in {}, and nothing else can until it's fixed or dropped: {why}",
                    typed.text,
                    typed.at.label(),
                ),
            };
            ui.horizontal_wrapped(|ui| {
                if entry.is_some() && ui.button("Show it").clicked() {
                    self.act(Command::ShowTyped);
                }
                if ui.button("Drop it").clicked() {
                    self.act(Command::DropTyped);
                }
                ui.colored_label(Color32::from_rgb(255, 120, 110), said);
            });
        }
        if let Some(message) = self.current().and_then(|file| file.document().failure_message()) {
            ui.colored_label(
                Color32::from_rgb(255, 120, 110),
                format!("This can't be edited until the file reads again. {message}"),
            );
        }
        if let Some(line) = self.current().and_then(|file| generated_by(file.text())) {
            ui.colored_label(Color32::from_rgb(235, 190, 110), line);
        }
        if let Some(notice) = &self.notice {
            let color =
                if notice.trouble { Color32::from_rgb(255, 120, 110) } else { Color32::from_gray(190) };
            ui.colored_label(color, &notice.text);
        }
        ui.add_space(2.0);
    }

    /// Binary documents have no tab. Show every conflict under its owner's name, including those
    /// recovered without an open owner, wherever the author is working.
    fn tile_conflicts(&mut self, ui: &mut Ui) {
        let tiles: Vec<_> = self
            .documents
            .ids()
            .filter(|id| self.documents.conflict(*id).is_some() && self.documents.binary(*id).is_some())
            .collect();
        if tiles.is_empty() {
            return;
        }
        egui::ScrollArea::vertical().id_salt("tile conflicts").max_height(112.0).show(ui, |ui| {
            for id in tiles {
                let Some(path) = self.documents.path(id) else { continue };
                let owner = self
                    .tile_owner(id)
                    .and_then(|owner| self.documents.path(owner)?.file_name())
                    .map_or_else(|| "No owner open".to_owned(), |name| name.to_string_lossy().into_owned());
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let title = format!("{owner} / {name} changed on disk");
                let details = format!("{} ({id})", path.display());
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(Color32::from_rgb(255, 170, 90), title).on_hover_text(details);
                    if ui.button("Take tile from disk").clicked() {
                        self.act(Command::TakeTile(id));
                    }
                    if ui
                        .button("Keep my tile")
                        .on_hover_text(
                            "Replace the file on the next save, even if the disk bytes are invalid",
                        )
                        .clicked()
                    {
                        self.act(Command::KeepTile(id));
                    }
                });
            }
        });
    }

    /// What taking a file's text leaves to do.
    pub(super) fn after_take(&mut self) {
        self.link.clear_push();
        self.refresh();
        self.check_selection();
    }
}

/// What a rebase came to, in a notice's words.
pub(super) fn rebase_notice(rebased: &Rebased) -> Notice {
    if rebased.beneath {
        return Notice {
            text: "took the file's text: history can't say which edits weren't saved, so they're in undo"
                .to_owned(),
            trouble: true,
        };
    }
    match rebased.refused.first() {
        None => Notice {
            text: format!("took the file's text, and {} edits went back on top", rebased.kept),
            trouble: false,
        },
        Some(first) => Notice {
            text: format!(
                "took the file's text: {} edits went back on top and {} didn't, the first of them `{}`: {}",
                rebased.kept,
                rebased.refused.len(),
                first.label,
                first.why,
            ),
            trouble: true,
        },
    }
}

/// What a file says of whatever else writes it, if anything does: the sentence near its top with
/// "Written by" in it, so the file's own words decide what an edit here is worth. Only comments before
/// the document count, so a word in a move's comment can't set it off.
pub(super) fn generated_by(text: &str) -> Option<String> {
    let header = text.lines().take_while(|line| line.trim_start().starts_with("//"));
    let mentions = header
        .map(|line| line.trim_start().trim_start_matches('/').trim())
        .find(|line| line.contains("Written by"))?;
    let at = mentions.find("Written by")?;
    let said = &mentions[at..];
    // A path's dots have no space after them.
    let end = said.find(". ").map_or(said.len(), |end| end + 1);
    Some(said[..end].trim().to_owned())
}

/// Show enough of a copy to choose before taking or discarding it, without reading the tile or the source.
fn offer_preview(offer: &sapphire_document::Offer) -> String {
    use sapphire_document::journal::Unsaved;
    let mut preview = String::new();
    if let Some(time) = offer.modified.and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok()) {
        let seconds = time.as_secs();
        let days = (sapphire_time::calendar_seconds() / 86400).saturating_sub(seconds / 86400);
        if days > 0 {
            preview.push_str(&format!("{days}d ago "));
        }
        preview.push_str(&format!(
            "{:02}:{:02}:{:02} UTC · ",
            seconds / 3600 % 24,
            seconds / 60 % 60,
            seconds % 60
        ));
    }
    let short = |text: &str| text.chars().take(48).collect::<String>();
    match &offer.entry.unsaved {
        Unsaved::Bytes(hash) => preview.push_str(&format!("tile {hash:.12}")),
        Unsaved::Steps(steps) => {
            if let Some(change) = steps.last().and_then(|step| step.records.last()) {
                preview.push_str(&format!(
                    "{} = {}",
                    change.path,
                    short(change.new.as_deref().unwrap_or("removed"))
                ));
            } else if let Some(step) = steps.last() {
                preview.push_str(&short(&step.label));
            }
        }
        Unsaved::Over(_) => preview.push_str(&short(&offer.entry.text)),
    }
    preview
}
