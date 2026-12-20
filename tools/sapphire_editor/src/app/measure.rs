//! What the editor's own work takes (M6 T12, [`crate::timing`]): each pass timed, a pick and a box end to end, a
//! drag's frame from its command to the pass after it, an open and a save's way to the pixel, and what each pass and
//! drag frame did; and the passes a script draws with no window ([`Command::Idle`]), which is how a headless walk
//! of a district times an idle stretch.

use egui::Context;
use sapphire_document::walk;

use super::*;
use crate::capture::{self, Textures};
use crate::timing::{Timings, Work};

/// How far apart a script's passes are on the editor's clock, in seconds: a window at rest repaints this often
/// (`request_repaint_after` in [`Editor::ui`]), so a minute's passes poll and look at the roots as a minute does.
pub const IDLE_STEP: f64 = 0.1;

/// The longest a script's passes go on after their count waiting for a save's cook to land, in seconds of the OS's
/// clock: [`IDLE_STEP`] apart on both clocks.
const COOK_WAIT: f64 = 60.0;

/// What's waited on to be timed: each since when, with what it needs to say it's over.
#[derive(Debug, Default)]
pub(super) struct Waiting {
    /// An open, until the end of the first pass after it.
    open: Option<Stopwatch>,
    /// A drag frame, from its command, with the work done when it started, until the end of the next pass.
    edit: Option<(Stopwatch, Work)>,
    /// A save that asked for a cook, with how many cooks will have ended, landed or refused, when its own has (one
    /// more, or two if one ran when it saved), until a pass ends after that: it's a sample only if its cook landed.
    save: Option<(Stopwatch, u64)>,
    /// A command has run since the last pass ended, so the next isn't at rest.
    ran: bool,
}

/// The passes a script draws: one egui context across them, so what a pass lays out the next one finds, and the
/// editor's clock for them.
pub(super) struct ScriptPasses {
    ctx: Context,
    textures: Textures,
    time: f64,
    /// The pointer's button is held down, as a window's is through a drag (see [`HOLD_AT`]).
    pressed: bool,
}

/// Where a script's passes hold the pointer's button down while a handle is held or a brush stroke is under way:
/// off the window, so nothing in it is pressed, as a window's drag holds it down, so a pass doesn't let go of a
/// handle or a stroke a script holds (a pass with the button up ends every gesture, as one whose button went away
/// with the window's focus).
const HOLD_AT: egui::Pos2 = egui::pos2(-1000.0, -1000.0);

impl std::fmt::Debug for ScriptPasses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptPasses").field("time", &self.time).finish_non_exhaustive()
    }
}

impl Editor {
    /// What the editor's own work has taken, and what its passes and drag frames did (M6 T12).
    #[must_use]
    pub const fn timings(&self) -> &Timings {
        &self.timings
    }

    /// What the editor has done since it started, counted: a pass's share is the difference of two.
    #[must_use]
    pub fn work_done(&self) -> Work {
        let made = self.zone.made;
        Work {
            objects_made: made.objects,
            handles_indexed: made.handles,
            rows_made: made.rows,
            rows_shown: made.rows_shown,
            nodes_made: self.properties.made,
            key_steps: walk::key_steps(),
            files_read: self.audio.files_read(),
            browser_rows: self.browser.built,
            documents_read: self.documents.reads(),
            roots_walked: sapphire_document::identity::entries_walked(),
            listings_made: self.browser.listings,
            placed: sapphire_document::zone::placed_entries(),
            mark_bytes: sapphire_document::set::steps::mark_bytes(),
        }
    }

    /// An open's time starts: its read is the first of it.
    pub(super) fn opening(&mut self) {
        self.waiting.open.get_or_insert_with(Stopwatch::start);
    }

    /// A drag frame's time starts, at its command, unless one before it hasn't been drawn yet: says whether it did.
    pub(super) fn editing(&mut self) -> bool {
        let starts = self.waiting.edit.is_none();
        if starts {
            self.waiting.edit = Some((Stopwatch::start(), self.work_done()));
        }
        starts
    }

    /// The drag frame whose time [`Self::editing`] started changed nothing: it isn't one.
    pub(super) fn unedited(&mut self) {
        self.waiting.edit = None;
    }

    /// A save asked for a cook: its way to the pixel starts, unless one before it hasn't landed yet.
    pub(super) fn saving(&mut self) {
        if self.waiting.save.is_none() {
            let ended = self.cook_stats().map_or(0, |stats| stats.cooks);
            let running = self.cooker.as_ref().is_some_and(Cooker::is_running);
            self.waiting.save = Some((Stopwatch::start(), ended + 1 + u64::from(running)));
        }
    }

    /// A command ran: the pass after it isn't at rest.
    pub(super) fn ran_command(&mut self) {
        self.waiting.ran = true;
    }

    /// Times a pick or a box end to end: `pick` is the command's own work.
    pub(super) fn timed_pick(&mut self, pick: impl FnOnce(&mut Self)) {
        let watch = Stopwatch::start();
        pick(self);
        self.timings.pick.take(&watch);
    }

    /// One pass, `watch` since it started, with the work done when it did: what it ended for an open, a drag frame or
    /// a save is taken, and its work counted at rest or as a drag frame's.
    pub(super) fn passed(&mut self, watch: &Stopwatch, before: Work) {
        let micros = u64::try_from(watch.elapsed().as_micros()).unwrap_or(u64::MAX);
        self.timings.pass_all.push(micros);
        if let Some(open) = self.waiting.open.take() {
            self.timings.open.take(&open);
            self.waiting.ran = true;
            self.log_counters("an open");
        }
        let ended = self.cook_stats().map_or(0, |stats| stats.cooks);
        if let Some((save, _)) = self.waiting.save.take_if(|(_, until)| ended >= *until) {
            // The pass that took the cook's end did its work (the packs pushed, the problems listed): not at rest.
            self.waiting.ran = true;
            if self.cook_refusal().is_none() {
                self.timings.save_to_pixel.take(&save);
                self.log_counters("a save to the pixel");
            }
        }
        let now = self.work_done();
        let at_rest = self.waiting.edit.is_none() && !self.waiting.ran && self.waiting.save.is_none();
        self.timings.pass_spans(micros, at_rest);
        match self.waiting.edit.take() {
            Some((edit, then)) => {
                self.timings.edit_frame.take(&edit);
                self.timings.passed(now.since(then), true);
                // A drag's every frame: at debug, so a window's log isn't a line a frame.
                let [pass, pass_all, _, edit_frame, ..] = self.timings.counters();
                tracing::debug!(
                    editor.pass_ms = pass.1,
                    editor.pass_all_ms = pass_all.1,
                    editor.edit_frame_ms = edit_frame.1,
                    "a drag frame drawn"
                );
            }
            None if !std::mem::take(&mut self.waiting.ran) && self.waiting.save.is_none() => {
                self.timings.pass.push(micros);
                self.timings.passed(now.since(before), false);
            }
            None => {}
        }
        self.waiting.ran = false;
    }

    /// Logs each measure's newest (R9), at the end of a pass that ended `what`.
    fn log_counters(&self, what: &str) {
        let [pass, pass_all, pick, edit_frame, open, save] = self.timings.counters();
        tracing::info!(
            editor.pass_ms = pass.1,
            editor.pass_all_ms = pass_all.1,
            editor.pick_us = pick.1,
            editor.edit_frame_ms = edit_frame.1,
            editor.open_ms = open.1,
            editor.save_to_pixel_ms = save.1,
            "{what} drawn"
        );
    }

    /// What [`Command::Idle`] does: `passes` passes of the interface at `width` × `height` points with no input but
    /// the pointer's button held off the window while a handle is held or a brush stroke is under way ([`HOLD_AT`]),
    /// [`IDLE_STEP`] apart on the editor's clock, then more while a save's cook is on its way, until it lands or
    /// [`COOK_WAIT`] seconds have gone by. Refused inside a window's pass, whose passes are its own.
    pub(super) fn idle(&mut self, passes: u32, width: u32, height: u32) {
        if self.in_frame {
            self.refuse("a window draws its own passes: Idle is a script's");
            return;
        }
        if let Err(why) = capture::validate_size(width, height) {
            self.refuse(why);
            return;
        }
        let mut script = self.script_passes.take().unwrap_or_else(|| ScriptPasses {
            ctx: Context::default(),
            textures: Textures::default(),
            time: self.now,
            pressed: false,
        });
        let pass = |editor: &mut Self, script: &mut ScriptPasses| {
            script.time += IDLE_STEP;
            let mut input = capture::raw_input(width, height, script.time);
            // A gizmo's drag or a brush's stroke under way holds the button, as a hand does (M6 T13b).
            let held = editor.zone.holding() || editor.brush.stroking();
            if held != script.pressed {
                script.pressed = held;
                input.events.push(egui::Event::PointerButton {
                    pos: HOLD_AT,
                    button: egui::PointerButton::Primary,
                    pressed: held,
                    modifiers: Modifiers::NONE,
                });
            }
            let output = script.ctx.run_ui(input, |ui| editor.ui(ui));
            capture::settle(&script.ctx, &mut script.textures, output);
        };
        for _ in 0..passes {
            pass(self, &mut script);
        }
        let waited = Stopwatch::start();
        while self.waiting.save.is_some()
            && self.cooker.as_ref().is_some_and(Cooker::is_busy)
            && waited.elapsed().as_secs_f64() < COOK_WAIT
        {
            // As a window at rest repaints, so a cook's landing is seen as soon as a window would see it.
            std::thread::sleep(std::time::Duration::from_secs_f64(IDLE_STEP));
            pass(self, &mut script);
        }
        self.script_passes = Some(script);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::path::Path;
    use std::rc::Rc;

    use super::*;
    use crate::cook::{CookRefusal, CookResult, Cooked, Runner, Running};

    /// Cooks that each end when the test lets one, with the next result it was given.
    #[derive(Debug, Default)]
    struct Ends {
        results: VecDeque<CookResult>,
        let_end: usize,
    }

    #[derive(Debug)]
    struct Fake(Rc<RefCell<Ends>>);

    #[derive(Debug)]
    struct FakeCook(Rc<RefCell<Ends>>);

    impl Runner for Fake {
        fn reads(&self, _: &Path) -> bool {
            true
        }

        fn start(&mut self, _: bool) -> Result<Option<Box<dyn Running>>, CookRefusal> {
            Ok(Some(Box::new(FakeCook(Rc::clone(&self.0)))))
        }
    }

    impl Running for FakeCook {
        fn finish(&mut self, _: bool) -> Option<CookResult> {
            let mut ends = self.0.borrow_mut();
            if ends.let_end == 0 {
                return None;
            }
            ends.let_end -= 1;
            ends.results.pop_front()
        }
    }

    /// A save's way to the pixel (M6 T12): a refused cook ends the wait with no sample, and passes at rest resume;
    /// a landed one is a sample; and a save while a cook runs waits for that cook's end and then its own.
    #[test]
    fn a_save_waits_for_its_own_cook_and_a_refused_one_is_no_sample() {
        let mut editor = Editor::new(Options {
            file: None,
            content: None,
            link: Some("127.0.0.1:9".parse().expect("an address")),
            pipeline: None,
            game: None,
        });
        let ends = Rc::new(RefCell::new(Ends::default()));
        editor.cook_with(Box::new(Fake(Rc::clone(&ends))));
        let mut now = 0.0;
        // A pass: the cooker polled, as a pass polls it, then the pass's end.
        let mut pass = |editor: &mut Editor| {
            now += 1.0;
            let before = editor.work_done();
            let watch = Stopwatch::start();
            let _ = editor.cooker.as_mut().expect("a cooker").poll(now);
            editor.passed(&watch, before);
        };
        let save = |editor: &mut Editor| {
            editor.cooker.as_mut().expect("a cooker").ask(0.0);
            editor.saving();
        };
        let rest = |editor: &Editor| editor.timings.at_rest.frames;

        // Refused: the wait ends at the cook's end, with no sample; the pass that took it isn't at rest, the next is.
        ends.borrow_mut().results.push_back(Err(CookRefusal::general("refused")));
        save(&mut editor);
        pass(&mut editor);
        assert!(editor.waiting.save.is_some(), "its cook runs");
        let resting = rest(&editor);
        ends.borrow_mut().let_end = 1;
        pass(&mut editor);
        assert!(editor.waiting.save.is_none(), "the refusal ends the wait");
        assert_eq!(editor.timings.save_to_pixel.taken(), 0, "a refused save isn't a sample");
        assert_eq!(rest(&editor), resting, "the pass that took the cook's end did its work");
        pass(&mut editor);
        assert_eq!(rest(&editor), resting + 1, "and passes at rest resume");

        // Landed: one sample.
        ends.borrow_mut().results.push_back(Ok(Cooked::default()));
        save(&mut editor);
        pass(&mut editor);
        ends.borrow_mut().let_end = 1;
        pass(&mut editor);
        assert_eq!(editor.timings.save_to_pixel.taken(), 1, "a landed save is a sample");

        // A save while a cook runs: that cook's end isn't its own, the next one's is.
        ends.borrow_mut().results.extend([Ok(Cooked::default()), Ok(Cooked::default())]);
        editor.cooker.as_mut().expect("a cooker").ask(0.0);
        pass(&mut editor);
        assert!(editor.cooker.as_ref().is_some_and(Cooker::is_running), "a cook runs");
        save(&mut editor);
        ends.borrow_mut().let_end = 1;
        pass(&mut editor);
        assert!(editor.waiting.save.is_some(), "the cook running at the save isn't its own");
        assert_eq!(editor.timings.save_to_pixel.taken(), 1);
        // Its own started at that pass (it was due), and lands at the next.
        ends.borrow_mut().let_end = 1;
        pass(&mut editor);
        assert!(editor.waiting.save.is_none(), "its own cook landed");
        assert_eq!(editor.timings.save_to_pixel.taken(), 2);
    }
}
