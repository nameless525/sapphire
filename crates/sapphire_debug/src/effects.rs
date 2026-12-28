//! The screen effects panel (M1 P3): fire any preset of the world's effect library, release
//! sustained effects or clear the stack, and watch the layers playing with their weights.
//! [`EffectControls`] carries its requests to the world's [`EffectStack`], as
//! [`TodControls`](crate::TodControls) does to time of day.

use egui::{RichText, Ui};
use sapphire_core::Name;
use sapphire_world::screen_effects::{EffectClock, EffectHandle, EffectLibrary, EffectStack, STACK_CAPACITY};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Request {
    Fire(Name),
    Release,
}

/// The panel records requests in click order, even while fixed steps are paused. A full
/// queue refuses further clicks until the next step or a clear. Nothing here allocates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EffectControls {
    pending: [Option<Request>; STACK_CAPACITY],
    clear: bool,
    overflow: bool,
    missing: bool,
    /// The last push the panel made, to release.
    last: Option<EffectHandle>,
}

impl EffectControls {
    fn queue(&mut self, request: Request) {
        if self.pending[0].is_none() {
            self.overflow = false;
        }
        if let Some(slot) = self.pending.iter_mut().find(|slot| slot.is_none()) {
            *slot = Some(request);
        } else {
            self.overflow = true;
        }
    }

    /// Resolves the preset by name at the next step. A reload may reorder its library meanwhile.
    pub fn fire(&mut self, name: &str) {
        self.queue(Request::Fire(Name::new(name)));
    }

    /// Releases the sustained layers of the last push the panel made.
    pub fn release(&mut self) {
        self.queue(Request::Release);
    }

    /// Stops every effect, cancelling any earlier requests that haven't played.
    pub fn clear(&mut self) {
        *self = Self { clear: true, ..Self::default() };
    }

    /// Applies what the panel asked for since the last call.
    pub fn apply(&mut self, stack: &mut EffectStack, library: &EffectLibrary) {
        if std::mem::take(&mut self.clear) {
            stack.clear();
        }
        if self.pending[0].is_none() {
            return;
        }
        self.missing = false;
        for request in std::mem::take(&mut self.pending).into_iter().flatten() {
            match request {
                Request::Fire(name) => {
                    let preset = library.presets().iter().find(|preset| Name::new(&preset.name) == name);
                    self.last = preset.map(|preset| stack.push(preset));
                    self.missing |= self.last.is_none();
                }
                Request::Release => {
                    if let Some(push) = self.last.take() {
                        stack.release(push);
                    }
                }
            }
        }
    }
}

/// Shows the panel for the world's effect stack and presets, recording what the player asks for
/// in `controls`.
pub(crate) fn panel(
    ui: &mut Ui,
    controls: &mut EffectControls,
    effects: Option<(&EffectStack, &EffectLibrary)>,
) {
    let Some((stack, library)) = effects else {
        ui.weak("The app runs no screen effects.");
        return;
    };
    ui.horizontal_wrapped(|ui| {
        for name in library.names() {
            if ui.button(name).on_hover_text("Push this preset").clicked() {
                controls.fire(name);
            }
        }
    });
    ui.horizontal(|ui| {
        if ui.button("Release").on_hover_text("Release the last push's sustained effects").clicked() {
            controls.release();
        }
        if ui.button("Clear").on_hover_text("Stop every effect").clicked() {
            controls.clear();
        }
    });
    if controls.missing {
        ui.label("A selected preset was removed before it could play.");
    }
    if controls.overflow {
        ui.label("The queue filled. Some requests were skipped.");
    }
    let stats = stack.stats();
    ui.label(format!(
        "{} of {STACK_CAPACITY} layers, {} showing; {} pushed, {} dropped",
        stats.depth, stats.active, stats.pushed, stats.dropped
    ));
    if stack.is_empty() {
        ui.weak("Nothing playing.");
        return;
    }
    egui::Grid::new("screen effects").num_columns(4).striped(true).show(ui, |ui| {
        for heading in ["Effect", "Time", "Ends", "Weight"] {
            ui.weak(heading);
        }
        ui.end_row();
        for effect in stack.playing() {
            let clock = match effect.clock {
                EffectClock::World => "",
                EffectClock::Real => " (real time)",
            };
            ui.label(format!("{}{clock}", effect.kind.name()));
            let held = if effect.held { " held" } else { "" };
            ui.monospace(format!("{:.2} s{held}", effect.time));
            ui.monospace(if effect.end.is_finite() {
                format!("{:.2} s", effect.end)
            } else {
                "on release".to_owned()
            });
            ui.add(
                egui::ProgressBar::new(effect.weight)
                    .desired_width(80.0)
                    .text(RichText::new(format!("{:.2}", effect.weight)).monospace()),
            );
            ui.end_row();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use sapphire_time::ScaledClock;
    use sapphire_world::screen_effects::Envelope;

    #[test]
    fn pending_clicks_keep_their_names_and_order_until_the_step() {
        let mut stack = EffectStack::new(ScaledClock::new().new_local_clock());
        let mut controls = EffectControls::default();
        let library = EffectLibrary::default_effects();
        let blur = usize::from(library.find("radial_blur").unwrap().0);
        let invert = usize::from(library.find("inversion").unwrap().0);
        let mut presets = library.presets().to_vec();
        let expected = presets[blur].layers[0].effect.kind();
        presets[blur].layers[0].envelope = Envelope::Sustain { attack: 0.1, release: 0.2 };
        controls.fire("inversion");
        controls.clear();
        controls.apply(&mut stack, &library);
        assert!(stack.is_empty());

        controls.clear();
        controls.fire("radial_blur");
        controls.release();
        presets.swap(blur, invert);
        controls.apply(&mut stack, &EffectLibrary::new(presets.clone()).unwrap());
        let played = stack.playing().next().unwrap();
        assert_eq!(played.kind, expected);
        assert!(played.end.is_finite());
        controls.apply(&mut stack, &library);
        assert_eq!(stack.playing().len(), 1);

        controls.clear();
        controls.fire("radial_blur");
        presets.remove(invert);
        controls.apply(&mut stack, &EffectLibrary::new(presets).unwrap());
        assert!(stack.is_empty() && controls.missing);

        for _ in 0..=STACK_CAPACITY {
            controls.fire("radial_blur");
        }
        assert!(controls.overflow);
        controls.clear();
        controls.apply(&mut stack, &library);
        assert!(stack.is_empty() && !controls.overflow);
    }
}
