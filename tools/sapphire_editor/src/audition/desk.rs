//! The mix desk (M6 U12b), under the audition: what its mixer is doing, bus by bus and voice by voice, and with
//! [`Command::WatchDeviceAudio`] a device's beside it.
//!
//! - **Buses:** each of the mix's, in its order, at the level its meter last read (an effect at the end of its track
//!   that writes nothing back, `sapphire_audio`'s meters: RMS over a tenth of a second and the peak since the last
//!   read, the bus's gain included). A bus paused, or under a paused one, is silent.
//! - **Snapshots:** each of the mix's as a toggle, asked for by name each frame while on, as the game asks for
//!   `pause` ([`Command::AuditionSnapshot`]).
//! - **Voices:** real and virtual by category, those ending, and the streams open; then what's playing, each voice
//!   the mixer keeps with its cue, bus, real or virtual, priority, gain, occlusion (while the mix occludes) and
//!   whether it follows live parameters or holds what it sounds like. All of it is read from the system as it is
//!   after its update, which allocates nothing; the rows are the pane's.

use egui::{Color32, RichText, Ui};
use sapphire_assets::cue::{Bus, SILENCE_DB};
use sapphire_assets::mix::Mix;
use sapphire_audio::{BusLevel, Output, PlayingVoice, VoiceCounts};
use sapphire_livelink::protocol::{AudioReport, VoiceReport};

use super::{Audition, name_of};
use crate::audio::AudioSlotContext;
use crate::commands::Command;

/// The most rows "what's playing" draws of each mixer: as many as a tier keeps, real and virtual.
const MAX_ROWS: usize = 320;

/// A bus's level as the desk shows it: silent, or its RMS and peak in dBFS. None reads as unmetered.
#[must_use]
pub fn level_text(level: Option<BusLevel>) -> String {
    match level {
        None => "no meter".to_owned(),
        Some(level) if level.rms_db <= SILENCE_DB && level.peak_db <= SILENCE_DB => "silent".to_owned(),
        Some(level) => format!("{:.1} dB RMS, {:.1} dB peak", level.rms_db, level.peak_db),
    }
}

/// The desk's line of a mixer's voices: what it keeps, real and virtual, and what's ending.
#[must_use]
pub fn counts_text(counts: &VoiceCounts, streams: u32) -> String {
    let (real, virtual_voices): (u32, u32) = (counts.real.iter().sum(), counts.virtual_voices.iter().sum());
    format!("{real} real, {virtual_voices} virtual, {} ending, {streams} streams open", counts.ending)
}

/// A category's line of the desk's counts.
#[must_use]
pub fn category_text(counts: &VoiceCounts, bus: Bus) -> String {
    format!(
        "{}: {} real, {} virtual",
        bus.mix_name(),
        counts.real[bus.index()],
        counts.virtual_voices[bus.index()]
    )
}

/// What "what's playing" says of one voice, its cue named as `cue` reads.
fn voice_text(
    cue: &str,
    bus: &str,
    real: bool,
    priority: u8,
    gain_db: f32,
    occlusion: Option<f32>,
    following: bool,
) -> String {
    let mode = if real { "real" } else { "virtual" };
    let follows = if following { "following" } else { "holding" };
    let occluded =
        occlusion.map(|occlusion| format!(", occluded {:.0}%", occlusion * 100.0)).unwrap_or_default();
    format!("{cue} on {bus}: {mode}, priority {priority}, {gain_db:+.1} dB{occluded}, {follows}")
}

impl<O: Output> Audition<O> {
    pub(super) fn draw_desk(&self, ui: &mut Ui, cx: &mut AudioSlotContext<'_>) {
        let quiet = |text: String| RichText::new(text).small().color(Color32::from_gray(150));
        ui.separator();
        ui.label(RichText::new("Mix desk").strong());
        let mut follow = cx.device_watched;
        if ui.checkbox(&mut follow, "The device's beside it").changed() {
            cx.ask(Command::WatchDeviceAudio(follow));
        }
        if let Some(trouble) = cx.device_trouble {
            ui.colored_label(Color32::from_rgb(255, 170, 90), format!("Device: {trouble}"));
        }
        let device = cx.device.filter(|report| report.playing);
        if cx.device_watched && cx.device.is_some_and(|report| !report.playing) {
            ui.label(quiet("The device plays no audio.".to_owned()));
        }
        let Some(mixer) = self.mixer() else {
            ui.label(quiet("The audition's mixer isn't open.".to_owned()));
            return;
        };
        let plain;
        let mix = match self.mix() {
            Some(mix) => mix,
            None => {
                plain = Mix::plain();
                &plain
            }
        };
        if !mix.snapshots.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label("Snapshots");
                for snapshot in &mix.snapshots {
                    let mut on = self.snapshots.contains_key(&snapshot.name);
                    if ui.checkbox(&mut on, &snapshot.name).changed() {
                        cx.ask(Command::AuditionSnapshot { name: snapshot.name.clone(), on });
                    }
                }
            });
        }
        egui::Grid::new("mix desk buses").striped(true).show(ui, |ui| {
            ui.label("Audition");
            if device.is_some() {
                ui.label("Device");
            }
            ui.end_row();
            for (place, bus) in mix.buses.iter().enumerate() {
                ui.label(format!("{}: {}", bus.name, level_text(mixer.bus_level(place))));
                if let Some(device) = device {
                    let level = device
                        .buses
                        .iter()
                        .find(|of| of.name == bus.name)
                        .and_then(|of| Some(BusLevel { peak_db: of.peak_db?, rms_db: of.rms_db? }));
                    ui.label(format!("device {}: {}", bus.name, level_text(level)));
                }
                ui.end_row();
            }
        });
        let counts = mixer.voice_counts();
        let stats = mixer.stats();
        ui.label(format!("Voices: {}", counts_text(&counts, stats.streams.open)));
        ui.horizontal_wrapped(|ui| {
            for bus in Bus::ALL {
                ui.label(quiet(category_text(&counts, bus)));
            }
        });
        if let Some(device) = device {
            let counters = &device.counters;
            ui.label(format!(
                "Device voices: {} mixed, {} virtual, {} following, {} streams open, {} underruns, mix load {:.1}%",
                counters.voices,
                counters.virtual_voices,
                counters.following,
                counters.streams,
                counters.underruns,
                counters.mix_load * 100.0
            ));
            if !device.snapshots.is_empty() {
                ui.label(quiet(format!("Device snapshots: {}", device.snapshots.join(", "))));
            }
        }
        let playing = mixer.playing().count();
        egui::CollapsingHeader::new(format!("What's playing: {playing} voices"))
            .id_salt("mix desk playing")
            .default_open(true)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("mix desk voices").max_height(240.0).show(ui, |ui| {
                    for voice in mixer.playing().take(MAX_ROWS) {
                        ui.label(quiet(self.voice_row(cx, &voice)));
                    }
                    if playing > MAX_ROWS {
                        ui.label(quiet(format!("and {} more", playing - MAX_ROWS)));
                    }
                });
            });
        if let Some(device) = device {
            device_playing(ui, cx, device);
        }
    }

    /// One voice of the audition's, as "what's playing" lists it.
    fn voice_row(&self, cx: &AudioSlotContext<'_>, voice: &PlayingVoice) -> String {
        voice_text(
            &name_of(cx, voice.cue),
            voice.bus.mix_name(),
            voice.real,
            voice.priority,
            voice.gain_db,
            voice.occlusion,
            voice.following,
        )
    }
}

/// The device's voices, as "what's playing" lists the audition's.
fn device_playing(ui: &mut Ui, cx: &AudioSlotContext<'_>, device: &AudioReport) {
    let quiet = |text: String| RichText::new(text).small().color(Color32::from_gray(150));
    egui::CollapsingHeader::new(format!("What the device plays: {} voices", device.voices.len()))
        .id_salt("mix desk device playing")
        .default_open(false)
        .show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("mix desk device voices").max_height(240.0).show(ui, |ui| {
                for voice in device.voices.iter().take(MAX_ROWS) {
                    ui.label(quiet(device_row(cx, voice)));
                }
            });
        });
}

fn device_row(cx: &AudioSlotContext<'_>, voice: &VoiceReport) -> String {
    voice_text(
        &name_of(cx, voice.cue),
        &voice.bus,
        voice.real,
        voice.priority,
        voice.gain_db,
        voice.occlusion,
        voice.following,
    )
}
