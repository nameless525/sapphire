//! The audio pane (M6 T18): the list of every cue and bus ([`crate::audio`]) on the left, and the slot U12a fills
//! beside it. A row's click is [`Command::SelectAudio`]. The list follows the set as the pane draws (and as a pick
//! runs), reading a file only after the set's new look, and an open cue when its document moves; a pane not drawn
//! reads nothing. What the slot asks for runs after the pane, as a command.

use egui::{Color32, RichText, Ui};
use sapphire_assets::AssetId;
use sapphire_document::Kind;

use super::Editor;
use crate::audio::{AudioList, AudioPick, AudioSlot, AudioSlotContext, NoAudition, Picked};
use crate::commands::Command;

/// What the pane keeps between passes.
#[derive(Debug)]
pub(super) struct AudioPanel {
    list: AudioList,
    /// The bus picked, and the current document then: the pick goes when that changes.
    bus: Option<(String, Option<AssetId>)>,
    slot: Box<dyn AudioSlot>,
}

impl Default for AudioPanel {
    fn default() -> Self {
        Self { list: AudioList::default(), bus: None, slot: Box::new(NoAudition) }
    }
}

impl AudioPanel {
    /// How many files the list has read (M6 T12).
    pub(super) const fn files_read(&self) -> u64 {
        self.list.files_read()
    }
}

impl Editor {
    /// What the audio pane lists, as it last followed the set.
    #[must_use]
    pub fn audio_list(&self) -> &AudioList {
        &self.audio.list
    }

    /// What's picked in the audio pane: the bus picked, while the current document is the one it was picked
    /// over, or else the current document, if it's a cue listed.
    #[must_use]
    pub fn audio_picked(&self) -> Option<Picked<'_>> {
        let path = self.current.and_then(|id| self.documents.path(id));
        picked(&self.audio.list, self.audio.bus.as_ref(), self.current, path)
    }

    /// Puts `slot` beside the audio pane's list, in place of what was there.
    pub fn set_audio_slot(&mut self, slot: Box<dyn AudioSlot>) {
        self.audio.slot = slot;
    }

    /// The slot beside the audio pane's list, if it's a `T`: the audition a test put in, say.
    pub fn audio_slot<T: AudioSlot>(&mut self) -> Option<&mut T> {
        let slot: &mut dyn std::any::Any = self.audio.slot.as_mut();
        slot.downcast_mut::<T>()
    }

    /// The audio slot's [`AudioSlot::poll`], every frame (M6 U12a).
    pub(super) fn audio_poll(&mut self, ctx: &egui::Context) {
        self.audio.slot.poll(ctx);
    }

    /// One of the audition's commands (M6 U12a): the list followed first, then the slot's to run.
    pub(super) fn audition(&mut self, command: &Command) {
        self.audio_follow_current();
        self.audio.list.refresh(&self.documents);
        let landed = self.cooks_landed();
        let path = self.current.and_then(|id| self.documents.path(id));
        let AudioPanel { list, bus, slot } = &mut self.audio;
        let picked = picked(list, bus.as_ref(), self.current, path);
        let content = self.content.as_deref();
        let mut cx = AudioSlotContext::new(list, picked, &self.documents, content, landed, &mut self.asked)
            .with_device(&self.link);
        if let Err(why) = slot.command(command, &mut cx) {
            self.refuse(why);
        }
    }

    /// Lets a bus pick go once the current document isn't the one it was picked over: after each command, and as
    /// the pane draws.
    pub(super) fn audio_follow_current(&mut self) {
        if self.audio.bus.as_ref().is_some_and(|(_, over)| *over != self.current) {
            self.audio.bus = None;
        }
    }

    /// [`Command::SelectAudio`]. A cue the list doesn't hold, or a bus the mix hasn't, is refused; a cue whose
    /// open is refused leaves the pick as it was.
    pub(super) fn select_audio(&mut self, pick: &AudioPick) {
        self.audio.list.refresh(&self.documents);
        match pick {
            AudioPick::Cue(path) => {
                let absolute;
                let path = if path.is_absolute() {
                    path.as_path()
                } else {
                    absolute = std::env::current_dir().map_or_else(|_| path.clone(), |dir| dir.join(path));
                    absolute.as_path()
                };
                if self.audio.list.cue(path).is_none() {
                    let what =
                        if Kind::of_text(path, || None) == Some(Kind::Cue) { "listed" } else { "a cue" };
                    return self.refuse(format!("{} isn't {what} in the audio pane", path.display()));
                }
                self.open(path);
                if self.current.and_then(|id| self.documents.path(id)) == Some(path) {
                    self.audio.bus = None;
                }
            }
            AudioPick::Bus(name) => match self.audio.list.bus(name) {
                Some(_) => self.audio.bus = Some((name.clone(), self.current)),
                None => self.refuse(format!("the mix has no bus `{name}`")),
            },
        }
    }

    pub(super) fn audio_panel(&mut self, ui: &mut Ui) {
        self.audio_follow_current();
        self.audio.list.refresh(&self.documents);
        let mut pick = None;
        egui::Panel::left("audio list").resizable(true).default_size(240.0).min_size(140.0).show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("audio list")
                .auto_shrink([false, false])
                .show(ui, |ui| pick = self.audio_rows(ui));
        });
        let landed = self.cooks_landed();
        egui::CentralPanel::no_frame().show(ui, |ui| {
            let path = self.current.and_then(|id| self.documents.path(id));
            let AudioPanel { list, bus, slot } = &mut self.audio;
            let picked = picked(list, bus.as_ref(), self.current, path);
            let content = self.content.as_deref();
            let mut cx =
                AudioSlotContext::new(list, picked, &self.documents, content, landed, &mut self.asked)
                    .with_device(&self.link);
            slot.slot_ui(ui, &mut cx);
        });
        if let Some(pick) = pick {
            self.act(Command::SelectAudio(pick));
        }
    }

    /// The rows: each bus with its cues under it, then the cues that don't read. What a click picks.
    fn audio_rows(&self, ui: &mut Ui) -> Option<AudioPick> {
        let list = &self.audio.list;
        let picked = self.audio_picked();
        let mut pick = None;
        let quiet = |text: String| RichText::new(text).small().color(Color32::from_gray(150));
        let mix = list.listed_mix();
        match &mix.path {
            Some(path) => {
                let name =
                    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                ui.label(quiet(format!("The buses of {name}"))).on_hover_text(path.display().to_string());
            }
            None => {
                let none = "No mix with a sidecar under the roots (a mix is found by its .meta): the five categories";
                ui.label(quiet(none.to_owned()));
            }
        }
        if let Some(problem) = &mix.problem {
            ui.colored_label(Color32::from_rgb(255, 170, 90), format!("The mix doesn't read: {problem}"));
        }
        if !mix.others.is_empty() {
            let others: Vec<String> = mix.others.iter().map(|path| path.display().to_string()).collect();
            let which = if mix.named {
                "the one a cue table names"
            } else {
                "no cue table names one: the first by path"
            };
            ui.label(quiet(format!("{} more mixes not listed, {which}", others.len())))
                .on_hover_text(others.join("\n"));
        }
        for bus in list.buses() {
            let indent = ui.spacing().indent * bus.depth as f32;
            let current = matches!(picked, Some(Picked::Bus(at)) if at.name == bus.name);
            ui.horizontal(|ui| {
                ui.add_space(indent);
                if ui.selectable_label(current, RichText::new(&bus.name).strong()).clicked() {
                    pick = Some(AudioPick::Bus(bus.name.clone()));
                }
            });
            for &at in &bus.cues {
                pick = self.audio_cue_row(ui, at, indent + ui.spacing().indent, picked).or(pick);
            }
        }
        let unread: Vec<usize> = list.unread().collect();
        if !unread.is_empty() {
            ui.add_space(6.0);
            ui.label(RichText::new("Cues that don't read").small().strong());
            for at in unread {
                pick = self.audio_cue_row(ui, at, ui.spacing().indent, picked).or(pick);
            }
        }
        if list.cues().is_empty() {
            ui.label(quiet("No cues under the roots".to_owned()));
        }
        pick
    }

    /// A cue's row, `indent` in.
    fn audio_cue_row(
        &self,
        ui: &mut Ui,
        at: usize,
        indent: f32,
        picked: Option<Picked<'_>>,
    ) -> Option<AudioPick> {
        let cue = &self.audio.list.cues()[at];
        let current = matches!(picked, Some(Picked::Cue(of)) if of.path == cue.path);
        let text = match &cue.problem {
            Some(_) => RichText::new(format!("{} !", cue.label)).color(Color32::from_rgb(255, 170, 90)),
            None => RichText::new(&cue.label),
        };
        let hover = match &cue.problem {
            Some(problem) => format!("{}\n{problem}", cue.path.display()),
            None => cue.path.display().to_string(),
        };
        ui.horizontal(|ui| {
            ui.add_space(indent);
            ui.selectable_label(current, text).on_hover_text(hover).clicked()
        })
        .inner
        .then(|| AudioPick::Cue(cue.path.clone()))
    }
}

/// What's picked: `bus` while the current document is still the one it was picked over, or else the current
/// document at `path`, if it's a cue listed.
fn picked<'a>(
    list: &'a AudioList,
    bus: Option<&(String, Option<AssetId>)>,
    current: Option<AssetId>,
    path: Option<&std::path::Path>,
) -> Option<Picked<'a>> {
    if let Some((name, over)) = bus
        && *over == current
        && let Some(bus) = list.bus(name)
    {
        return Some(Picked::Bus(bus));
    }
    list.cue(path?).map(Picked::Cue)
}
