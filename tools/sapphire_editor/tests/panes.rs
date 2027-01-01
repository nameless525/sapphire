//! The panes T3 didn't have, driven as a person drives them with no window: the browser, the inspector any
//! document gets, a device's cvars, and more than one document open at once.

use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::{Key, Modifiers, Role};
use egui_kittest::kittest::{By, NodeT, Queryable};
use egui_kittest::{Harness, Node};
use sapphire_assets::MemoryPackSource;
use sapphire_assets::cue::{Bus, Cue};
use sapphire_assets::mix::Mix;
use sapphire_core::cvar::{Cvar, CvarRegistry};
use sapphire_editor::audio::{AudioPick, AudioSlot, AudioSlotContext, Picked};
use sapphire_editor::canvas::{NodeGraph, Side, WireKey, port_point};
use sapphire_editor::capture::{self, Textures};
use sapphire_editor::commands::{Command, SCRIPT_SUFFIX};
use sapphire_editor::edits;
use sapphire_editor::screen::{Aspect, StandIn};
use sapphire_editor::shell::Pane;
use sapphire_editor::{Editor, Options};
use sapphire_livelink::protocol::{DeviceStatus, ReplyBody};
use sapphire_livelink::{LinkMode, LiveLink, LivePacks, Push, list_cvars, set_cvar};
use sapphire_moves::MoveSetDocument;
use sapphire_time::Stopwatch;

mod foliage_cook;
mod refusing_cook;
mod water_cook;

const PLAYER: &str = include_str!("../../../content/combat/player/player.moves.ron");
const SLICE: &str = include_str!("../../../crates/sapphire_moves/test_content/slice.moves.ron");
const CUE: &str = include_str!("../../../content/audio/hit_heavy.cue.ron");

struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir()
            .join(format!("sapphire_editor_panes_{name}_{}_{unique}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a temp dir");
        Self(dir)
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("its folder");
        fs::write(&path, text).expect("a test file");
        path
    }

    /// A cue at `name` with a sidecar of its own, as the audio pane lists only a cue with an ID.
    fn cue(&self, name: &str, text: &str) -> PathBuf {
        let path = self.write(name, text);
        let id = sapphire_document::identity::new_id().expect("an ID");
        fs::write(
            sapphire_document::identity::sidecar_path(&path),
            sapphire_document::identity::sidecar_text(id, None),
        )
        .expect("its sidecar");
        path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// An editor on `path`, whose interface's clock runs at half a second a step, and a port nobody has.
fn harness(path: &Path) -> Harness<'static, Editor> {
    on_link(path, "127.0.0.1:9".parse().expect("an address"), 0.5)
}

fn on_link(path: &Path, link: SocketAddr, step: f32) -> Harness<'static, Editor> {
    let options = Options {
        file: Some(path.to_owned()),
        content: Some(path.with_file_name("no cook here")),
        link: Some(link),
        pipeline: None,
        game: None,
    };
    Harness::builder()
        .with_size((1400.0, 900.0))
        .with_accessibility_check(false)
        .with_step_dt(step)
        .build_ui_state(|ui, editor: &mut Editor| editor.ui(ui), Editor::new(options))
}

fn row<'a>(harness: &'a Harness<'static, Editor>, name: &'a str) -> Node<'a> {
    harness.get(By::new().role(Role::Button).label(name))
}

fn has_row(harness: &Harness<'static, Editor>, name: &str) -> bool {
    harness.query(By::new().role(Role::Button).label(name)).is_some()
}

/// Steps until a look at the roots ordered after this call lands (M6 T12g), then one more to draw what it found.
/// A step and a settle first take what's queued (a drop) and land any look already under way, which may have walked
/// before the caller's change. The next is ordered 5 s after the last landed, or 100 times that walk's time if
/// that's longer, walked on a thread of its own and landed by a later pass, so a slow runner can't be given a fixed
/// count of steps: each step waits for a walk under way.
fn next_look(harness: &mut Harness<'static, Editor>) {
    harness.run_steps(1);
    harness.state_mut().settle_roots();
    let looks = harness.state().documents().stats().scans;
    let landed = (0..240).any(|_| {
        harness.run_steps(1);
        harness.state_mut().settle_roots();
        harness.state().documents().stats().scans > looks
    });
    assert!(landed, "a look landed within 120 s of the harness's clock");
    harness.run_steps(1);
}

fn text_of(harness: &Harness<'static, Editor>) -> String {
    harness.state().current().expect("a file").text().to_owned()
}

#[test]
fn undo_button_takes_back_a_new_blank_and_its_sidecar() {
    let dir = TestDir::new("undo_new");
    let mut h = harness(&dir.write("yard.zone.ron", YARD));
    let path = dir.0.join("empty.colliders.ron");
    h.state_mut()
        .run(Command::New { kind: sapphire_document::Kind::Colliders, path: path.clone() })
        .expect("new");
    h.run_steps(3);
    h.get_by_label("Undo").click();
    h.run_steps(3);
    assert!(!path.exists() && !sapphire_document::identity::sidecar_path(&path).exists());
}

#[test]
fn the_browser_reopens_a_closed_pane_and_scrolls_to_the_last_user() {
    let dir = TestDir::new("browser_navigation");
    let path = dir.write("empty.colliders.ron", YARD_COLLIDERS);
    for at in 0..46 {
        dir.write(&format!("place{at:02}.zone.ron"), YARD);
    }
    let mut h = harness(&path);
    h.state_mut().run(Command::ClosePane(Pane::Zone)).expect("closed");
    h.state_mut().record_to(dir.0.join("browser.commands.ron"));
    h.run_steps(3);
    h.get_by_label("place00.zone.ron").click();
    h.run_steps(3);
    assert!(h.state().shell().is_open(Pane::Zone));
    assert_eq!(h.state().current().expect("zone").file_name(), "place00.zone.ron");
    assert_eq!(
        h.state()
            .recorded()
            .expect("click")
            .commands
            .iter()
            .filter(|command| matches!(command, Command::Open(_)))
            .count(),
        2
    );
    h.state_mut().run(Command::ClosePane(Pane::Zone)).expect("closed again");
    h.state_mut()
        .run(Command::WhereUsed("1ff3290e-5fa9-4f61-b891-2ca6d76b285f".parse().expect("id")))
        .expect("users");
    h.run_steps(4);
    assert!(h.query_by_label("place45.zone.ron (names it)").is_none());
    let first = h.get_by_label("place00.zone.ron (names it)").rect().center();
    h.hover_at(first);
    h.run_steps(1);
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -2000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(10);
    h.get_by_label("place45.zone.ron (names it)").click();
    h.run_steps(3);
    assert_eq!(h.state().current().expect("last zone").file_name(), "place45.zone.ron");
    assert!(h.state().shell().is_open(Pane::Zone));
}

#[test]
fn opening_another_file_keeps_new_conflict_notices_for_the_previous_document() {
    let dir = TestDir::new("open_conflict");
    let path = dir.write("slice.moves.ron", SLICE);
    let cue = dir.write("hit_heavy.cue.ron", CUE);
    let mut editor = Editor::new(Options {
        file: Some(path.clone()),
        content: Some(dir.0.join("no cook")),
        link: Some("127.0.0.1:9".parse().expect("address")),
        pipeline: None,
        game: None,
    });
    editor
        .moves_document_mut()
        .expect("moves")
        .together("edit", |document| {
            edits::set_window(
                document,
                edits::EntryRef { mv: 0, track: edits::Track::Hitboxes, index: 0 },
                5,
                9,
            )
        })
        .expect("edit");
    fs::write(&path, SLICE.replacen("startup: 5", "startup: 6", 1)).expect("external change");
    editor.open(&cue);
    assert!(
        editor
            .notice()
            .is_some_and(|notice| notice.trouble && notice.text.contains("slice.moves.ron changed on disk"))
    );
}

#[test]
fn a_refused_rename_uses_the_previous_slots_successful_preview() {
    let dir = TestDir::new("refused_rename");
    let path = dir.write("slice.moves.ron", SLICE);
    let mut editor = Editor::new(Options {
        file: Some(path),
        content: Some(dir.0.join("no cook")),
        link: Some("127.0.0.1:9".parse().expect("address")),
        pipeline: None,
        game: None,
    });
    let before = editor.preview_run().expect("run").clone();
    let property = "moves[\"light_1\"].name".parse::<sapphire_document::PropertyPath>().expect("path");
    editor
        .moves_document_mut()
        .expect("document")
        .set_literal("rename", &property, "\"renamed\"")
        .expect("edit");
    editor.refresh();
    assert!(!editor.problems().is_empty(), "neutral still names light_1");
    assert_eq!(editor.selected_move_name(), Some("renamed"));
    assert_eq!(editor.preview_run(), Some(&before));
    assert!(editor.select_move("skill"));
    assert_eq!(editor.preview_run().expect("another prior move").move_name, "skill");
}

fn name_of(harness: &Harness<'static, Editor>) -> String {
    harness.state().current().expect("a file").file_name()
}

fn undo(harness: &mut Harness<'static, Editor>) {
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run_steps(2);
}

/// The widget of `role` on the row of the label `name`.
fn beside<'a>(harness: &'a Harness<'static, Editor>, name: &'a str, role: Role) -> Node<'a> {
    // With the same words twice, as both finds, it's the one further right.
    let label = harness
        .get_all_by_label(name)
        .map(|label| label.rect())
        .max_by(|a, b| a.left().total_cmp(&b.left()))
        .unwrap_or_else(|| panic!("no {name}"));
    harness
        .get_all(By::new().role(role))
        .find(|node| {
            let rect = node.rect();
            rect.left() >= label.left() && (rect.center().y - label.center().y).abs() < 8.0
        })
        .unwrap_or_else(|| panic!("nothing of {role:?} beside {name}"))
}

/// Opens a closed place of the Properties pane, by the arrow left of its name.
fn expand(harness: &mut Harness<'static, Editor>, name: &str) {
    let label = harness.get_by_label(name).rect();
    expand_at(harness, label);
}

/// Opens the `nth` property shown with the label `name`, from the top.
fn expand_nth(harness: &mut Harness<'static, Editor>, name: &str, nth: usize) {
    let label = harness.get_all_by_label(name).nth(nth).expect("a property of that name").rect();
    expand_at(harness, label);
}

fn expand_at(harness: &mut Harness<'static, Editor>, label: egui::Rect) {
    let arrow = egui::pos2(label.left() - 10.0, label.center().y);
    harness.hover_at(arrow);
    harness.run_steps(1);
    harness.drag_at(arrow);
    harness.run_steps(1);
    harness.drop_at(arrow);
    harness.run_steps(4);
}

/// The browser, a section a kind: a click opens each as what it is, and what's open says so in its row.
#[test]
fn the_browser_opens_each_document_as_its_kind() {
    let dir = TestDir::new("browser");
    let path = dir.write("a/player.moves.ron", PLAYER);
    dir.write("a/hit_heavy.cue.ron", CUE);
    dir.write("a/.hidden/not_listed.cue.ron", CUE);
    let mut harness = harness(&path);
    // Its own folder is where it looks, with no repository around it.
    harness.state_mut().documents_mut().set_roots(vec![dir.0.clone()]);
    harness.state_mut().documents_mut().rescan().expect("a look");
    harness.run_steps(2);
    assert!(harness.get_all_by_label("Moves").count() >= 2, "a section of the browser's, and a tab");
    let _ = harness.get_by_label("Cues");
    assert!(has_row(&harness, "player.moves.ron"));

    row(&harness, "hit_heavy.cue.ron").click();
    harness.run_steps(3);
    assert_eq!(name_of(&harness), "hit_heavy.cue.ron");
    assert_eq!(harness.state().selected_move_name(), Some("light_1"), "the timeline stays on the moves");
    let current = harness.state().current().expect("a file");
    assert_eq!(current.text(), CUE);

    // A row says what's unsaved, in any document, from any document.
    let id = current.id();
    let path_of_sound = "play[0].of[0]".parse().expect("a path");
    harness
        .state_mut()
        .documents_mut()
        .any_mut(id)
        .expect("open")
        .remove_entry("x", &path_of_sound)
        .expect("gone");
    harness.run_steps(2);
    assert!(has_row(&harness, "hit_heavy.cue.ron *"));
    row(&harness, "player.moves.ron").click();
    harness.run_steps(3);
    assert_eq!(name_of(&harness), "player.moves.ron");
    assert!(has_row(&harness, "hit_heavy.cue.ron *"));

    // A file that changed under edits says so in its row, and a notice says what, since it isn't the one shown.
    fs::write(dir.0.join("a/hit_heavy.cue.ron"), CUE.replacen("-3.0", "-4.0", 1)).expect("someone's save");
    harness.run_steps(4);
    assert!(has_row(&harness, "hit_heavy.cue.ron !"));
    let notice = harness.state().notice().expect("a notice");
    assert!(notice.text.contains("hit_heavy.cue.ron"), "{notice:?}");

    // Finding narrows it, by any part of the path.
    let find = beside(&harness, "Find", Role::TextInput);
    find.click();
    harness.run_steps(1);
    beside(&harness, "Find", Role::TextInput).type_text("cue");
    harness.run_steps(2);
    assert!(!has_row(&harness, "player.moves.ron"));
    assert!(has_row(&harness, "hit_heavy.cue.ron !"));
}

#[test]
fn undo_in_find_edits_the_filter_and_leaves_the_document_alone() {
    let dir = TestDir::new("filter_history");
    let mut h = harness(&dir.write("yard.zone.ron", YARD));
    h.state_mut()
        .run(Command::SetProperty { path: "grid.cell_size".into(), value: "32.0".into() })
        .expect("edit");
    let edited = text_of(&h);
    assert_ne!(edited, YARD);
    h.run_steps(2);
    beside(&h, "Find", Role::TextInput).click();
    h.run_steps(1);
    beside(&h, "Find", Role::TextInput).type_text("unmatched");
    h.run_steps(2);
    assert!(!has_row(&h, "yard.zone.ron *"));
    undo(&mut h);
    assert!(has_row(&h, "yard.zone.ron *"));
    assert_eq!(text_of(&h), edited);
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    h.run_steps(2);
    assert!(!has_row(&h, "yard.zone.ron *"));
    assert_eq!(text_of(&h), edited);
}

#[test]
fn clicking_an_unindexed_document_clears_the_previous_where_used_target() {
    let dir = TestDir::new("pick_without_id");
    let path = dir.write("yard.zone.ron", YARD);
    dir.write("empty.colliders.ron", YARD_COLLIDERS);
    let mut h = harness(&path);
    h.run_steps(2);
    row(&h, "yard.zone.ron").click();
    h.run_steps(2);
    assert!(has_row(&h, "Where used"));
    row(&h, "empty.colliders.ron").click();
    h.run_steps(2);
    assert_eq!(name_of(&h), "empty.colliders.ron");
    assert!(!has_row(&h, "Where used"));
}

/// The timeline's edits are its document's, whichever the top bar was on: it comes back, so what's saved or undone
/// next is what was just changed.
#[test]
fn an_edit_on_the_timeline_goes_to_its_document() {
    let dir = TestDir::new("back");
    let path = dir.write("player.moves.ron", PLAYER);
    dir.write("hit_heavy.cue.ron", CUE);
    let mut harness = harness(&path);
    harness.run_steps(2);
    row(&harness, "hit_heavy.cue.ron").click();
    harness.run_steps(3);
    assert_eq!(name_of(&harness), "hit_heavy.cue.ron");

    let end = harness.get_by_label("hit volumes light_1_hit 7..11 end").rect().center();
    harness.hover_at(end);
    harness.run_steps(2);
    harness.drag_at(end);
    harness.run_steps(1);
    harness.hover_at(end + egui::vec2(40.0, 0.0));
    harness.run_steps(1);
    harness.drop_at(end + egui::vec2(40.0, 0.0));
    harness.run_steps(3);
    assert_eq!(name_of(&harness), "player.moves.ron");
    assert_ne!(text_of(&harness), PLAYER);
    undo(&mut harness);
    assert_eq!(text_of(&harness), PLAYER);
}

/// The list comes from a look, and a look comes from the timer, not from each frame or each open: a new file
/// shows within five seconds and a look doesn't happen during a drag.
#[test]
fn the_browser_looks_on_a_timer_and_not_during_a_gesture() {
    let dir = TestDir::new("timer");
    let path = dir.write("player.moves.ron", PLAYER);
    let mut harness = harness(&path);
    harness.run_steps(2);
    let scans = |harness: &Harness<'static, Editor>| harness.state().documents().stats().scans;
    let before = scans(&harness);
    // A second and a half, all drawn.
    harness.run_steps(3);
    assert_eq!(scans(&harness), before, "no look a frame");

    dir.write("later.cue.ron", CUE);
    assert!(!has_row(&harness, "later.cue.ron"));
    harness.run_steps(12);
    // Walked off the frame's thread and landed by the first pass after (M6 T12g): waited for, to be sure of it.
    harness.state_mut().settle_roots();
    harness.run_steps(1);
    assert!(scans(&harness) > before);
    assert!(has_row(&harness, "later.cue.ron"));

    // A new ID takes one look, to be sure of it, and going to what's open takes none.
    let before = scans(&harness);
    harness.state_mut().open(&dir.0.join("later.cue.ron"));
    assert_eq!(name_of(&harness), "later.cue.ron");
    assert_eq!(scans(&harness), before + 1);
    let before = scans(&harness);
    harness.state_mut().open(&path);
    harness.state_mut().open(&dir.0.join("later.cue.ron"));
    assert_eq!(scans(&harness), before, "both are known");

    // A window's end held down: a drag's frames stay even.
    row(&harness, "player.moves.ron").click();
    harness.run_steps(2);
    let end = harness.get_by_label("hit volumes light_1_hit 7..11 end").rect().center();
    harness.hover_at(end);
    harness.run_steps(2);
    harness.drag_at(end);
    harness.run_steps(1);
    harness.hover_at(end + egui::vec2(30.0, 0.0));
    harness.run_steps(1);
    assert!(harness.state().current().expect("a file").in_gesture());
    let before = scans(&harness);
    dir.write("during.cue.ron", CUE);
    harness.run_steps(14);
    assert_eq!(scans(&harness), before);
    assert!(!has_row(&harness, "during.cue.ron"));
    harness.drop_at(end);
    next_look(&mut harness);
    assert!(has_row(&harness, "during.cue.ron"), "the look comes once it's over");
}

/// M6 T12g: the timer's look is walked off the frame's thread, so no pass walks the roots; one that finds what the
/// last one did makes the browser's listing again no more, and one that finds a new file lists it, once.
#[test]
fn a_look_that_finds_nothing_new_makes_no_listing_and_one_that_finds_a_file_lists_it() {
    let dir = TestDir::new("news");
    let path = dir.write("player.moves.ron", PLAYER);
    let mut harness = harness(&path);
    harness.run_steps(2);
    let scans = |harness: &Harness<'static, Editor>| harness.state().documents().stats().scans;
    // Past the next look, waited for: landed, it found the same.
    let (before, looks) = (harness.state().work_done(), scans(&harness));
    harness.run_steps(12);
    harness.state_mut().settle_roots();
    harness.run_steps(1);
    let rested = harness.state().work_done().since(before);
    assert!(scans(&harness) > looks, "a look landed");
    assert_eq!(rested.listings_made, 0, "nothing new: the listing stands");
    assert_eq!(rested.roots_walked, 0, "and no pass walked the roots");
    assert!(rested.browser_rows > 0, "the rows that show still built from it");

    // A new file: the next look finds it, and the listing is made once, with its row.
    dir.write("later.cue.ron", CUE);
    let (before, looks) = (harness.state().work_done(), scans(&harness));
    next_look(&mut harness);
    let found = harness.state().work_done().since(before);
    assert!(scans(&harness) > looks, "a look landed");
    assert!(has_row(&harness, "later.cue.ron"));
    assert_eq!(found.listings_made, 1, "made again once, for the new file: {found:?}");
    assert_eq!(found.roots_walked, 0, "walked off the frame's thread");
}

/// Copying a document with its sidecar makes two claims of one ID. The open one stays open and editable, and a
/// notice says what to do, once.
#[test]
fn a_copy_made_with_its_sidecar_says_so_once() {
    let dir = TestDir::new("copy");
    let path = dir.write("player.moves.ron", PLAYER);
    let mut harness = harness(&path);
    harness.run_steps(2);
    let sidecar = fs::read_to_string(dir.0.join("player.moves.ron.meta")).expect("a sidecar");
    dir.write("copy.moves.ron", PLAYER);
    dir.write("copy.moves.ron.meta", &sidecar);
    harness.run_steps(12);
    harness.state_mut().settle_roots();
    let notice = harness.state().notice().expect("a notice").clone();
    assert!(notice.trouble);
    assert!(notice.text.contains("hold the same ID"), "{notice:?}");
    assert_eq!(name_of(&harness), "player.moves.ron");

    let edit = harness.state_mut().moves_document_mut().expect("moves").set_text(
        "edit",
        &"moves[0].startup".parse().expect("a path"),
        "8",
    );
    edit.expect("still editable");
}

#[test]
fn a_number_held_across_save_or_undo_restarts_one_step() {
    for boundary in [Command::Save, Command::Undo] {
        let dir = TestDir::new("drag_boundary");
        let path = dir.write("hit_heavy.cue.ron", CUE);
        let mut harness = harness(&path);
        harness.run_steps(2);
        harness.get_by_label("Properties").click();
        harness.run_steps(3);
        expand(&mut harness, "volume_db");
        let field = harness
            .get_all(By::new().role(Role::SpinButton))
            .find(|number| number.accesskit_node().numeric_value() == Some(-3.0))
            .expect("the volume's lower end")
            .rect()
            .center();
        harness.hover_at(field);
        harness.run_steps(1);
        harness.drag_at(field);
        harness.run_steps(1);
        let point = |x| field + egui::vec2(x, 0.0);
        harness.hover_at(point(20.0));
        harness.run_steps(1);
        assert_ne!(text_of(&harness), CUE);
        harness.state_mut().run(boundary).expect("a step boundary");
        let saved = text_of(&harness);
        for x in [30.0, 40.0, 50.0] {
            harness.hover_at(point(x));
            harness.run_steps(1);
        }
        harness.hover_at(point(60.0));
        harness.drop_at(point(60.0));
        harness.run_steps(2);
        assert_ne!(text_of(&harness), saved);
        undo(&mut harness);
        assert_eq!(text_of(&harness), saved);
    }
}

/// A cue is nothing the timeline knows. Every kind of value of it is edited from its reflection alone: a number,
/// a word that's refused and one that isn't, an `Option`, a variant and a list's entry, and each is a step of its
/// document's undo.
#[test]
fn properties_edit_a_document_the_editor_knows_nothing_of() {
    let dir = TestDir::new("properties");
    let path = dir.write("hit_heavy.cue.ron", CUE);
    let mut harness = harness(&path);
    harness.run_steps(2);
    harness.get_by_label("Properties").click();
    harness.run_steps(3);

    // A number, by its widget, at the file's own spot and nowhere else.
    expand(&mut harness, "volume_db");
    let number = harness
        .get_all(By::new().role(Role::SpinButton))
        .find(|number| number.accesskit_node().numeric_value() == Some(-3.0))
        .expect("the volume's lower end");
    number.focus();
    harness.run_steps(3);
    harness
        .get_all(By::new().role(Role::SpinButton))
        .find(|number| number.is_focused())
        .expect("a number has the keyboard")
        .type_text("2");
    harness.run_steps(2);
    harness.key_press(Key::Enter);
    harness.run_steps(3);
    assert!(text_of(&harness).contains("volume_db: (2.00, -1.0)"), "{}", text_of(&harness));
    assert_eq!(harness.state().current().expect("a file").undo_label(), Some("edit 0"));
    undo(&mut harness);
    assert_eq!(text_of(&harness), CUE);
    expand(&mut harness, "volume_db");

    // An `Option`, off and back by undo, keeping what was in it. Off is its default, which the file leaves out.
    beside(&harness, "attenuation", Role::CheckBox).click();
    harness.run_steps(3);
    assert!(!text_of(&harness).contains("attenuation"), "{}", text_of(&harness));
    undo(&mut harness);
    assert_eq!(text_of(&harness), CUE);

    // A variant.
    harness.get(By::new().role(Role::ComboBox).value("Sfx")).click();
    harness.run_steps(2);
    harness.get_by_label("Ambience").click();
    harness.run_steps(3);
    assert!(text_of(&harness).contains("bus: Ambience,"), "{}", text_of(&harness));
    undo(&mut harness);
    assert_eq!(text_of(&harness), CUE);

    // A list's entry goes, and the comment that was the file's stays where it is on the others.
    // The cue's sounds are a random node's (M6 U4a): `play`, its one field, its `of`, and the first sound's ID.
    for name in ["play", "0", "of"] {
        expand(&mut harness, name);
    }
    expand_nth(&mut harness, "0", 1);
    harness.get_all(By::new().role(Role::Button).label("x")).next().expect("an entry").click();
    harness.run_steps(3);
    let parsed = text_of(&harness);
    assert!(!parsed.contains("777260c4"), "{parsed}");
    assert!(parsed.contains("impactPunch_heavy_001"), "{parsed}");
    undo(&mut harness);
    assert_eq!(text_of(&harness), CUE);

    // A list that can't make a new entry says so: an ID has no default.
    // The `of` list's, not its weights'.
    let of = harness.get_by_label("of").rect();
    harness
        .get_all(By::new().role(Role::Button).label("+"))
        .find(|plus| (plus.rect().center().y - of.center().y).abs() < 8.0)
        .expect("a + on the row of `of`")
        .click();
    harness.run_steps(3);
    assert!(harness.state().notice().is_some_and(|notice| notice.trouble), "{:?}", harness.state().notice());
    assert_eq!(text_of(&harness), CUE);

    // What the parser won't have stays where it's typed, stops the rest and can be dropped.
    let first_sound = "\"777260c4-e322-4f49-9a56-69565c28b7a0\"";
    let field = harness.get(By::new().role(Role::TextInput).value(first_sound));
    field.click();
    harness.run_steps(2);
    harness.get(By::new().role(Role::TextInput).value(first_sound)).type_text("x");
    harness.run_steps(2);
    harness.key_press(Key::Enter);
    harness.run_steps(3);
    assert_eq!(text_of(&harness), CUE);
    assert!(harness.query_by_label_contains("can't go in 0").is_some());
    assert!(harness.state_mut().run(Command::Begin("drag".into())).is_err());
    assert!(!harness.state().documents().in_gesture());
    assert!(!harness.state().current().expect("open").in_gesture());
    harness.get_by_label("Drop it").click();
    harness.run_steps(3);
    assert_eq!(text_of(&harness), CUE);
    assert!(!harness.state().is_dirty());

    // One it will have goes in as typed, with what it writes the bytes it was given.
    let other = "\"11111111-2222-4333-8444-555555555555\"";
    let field = harness.get(By::new().role(Role::TextInput).value(first_sound));
    field.click();
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(1);
    harness.get(By::new().role(Role::TextInput).value(first_sound)).type_text(other);
    harness.run_steps(2);
    harness.key_press(Key::Enter);
    harness.run_steps(3);
    assert_eq!(text_of(&harness), CUE.replacen(first_sound, other, 1));
    harness.state_mut().undo();
    harness.run_steps(2);
    assert_eq!(text_of(&harness), CUE);
}

/// A click on a problem's row, a field of another document, comes after what was being typed: the value goes in, and
/// the editor is where the click went, not back where the value was typed.
#[test]
fn a_field_picked_elsewhere_while_typing_is_gone_to() {
    let dir = TestDir::new("typed_then_picked");
    let path = dir.write("hit_heavy.cue.ron", CUE);
    let moves = dir.write("player.moves.ron", PLAYER);
    let mut harness = harness(&path);
    harness.state_mut().run(Command::Open(moves.clone())).expect("the moves");
    harness.state_mut().run(Command::Open(path)).expect("the cue");
    harness.state_mut().run(Command::OpenPane(Pane::Properties)).expect("the pane");
    harness.run_steps(3);
    for name in ["play", "0", "of"] {
        expand(&mut harness, name);
    }
    expand_nth(&mut harness, "0", 1);
    let first_sound = "\"777260c4-e322-4f49-9a56-69565c28b7a0\"";
    let other = "\"11111111-2222-4333-8444-555555555555\"";
    harness.get(By::new().role(Role::TextInput).value(first_sound)).click();
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(1);
    harness.get(By::new().role(Role::TextInput).value(first_sound)).type_text(other);
    harness.run_steps(2);

    let picked = sapphire_editor::commands::Picked { document: moves, path: "moves[0].startup".to_owned() };
    harness.state_mut().run(Command::SelectField(picked)).expect("the field");
    harness.run_steps(3);
    assert_eq!(harness.state().current().expect("a document").file_name(), "player.moves.ron");
    harness.state_mut().run(Command::Open(dir.0.join("hit_heavy.cue.ron"))).expect("the cue");
    assert_eq!(text_of(&harness), CUE.replacen(first_sound, other, 1), "what was typed went in");
}

/// What the panes look like, with no window: for a person, or an agent, to read.
#[test]
fn a_capture_of_the_panes_reads() {
    let dir = TestDir::new("capture");
    let path = dir.write("hit_heavy.cue.ron", CUE);
    dir.write("player.moves.ron", PLAYER);
    let mut editor = Editor::new(Options {
        file: Some(dir.0.join("player.moves.ron")),
        content: Some(dir.0.join("no cook here")),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: None,
        game: None,
    });
    editor.open(&path);
    editor.shell_mut().open(Pane::Properties);
    let ctx = egui::Context::default();
    let mut textures = Textures::default();
    let (width, height) = (1400, 900);
    let mut last = None;
    for pass in 0..4 {
        let input = capture::raw_input(width, height, f64::from(pass) * 0.1);
        let output = ctx.run_ui(input, |ui| editor.ui(ui));
        if pass == 3 {
            last = Some(capture::rasterize(&ctx, &mut textures, output, width, height));
        } else {
            capture::settle(&ctx, &mut textures, output);
        }
    }
    let folder = std::env::var_os("SAPPHIRE_EDITOR_CAPTURES")
        .map_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")), PathBuf::from);
    fs::create_dir_all(&folder).expect("a folder for captures");
    last.expect("a capture").write_png(&folder.join("panes.png")).expect("written");
}

/// A new entry comes from the type, on a list that can make one, and the timeline sees it.
#[test]
fn properties_add_an_entry_from_its_type() {
    let dir = TestDir::new("add");
    let path = dir.write("slice.moves.ron", SLICE);
    let mut harness = harness(&path);
    harness.run_steps(2);
    harness.get_by_label("Properties").click();
    harness.run_steps(3);
    let moves = MoveSetDocument::parse(SLICE).expect("parses").moves.len();
    beside(&harness, "moves", Role::Button).click();
    harness.run_steps(3);
    assert_eq!(harness.state().notice(), None);
    let added = MoveSetDocument::parse(&text_of(&harness)).expect("parses");
    assert_eq!(added.moves.len(), moves + 1);
    undo(&mut harness);
    assert_eq!(text_of(&harness), SLICE);
}

/// Past its cap a document lets its oldest steps go. Undo at the floor stays clickable, to say why it won't, and
/// leaves the text and the marks alone.
#[test]
fn undo_past_the_cap_says_so() {
    let dir = TestDir::new("cap");
    let path = dir.write("slice.moves.ron", SLICE);
    let mut harness = harness(&path);
    harness.run_steps(2);
    let id = harness.state().current().expect("a file").id();
    harness.state_mut().documents_mut().any_mut(id).expect("open").set_history_limit(600);
    let entry = edits::EntryRef { mv: 0, track: edits::Track::Cues, index: 0 };
    for at in 1..=9 {
        let document = harness.state_mut().moves_document_mut().expect("moves");
        document.together("move a cue", |document| edits::set_instant(document, entry, at)).expect("an edit");
    }
    harness.run_steps(2);
    let forgotten = harness.state().documents().any(id).expect("open").forgotten();
    assert!(forgotten > 0, "the cap is low enough to test");
    while harness.state().current().expect("a file").undo_label().is_some() {
        harness.state_mut().undo();
    }
    harness.run_steps(2);
    let floor = text_of(&harness);
    assert_ne!(floor, SLICE, "what's older is gone");
    assert_eq!(harness.state().notice(), None);

    harness.get_by_label("Undo").click();
    harness.run_steps(3);
    let notice = harness.state().notice().expect("it says why");
    assert!(notice.text.contains("nothing older to undo"), "{notice:?}");
    assert_eq!(text_of(&harness), floor, "and does nothing else");
    assert!(harness.state().is_dirty(), "and it's still not what the file has");

    // A save still saves, and redo still goes forward.
    harness.state_mut().redo();
    harness.run_steps(2);
    assert_ne!(text_of(&harness), floor);
}

/// Quit asks about every document and saves them all; Close asks about one.
#[test]
fn several_documents_with_edits_are_all_asked_about_and_saved() {
    let dir = TestDir::new("several");
    let path = dir.write("slice.moves.ron", SLICE);
    let cue = dir.write("hit_heavy.cue.ron", CUE);
    let mut harness = harness(&path);
    harness.run_steps(2);
    let entry = edits::EntryRef { mv: 0, track: edits::Track::Cues, index: 0 };
    let edit = harness.state_mut().moves_document_mut().expect("moves");
    edit.together("move a cue", |document| edits::set_instant(document, entry, 3)).expect("an edit");
    let moved = edit.text().to_owned();
    row(&harness, "hit_heavy.cue.ron").click();
    harness.run_steps(2);
    let id = harness.state().current().expect("a file").id();
    let path_of_sound = "play[0].of[0]".parse().expect("a path");
    let less = {
        let document = harness.state_mut().documents_mut().any_mut(id).expect("open");
        document.remove_entry("x", &path_of_sound).expect("gone");
        document.text().to_owned()
    };
    harness.run_steps(2);

    // Close: for this document alone, and each answer does what it says.
    harness.get_by_label("Close file").click();
    harness.run_steps(2);
    harness.get_by_label("Keep editing").click();
    harness.run_steps(2);
    assert_eq!(name_of(&harness), "hit_heavy.cue.ron");
    harness.get_by_label("Close file").click();
    harness.run_steps(2);
    harness.get_by_label("Close without saving").click();
    harness.run_steps(2);
    assert_eq!(name_of(&harness), "slice.moves.ron", "the moves are left");
    assert_eq!(fs::read_to_string(&cue).expect("the file"), CUE, "not saved");
    row(&harness, "hit_heavy.cue.ron").click();
    harness.run_steps(2);
    let id = harness.state().current().expect("a file").id();
    assert_eq!(text_of(&harness), CUE, "opened again from the file");
    harness
        .state_mut()
        .documents_mut()
        .any_mut(id)
        .expect("open")
        .remove_entry("x", &path_of_sound)
        .expect("gone");
    harness.run_steps(2);

    harness.state_mut().request_quit();
    assert!(!harness.state().may_quit());
    harness.run_steps(2);
    harness.get_by_label("Save and quit").click();
    harness.run_steps(2);
    assert!(harness.state().may_quit());
    assert_eq!(fs::read_to_string(&path).expect("the file"), moved);
    assert_eq!(fs::read_to_string(&cue).expect("the file"), less);
}

/// A quit's save that can't finish for one document doesn't quit, and saves the rest.
#[test]
fn a_quit_that_cant_save_one_saves_the_rest_and_stays() {
    let dir = TestDir::new("several_fail");
    let path = dir.write("slice.moves.ron", SLICE);
    let cue = dir.write("hit_heavy.cue.ron", CUE);
    let mut harness = harness(&path);
    harness.run_steps(2);
    let entry = edits::EntryRef { mv: 0, track: edits::Track::Cues, index: 0 };
    let edit = harness.state_mut().moves_document_mut().expect("moves");
    edit.together("move a cue", |document| edits::set_instant(document, entry, 3)).expect("an edit");
    let moved = edit.text().to_owned();
    row(&harness, "hit_heavy.cue.ron").click();
    harness.run_steps(2);
    let id = harness.state().current().expect("a file").id();
    let document = harness.state_mut().documents_mut().any_mut(id).expect("open");
    document.remove_entry("x", &"play[0].of[0]".parse().expect("a path")).expect("gone");
    fs::write(&cue, "someone's").expect("a change on disk");

    harness.state_mut().request_quit();
    harness.run_steps(2);
    harness.get_by_label("Save and quit").click();
    harness.run_steps(2);
    assert!(!harness.state().may_quit());
    assert!(harness.state().notice().is_some_and(|notice| notice.trouble), "{:?}", harness.state().notice());
    assert_eq!(fs::read_to_string(&path).expect("the file"), moved);
    assert_eq!(fs::read_to_string(&cue).expect("the file"), "someone's");
}

/// A third answer to a change on disk: each edit that still fits goes back on what the file says now.
#[test]
fn a_conflict_can_put_edits_back_on_the_files_text() {
    let dir = TestDir::new("rebase");
    let path = dir.write("slice.moves.ron", SLICE);
    let mut harness = harness(&path);
    harness.run_steps(2);
    let entry = edits::EntryRef { mv: 0, track: edits::Track::Cues, index: 0 };
    let edit = harness.state_mut().moves_document_mut().expect("moves");
    edit.together("move a cue", |document| edits::set_instant(document, entry, 3)).expect("an edit");
    let by_hand = SLICE.replacen("damage: 6,", "damage: 9,", 1);
    assert_ne!(by_hand, SLICE);
    fs::write(&path, &by_hand).expect("someone's save");
    harness.run_steps(4);
    assert!(harness.state().current().expect("a file").conflict().is_some());
    harness.get_by_label("Mine on top of the file's").click();
    harness.run_steps(3);
    let text = text_of(&harness);
    assert!(text.contains("damage: 9,"), "{text}");
    let document = MoveSetDocument::parse(&text).expect("parses");
    assert_eq!(document.moves[0].cues[0].at, 3);
    assert!(harness.state().current().expect("a file").conflict().is_none());
    let notice = harness.state().notice().expect("it says");
    assert!(notice.text.contains("1 edits went back"), "{notice:?}");
}

static BRIGHT: Cvar<f32> = Cvar::with_range("test.bright", 1.0, 0.0, 4.0, "How bright.");
static FOG: Cvar<bool> = Cvar::new("test.fog", true, "Whether there's fog.");

/// A device of the test's own: real live link and a real socket, answering as an app does from a real registry.
struct CvarDevice {
    address: SocketAddr,
    refusal: Arc<Mutex<Option<String>>>,
    listed: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl CvarDevice {
    fn start() -> Self {
        let packs = Arc::new(LivePacks::new(MemoryPackSource::new()));
        let address = SocketAddr::from(([127, 0, 0, 1], 0));
        let link = LiveLink::start(LinkMode::Listen(address), packs).expect("a listener");
        let address = link.address();
        let mut cvars = CvarRegistry::new();
        cvars.register(&BRIGHT).expect("registered");
        cvars.register(&FOG).expect("registered");
        let refusal = Arc::new(Mutex::new(None::<String>));
        let listed = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::spawn({
            let (refusal, listed, stop) = (Arc::clone(&refusal), Arc::clone(&listed), Arc::clone(&stop));
            move || {
                while !stop.load(Ordering::Relaxed) {
                    match link.poll() {
                        Some(Push::Status { reply }) => {
                            reply.reply(ReplyBody::Status(DeviceStatus {
                                platform: "here".to_owned(),
                                cook: "desktop".to_owned(),
                                ..DeviceStatus::default()
                            }));
                        }
                        Some(Push::Cvars { reply }) => {
                            listed.fetch_add(1, Ordering::Relaxed);
                            reply.reply(list_cvars(&cvars));
                        }
                        Some(Push::Cvar { name, value, reply }) => {
                            if let Some(why) = refusal.lock().expect("the refusal").clone() {
                                reply.refuse(why);
                            } else {
                                reply.reply(set_cvar(&cvars, &name, &value));
                            }
                        }
                        Some(_) => {}
                        None => std::thread::sleep(Duration::from_millis(2)),
                    }
                }
            }
        });
        Self { address, refusal, listed, stop, thread: Some(thread) }
    }
}

impl Drop for CvarDevice {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn until(
    harness: &mut Harness<'static, Editor>,
    what: &str,
    mut done: impl FnMut(&Harness<'static, Editor>) -> bool,
) {
    let started = Stopwatch::start();
    while !done(harness) {
        assert!(started.elapsed() < Duration::from_secs(30), "never saw {what}");
        harness.run_steps(1);
        std::thread::sleep(Duration::from_millis(5));
    }
    harness.run_steps(1);
}

fn type_into_the_number(harness: &mut Harness<'static, Editor>, value: f64, typed: &str) {
    harness
        .get_all(By::new().role(Role::SpinButton))
        .find(|number| number.accesskit_node().numeric_value() == Some(value))
        .expect("the number")
        .focus();
    harness.run_steps(3);
    harness
        .get_all(By::new().role(Role::SpinButton))
        .find(|number| number.is_focused())
        .expect("a number has the keyboard")
        .type_text(typed);
    harness.run_steps(2);
    harness.key_press(Key::Enter);
    harness.run_steps(3);
}

/// The device says what it has and what each takes, and the panel sets it: real values in a real registry. It
/// asks only while it's being looked at. A refusal shows, and nothing's left of the last one when one's taken.
#[test]
fn cvars_come_from_the_device_and_set_it() {
    BRIGHT.reset();
    FOG.reset();
    let device = CvarDevice::start();
    let dir = TestDir::new("cvars");
    let path = dir.write("slice.moves.ron", SLICE);
    let mut harness = on_link(&path, device.address, 0.05);
    until(&mut harness, "the device", |harness| harness.state().link().device().is_some());
    std::thread::sleep(Duration::from_millis(1200));
    harness.run_steps(3);
    assert_eq!(device.listed.load(Ordering::Relaxed), 0, "nobody's looking");

    harness.get_by_label("Cvars").click();
    harness.run_steps(1);
    until(&mut harness, "the list", |harness| harness.query_by_label("test.bright").is_some());
    assert!(device.listed.load(Ordering::Relaxed) >= 1);

    type_into_the_number(&mut harness, 1.0, "2");
    until(&mut harness, "the number set", |_| (BRIGHT.get() - 2.0).abs() < 1e-6);
    beside(&harness, "test.fog", Role::CheckBox).click();
    harness.run_steps(1);
    until(&mut harness, "the switch set", |_| !FOG.get());

    // Told back to what it was by its row's button.
    beside(&harness, "test.fog", Role::Button).click();
    harness.run_steps(1);
    until(&mut harness, "the switch reset", |_| FOG.get());

    *device.refusal.lock().expect("the refusal") = Some("not this one".to_owned());
    type_into_the_number(&mut harness, 2.0, "3");
    until(&mut harness, "the refusal", |harness| {
        harness.query_by_label("test.bright: not this one").is_some()
    });
    assert!((BRIGHT.get() - 2.0).abs() < 1e-6, "the device kept what it had");
    *device.refusal.lock().expect("the refusal") = None;
    until(&mut harness, "what the device says, back", |harness| {
        harness
            .get_all(By::new().role(Role::SpinButton))
            .any(|number| number.accesskit_node().numeric_value() == Some(2.0))
    });

    // Finding narrows it.
    beside(&harness, "Find", Role::TextInput).click();
    harness.run_steps(1);
    harness
        .get_all(By::new().role(Role::TextInput))
        .find(|field| field.is_focused())
        .expect("the field")
        .type_text("fog");
    harness.run_steps(2);
    assert!(harness.query_by_label("test.bright").is_none());
    assert!(harness.query_by_label("test.fog").is_some());

    // Another tab, and it stops asking.
    harness.get_by_label("Inspector").click();
    harness.run_steps(3);
    let asked = device.listed.load(Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(1200));
    harness.run_steps(3);
    assert!(device.listed.load(Ordering::Relaxed) <= asked + 1, "one may have been on its way");
    BRIGHT.reset();
    FOG.reset();
}

#[test]
fn cvars_with_no_device_say_so() {
    let dir = TestDir::new("cvars_none");
    let path = dir.write("slice.moves.ron", SLICE);
    let mut harness = harness(&path);
    harness.run_steps(2);
    harness.get_by_label("Cvars").click();
    harness.run_steps(3);
    assert!(harness.query_by_label("test.bright").is_none());
    assert_eq!(
        harness.get_all_by_label("Find").count(),
        1,
        "the browser's own: there's nothing to find here"
    );
}

// The zone and sequencer panes (M3 E5), with no GPU: the viewport's half is `tests/viewport_stage.rs`.

const PROVING_GROUND: &str = include_str!("../../../content/zones/proving_ground/proving_ground.zone.ron");
const SQUARE_LOOK: &str = include_str!("../../../content/sequences/square_look.timeline.ron");

/// A zone opens its pane, which lists its placements where the file has them, and a row selects one.
#[test]
fn the_zone_pane_lists_placements_and_a_row_selects_one() {
    let dir = TestDir::new("zone");
    let path = dir.write("z/proving_ground.zone.ron", PROVING_GROUND);
    let mut harness = harness(&path);
    harness.run_steps(2);
    assert_eq!(harness.state().selected_placement(), None);
    let rows = harness.query_all(By::new().label_contains("(9.00, 0.00, 10.00)")).count();
    assert_eq!(rows, 1, "the cart, where the file has it");
    harness.get(By::new().label_contains("(9.00, 0.00, 10.00)")).click();
    harness.run_steps(2);
    assert_eq!(harness.state().selected_placement(), Some(2));
    assert_eq!(text_of(&harness), PROVING_GROUND, "selecting edits nothing");
    assert!(harness.query(By::new().label_contains("(backdrop)")).is_some(), "the ground says what it is");
}

/// M6 T11: the zone pane's Refusals toggle (its Draw menu) marks a spawner, the checkpoint and a patrol point dragged off the
/// stand-in cook's navmesh, after the one cook their save makes, each listed under the bar with where it stands and
/// what the cook said, and in the problems pane; the toggle turned off marks nothing; dragged back and saved, the
/// next cook clears them.
#[test]
fn the_cooks_refusals_are_marked_where_they_stand_until_moved_back() {
    let dir = TestDir::new("refusals");
    let path = dir.write("z/refusals.zone.ron", refusing_cook::ZONE);
    let mut harness = harness(&path);
    harness.state_mut().cook_with(Box::new(refusing_cook::RefusingCook { zone: path.clone() }));
    harness.run_steps(2);
    let toggle = |harness: &mut Harness<'static, Editor>| {
        if harness.query(By::new().label("Refusals")).is_none() {
            harness.get(By::new().label("Draw")).click();
            harness.run_steps(2);
        }
        harness.get(By::new().label("Refusals")).click();
        harness.run_steps(2);
    };
    toggle(&mut harness);
    assert!(harness.state().overlays_shown().refusals, "the toggle ran its command");
    let drag = |harness: &mut Harness<'static, Editor>, off: bool| {
        let script = format!("(version: 1, commands: [{}, Save])", refusing_cook::drags(off));
        let script = sapphire_editor::commands::Script::parse(&script).expect("a script");
        harness.state_mut().run_script(&script).expect("it runs");
        harness.state_mut().finish_cooks();
        harness.run_steps(2);
    };
    drag(&mut harness, true);
    assert!(harness.query(By::new().label_contains("Refused: 3")).is_some());
    for (field, at) in refusing_cook::REFUSED.iter().zip([
        "(20.00, 0.00, 4.00)",
        "(20.00, 0.00, -4.00)",
        "(20.00, 0.00, 4.00)",
    ]) {
        let row = format!("{field}  {at}");
        assert!(harness.query(By::new().label_contains(&row)).is_some(), "{row}");
    }
    assert_eq!(harness.state().cook_stats().map(|stats| stats.cooks), Some(1), "the one cook the save made");
    let labels: Vec<String> = (harness.state_mut().zone_overlay().expect("a zone").refused.iter())
        .map(|mark| mark.label.clone())
        .collect();
    assert_eq!(labels, refusing_cook::LABELS, "what the viewport is handed, each labelled");
    let rows: Vec<String> = harness
        .state()
        .content_problems()
        .iter()
        .filter_map(|problem| problem.at.field().map(str::to_owned))
        .collect();
    assert_eq!(rows, refusing_cook::REFUSED);

    // Properties names its list entries by key, even though the cook numbered them.
    for (field, name) in [("spawners[1]", "lost"), ("checkpoints[0]", "gate")] {
        harness
            .state_mut()
            .run(Command::SelectField(sapphire_editor::commands::Picked {
                document: path.clone(),
                path: field.to_owned(),
            }))
            .expect("select refused field");
        harness.run_steps(4);
        assert!(harness.query_by_label(&format!("{name} (refused)")).is_some(), "{field}");
    }

    toggle(&mut harness);
    assert!(harness.state_mut().zone_overlay().expect("a zone").refused.is_empty(), "off: nothing marked");
    assert!(harness.query(By::new().label_contains("Refused: ")).is_none());
    toggle(&mut harness);

    drag(&mut harness, false);
    assert!(harness.query_by_label("gate (refused)").is_none());
    assert!(harness.query(By::new().label_contains("Refused: 0")).is_some(), "the next cook clears them");
    assert!(harness.state_mut().zone_overlay().expect("a zone").refused.is_empty());
    assert_eq!(fs::read_to_string(&path).expect("saved"), refusing_cook::ZONE);
}

/// M6 T11: past three refusals, the zone pane lists the first three under its bar and says how many more the
/// problems pane has, so the zone's own list stays in view.
#[test]
fn past_three_refusals_the_pane_says_how_many_more() {
    let dir = TestDir::new("refusals_more");
    let path = dir.write("z/refusals.zone.ron", refusing_cook::ZONE);
    let mut harness = harness(&path);
    harness.state_mut().cook_with(Box::new(refusing_cook::RefusingCook { zone: path.clone() }));
    harness.run_steps(2);
    let west = r#"SetProperty(path: "spawners[\"west\"].position[0]", value: "20.0")"#;
    let script =
        format!("(version: 1, commands: [ShowRefusals(true), {west}, {}, Save])", refusing_cook::drags(true));
    let script = sapphire_editor::commands::Script::parse(&script).expect("a script");
    harness.state_mut().run_script(&script).expect("it runs");
    harness.state_mut().finish_cooks();
    harness.run_steps(2);
    assert!(harness.query(By::new().label_contains("Refused: 4")).is_some());
    for field in ["spawners[0]  (", "spawners[1]  (", "checkpoints[0]  ("] {
        assert!(harness.query(By::new().label_contains(field)).is_some(), "{field} listed");
    }
    assert!(harness.query(By::new().label_contains("splines[0].points[1]  (")).is_none(), "the fourth isn't");
    assert!(harness.query(By::new().label_contains("and 1 more: see Problems")).is_some());
    assert_eq!(harness.state().content_problems().len(), 4, "the problems pane has every one");
}

/// A zone of `count` instances in a row and a spawner (M6 T9a).
fn crowded_zone(count: usize) -> String {
    let instances: Vec<String> = (0..count)
        .map(|at| format!(r#"(id: "instance-{at}", mesh: "f6dcae8b-5937-4299-ba5e-e2f026fc2762", at: ({at}.0, 0.0, 0.0))"#))
        .collect();
    format!(
        r#"(type: "sapphire::zone::ZoneDocument", version: 3, data: (grid: (cell_size: 16.0), instances: [{}], spawners: [(name: "guard", position: (0.0, 0.0, 8.0), spawns: "warrior")]))"#,
        instances.join(", ")
    )
}

/// The pane lists every object by kind under its count, but builds only the rows that show: of three thousand
/// instances, a screen's worth. A row of another kind than a placement selects it by its keyed path.
#[test]
fn the_zone_pane_builds_only_the_rows_that_show() {
    let dir = TestDir::new("crowded_zone");
    let path = dir.write("z/crowded.zone.ron", &crowded_zone(3000));
    let mut harness = harness(&path);
    harness.run_steps(2);
    let _ = harness.get(By::new().label_contains("Instances  3000"));
    let built = harness.query_all(By::new().label_contains("  instance-")).count();
    assert!((1..100).contains(&built), "{built} rows built of 3000");
    assert!(harness.query(By::new().label_contains("  instance-2999  ")).is_none(), "the last isn't built");
    harness.get(By::new().label_contains("1  instance-1  (1.00, 0.00, 0.00)")).click();
    harness.run_steps(2);
    let selected: Vec<String> =
        harness.state().selection().iter().map(|object| object.path.to_string()).collect();
    assert_eq!(selected, [r#"instances["instance-1"]"#]);
    assert_eq!(harness.state().selected_placement(), None, "an instance takes no gizmo");
}

const YARD_COLLIDERS: &str = r#"(
    type: "sapphire::colliders::ColliderDocument",
    version: 1,
    data: (
        colliders: [
            (name: "ground", shape: Box(half_extents: (24.0, 0.5, 24.0)), position: (0.0, -0.5, 0.0)),
            // The posts.
            (name: "post_a", shape: Box(half_extents: (0.5, 2.0, 0.5)), position: (-6.0, 2.0, -6.0)),
            (name: "post_b", shape: Box(half_extents: (0.5, 2.0, 0.5)), position: (6.35, 2.0, -6.0)),
        ],
    ),
)
"#;
const YARD_COLLIDERS_META: &str = r#"(
    type: "sapphire::assets::AssetMeta",
    version: 1,
    data: (
        id: "0aec06e8-ef8a-4f60-8dce-1e159cc277fa",
        importer: Colliders(()),
    ),
)
"#;
const YARD: &str = r#"(
    type: "sapphire::zone::ZoneDocument",
    version: 1,
    data: (
        grid: (cell_size: 16.0),
        placements: [
            (prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f", at: (-6.0, 0.0, -6.0), colliders: ["post_a"]),
            (prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f", at: (6.35, 0.0, -6.0), colliders: ["post_b"]),
            (prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f", at: (0.0, 0.0, 3.0)),
        ],
        colliders: Some("0aec06e8-ef8a-4f60-8dce-1e159cc277fa"),
    ),
)
"#;

/// The text of the document open at `path`.
fn open_text(harness: &mut Harness<'static, Editor>, path: &Path) -> Option<String> {
    let documents = harness.state_mut().documents_mut();
    let id = documents.ids().find(|id| documents.path(*id) == Some(path))?;
    documents.any(id).map(|document| document.text().to_owned())
}

/// Three placements, one by a click and two by Cmd-clicks, take one edit of a field they share, and their colliders
/// go with the two that name some: one undo takes back both documents.
#[test]
fn three_placements_selected_take_one_edit_and_one_undo() {
    let dir = TestDir::new("three_placements");
    let path = dir.write("y/yard.zone.ron", YARD);
    let colliders = dir.write("y/yard.colliders.ron", YARD_COLLIDERS);
    dir.write("y/yard.colliders.ron.meta", YARD_COLLIDERS_META);
    let mut harness = harness(&path);
    harness.run_steps(2);
    harness.get(By::new().label_contains("(-6.00, 0.00, -6.00)")).click();
    harness.run_steps(2);
    for row in ["(6.35, 0.00, -6.00)", "(0.00, 0.00, 3.00)"] {
        harness.get(By::new().label_contains(row)).click_modifiers(Modifiers::COMMAND);
        harness.run_steps(2);
    }
    assert_eq!(harness.state().selected_placements(), [0, 1, 2]);
    assert_eq!(harness.state().selected_placement(), Some(2), "the gizmo's on the last");

    harness.get_by_label("Properties").click();
    harness.run_steps(3);
    let _ = harness.get(By::new().label_contains("3 selected, in 1 document"));
    beside(&harness, "at[1]", Role::TextInput).click();
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(1);
    beside(&harness, "at[1]", Role::TextInput).type_text("1.0");
    harness.run_steps(2);
    harness.key_press(Key::Enter);
    harness.run_steps(3);
    let raised = text_of(&harness);
    for at in ["(-6.0, 1.0, -6.0)", "(6.35, 1.0, -6.0)", "(0.0, 1.0, 3.0)"] {
        assert!(raised.contains(at), "{at} in {raised}");
    }
    let moved = open_text(&mut harness, &colliders).expect("the colliders opened with the move");
    assert!(moved.contains("position: (-6.0, 3.0, -6.0)"), "{moved}");
    assert!(moved.contains("position: (6.35, 3.0, -6.0)"), "{moved}");
    assert!(moved.contains("// The posts."), "its comments stay");

    undo(&mut harness);
    assert_eq!(text_of(&harness), YARD, "one undo for the three");
    assert_eq!(open_text(&mut harness, &colliders).as_deref(), Some(YARD_COLLIDERS), "and their colliders");
}

#[test]
fn clicking_another_placement_commits_shared_typing_before_selecting_it() {
    let dir = TestDir::new("shared_click");
    let path = dir.write("y/yard.zone.ron", YARD);
    let colliders = dir.write("y/yard.colliders.ron", YARD_COLLIDERS);
    dir.write("y/yard.colliders.ron.meta", YARD_COLLIDERS_META);
    let mut h = harness(&path);
    h.state_mut().record_to(dir.0.join("click.ron"));
    h.run_steps(2);
    h.get(By::new().label_contains("(-6.00, 0.00, -6.00)")).click();
    h.run_steps(2);
    h.get(By::new().label_contains("(6.35, 0.00, -6.00)")).click_modifiers(Modifiers::COMMAND);
    h.run_steps(2);
    h.get_by_label("Properties").click();
    h.run_steps(3);
    for value in ["bad", "9.0"] {
        beside(&h, "at[1]", Role::TextInput).click();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.run_steps(1);
        beside(&h, "at[1]", Role::TextInput).type_text(value);
        h.run_steps(2);
        h.get(By::new().label_contains("(0.00, 0.00, 3.00)")).click();
        h.run_steps(3);
        if value == "bad" {
            assert_eq!(h.state().selected_placements(), [0, 1]);
            assert_eq!(text_of(&h), YARD);
        }
    }
    assert_eq!(h.state().selected_placements(), [2]);
    let raised = text_of(&h);
    assert!(raised.contains("(-6.0, 9.0, -6.0)") && raised.contains("(6.35, 9.0, -6.0)"));
    assert!(raised.contains("(0.0, 0.0, 3.0)"));
    // Start with the same roots. The fixture's collider ID also exists in the repository content.
    let mut replay = Editor::new(Options { file: Some(path.clone()), ..Options::default() });
    replay.run_script(h.state().recorded().expect("the clicks")).expect("a replay");
    assert_eq!(replay.current().expect("yard").text(), raised);
    assert_eq!(replay.selected_placements(), [2]);
    undo(&mut h);
    assert_eq!(text_of(&h), YARD);
    assert_eq!(open_text(&mut h, &colliders).as_deref(), Some(YARD_COLLIDERS));
}

/// Typing in a field the selected objects share goes to their document as it begins, as typing in any field does: gone
/// to only as the value went in, it was in the middle of a command given to the document that was shown.
#[test]
fn typing_in_a_shared_field_goes_to_its_document() {
    let dir = TestDir::new("shared_typed_elsewhere");
    let path = dir.write("yard.zone.ron", YARD);
    dir.write("yard.colliders.ron", YARD_COLLIDERS);
    dir.write("yard.colliders.ron.meta", YARD_COLLIDERS_META);
    let cue = dir.write("hit_heavy.cue.ron", CUE);
    let mut h = harness(&path);
    let pick = |index: usize| sapphire_editor::commands::Picked {
        document: path.clone(),
        path: format!("placements[{index}]"),
    };
    h.state_mut().run(Command::SelectObjects(vec![pick(0), pick(1)])).expect("two posts");
    h.state_mut().run(Command::Open(cue)).expect("a cue");
    h.state_mut().run(Command::OpenPane(Pane::Properties)).expect("the pane");
    h.run_steps(3);
    beside(&h, "at[1]", Role::TextInput).click();
    h.run_steps(2);
    assert_eq!(h.state().current().expect("a document").file_name(), "hit_heavy.cue.ron");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    for typed in ["9", ".0"] {
        beside(&h, "at[1]", Role::TextInput).type_text(typed);
        h.run_steps(2);
        assert_eq!(h.state().current().expect("a document").file_name(), "yard.zone.ron");
    }
    assert_eq!(text_of(&h), YARD, "not in yet");
    h.key_press(Key::Enter);
    h.run_steps(3);
    let raised = text_of(&h);
    assert!(raised.contains("(-6.0, 9.0, -6.0)") && raised.contains("(6.35, 9.0, -6.0)"), "{raised}");
    undo(&mut h);
    assert_eq!(text_of(&h), YARD);
}

const EVERY_KIND: &str = include_str!("zones/every_kind.zone.ron");

/// What a document's undo and redo hold, in bytes and steps, by its path.
fn history_of(harness: &Harness<'static, Editor>, path: &Path) -> (usize, usize) {
    let documents = harness.state().documents();
    let id = documents.ids().find(|id| documents.path(*id) == Some(path)).expect("open");
    documents.any(id).expect("a document").history()
}

/// The timeline's keys are its own only while its document is current or the timeline was pressed last (Z3's fix):
/// with a zone current and an entry still selected on the timeline, they leave the moves alone, the zone stays
/// current and nothing takes a step; Delete takes out the zone's selection; and a press on the timeline gives its keys
/// back.
#[test]
fn the_timelines_keys_leave_its_moves_alone_while_a_zone_is_current() {
    let dir = TestDir::new("keys_zone");
    let moves = dir.write("player.moves.ron", PLAYER);
    let zone = dir.write("z/every_kind.zone.ron", EVERY_KIND);
    let mut harness = harness(&moves);
    harness.run_steps(3);
    harness.get_by_label("hit volumes light_1_hit 7..11").click();
    harness.run_steps(3);
    assert!(harness.state().selected_entry().is_some(), "an entry selected on the timeline");
    harness.state_mut().run(Command::Open(zone.clone())).expect("the zone opens");
    harness.run_steps(2);
    harness.state_mut().set_tick(5);
    for (modifiers, key) in [
        (Modifiers::NONE, Key::Delete),
        (Modifiers::NONE, Key::Backspace),
        (Modifiers::NONE, Key::OpenBracket),
        (Modifiers::NONE, Key::CloseBracket),
        (Modifiers::ALT, Key::ArrowRight),
        (Modifiers::NONE, Key::ArrowRight),
        (Modifiers::NONE, Key::End),
        (Modifiers::NONE, Key::Space),
    ] {
        harness.key_press_modifiers(modifiers, key);
        harness.run_steps(2);
        assert_eq!(name_of(&harness), "every_kind.zone.ron", "{key:?}: the zone stays current");
        // The playhead's keys show a key reached the timeline with no cook to play the moves.
        assert_eq!(harness.state().tick(), 5, "{key:?}: the moves' playhead stays");
    }
    assert_eq!(open_text(&mut harness, &moves).as_deref(), Some(PLAYER), "the moves untouched");
    assert_eq!(history_of(&harness, &moves), (0, 0), "no step of the moves");
    assert_eq!(history_of(&harness, &zone), (0, 0), "nor of the zone, with nothing selected in it");

    harness.state_mut().run(Command::SelectPlacement(Some("post".to_owned()))).expect("the post selected");
    harness.run_steps(2);
    harness.key_press(Key::Delete);
    harness.run_steps(2);
    assert_eq!(name_of(&harness), "every_kind.zone.ron");
    assert!(!text_of(&harness).contains(r#"id: "post""#), "the post taken out: {}", text_of(&harness));
    assert!(harness.state().selection().is_empty(), "and let go of");
    assert_eq!(history_of(&harness, &zone).1, 1, "one step of the zone");
    assert_eq!(open_text(&mut harness, &moves).as_deref(), Some(PLAYER), "the moves still untouched");
    assert_eq!(history_of(&harness, &moves), (0, 0));

    harness.get_by_label("hit volumes light_1_hit 7..11").click();
    harness.run_steps(3);
    harness.key_press(Key::Delete);
    harness.run_steps(3);
    assert_eq!(name_of(&harness), "player.moves.ron", "a press on the timeline gives it its keys");
    let deleted = MoveSetDocument::parse(&text_of(&harness)).expect("reads").moves[0].hitboxes.len();
    let before = MoveSetDocument::parse(PLAYER).expect("reads").moves[0].hitboxes.len();
    assert_eq!(deleted + 1, before, "the entry deleted");
}

/// A press in the Moves list, a pane of the moves as the timeline is, gives the timeline its keys with a zone current
/// (the line review of Z3's fix): the arrow steps the playhead.
#[test]
fn space_after_a_press_on_the_moves_list_with_a_zone_current() {
    let dir = TestDir::new("moves_list");
    let moves = dir.write("player.moves.ron", PLAYER);
    let zone = dir.write("z/every_kind.zone.ron", EVERY_KIND);
    let mut harness = harness(&moves);
    harness.run_steps(3);
    harness.state_mut().run(Command::Open(zone.clone())).expect("the zone opens");
    harness.run_steps(2);
    harness.state_mut().run(Command::OpenPane(Pane::Moves)).expect("the moves list in front");
    harness.run_steps(2);
    let name = MoveSetDocument::parse(PLAYER).expect("reads").moves[1].name.clone();
    harness.get_by_label_contains(&format!("{name}  (")).click();
    harness.run_steps(2);
    assert_eq!(harness.state().tick(), 0, "a move picked starts at 0");
    harness.key_press(Key::ArrowRight);
    harness.run_steps(2);
    assert_eq!(harness.state().tick(), 1, "the arrow after a press on the Moves list steps the playhead");
    assert_eq!(name_of(&harness), "every_kind.zone.ron", "a step of the playhead goes to no document");
}

/// A timeline opens the sequencer, whose playhead Play moves a frame of a game's at a time on the pass's clock,
/// stopping at the end, and a press on the tracks puts where it was pressed.
#[test]
fn the_sequencer_plays_and_scrubs_its_playhead() {
    let dir = TestDir::new("sequencer");
    let path = dir.write("s/square_look.timeline.ron", SQUARE_LOOK);
    let mut harness = harness(&path);
    harness.run_steps(2);
    assert_eq!(harness.state().playhead(), Some(0));
    let _ = harness.get(By::new().label_contains("frame 0 of 240"));

    harness.get_by_label("Play").click();
    harness.run_steps(3);
    let playhead = harness.state().playhead().expect("a timeline");
    assert!((60..=120).contains(&playhead), "half a second a step: {playhead}");
    harness.run_steps(12);
    assert_eq!(harness.state().playhead(), Some(240), "it stops at the end");
    let _ = harness.get_by_label("Play");

    let tracks = harness.get_by_label("Tracks").rect();
    harness.state_mut().scrub_to(0);
    harness.run_steps(1);
    let names = 120.0;
    let middle = egui::pos2(tracks.min.x + names + (tracks.width() - names) * 0.5, tracks.center().y);
    harness.drag_at(middle);
    harness.run_steps(1);
    harness.drop_at(middle);
    harness.run_steps(1);
    assert_eq!(harness.state().playhead(), Some(120), "the middle of four seconds");
    assert_eq!(text_of(&harness), SQUARE_LOOK, "scrubbing edits nothing");
}

#[test]
fn timeline_playback_pauses_when_the_current_document_changes() {
    let dir = TestDir::new("pause_timeline");
    let first = dir.write("s/first.timeline.ron", SQUARE_LOOK);
    let second = dir.write("s/second.timeline.ron", SQUARE_LOOK);
    let cue = dir.write("s/other.cue.ron", CUE);
    let mut harness = harness(&first);
    harness.run_steps(2);
    harness.state_mut().run(Command::PlayTimeline).expect("play first");
    harness.run_steps(2);
    assert!(harness.state().playhead().expect("first") > 0);
    harness.state_mut().run(Command::Open(second.clone())).expect("switch");
    harness.run_steps(3);
    assert_eq!(harness.state().playhead(), Some(0));
    harness.state_mut().run(Command::PlayTimeline).expect("play second");
    harness.run_steps(2);
    let paused = harness.state().playhead().expect("second");
    assert!(paused > 0);
    harness.state_mut().run(Command::Open(cue)).expect("leave the timeline");
    harness.state_mut().run(Command::Open(second)).expect("back before the next pass");
    harness.run_steps(3);
    assert_eq!(harness.state().playhead(), Some(paused));
    harness.state_mut().run(Command::Open(first)).expect("first");
    harness.state_mut().run(Command::PlayTimeline).expect("play");
    harness.state_mut().run(Command::Close).expect("close first");
    harness.run_steps(3);
    assert_eq!(harness.state().playhead(), Some(paused));
}

/// The square's look in the sequencer, and where on its tracks a time of a lane is: the lanes are the camera's,
/// its focus, exposure's and the vignette's, then the holds', the cues' and the subtitles'.
fn on_the_square_look(dir: &TestDir) -> (Harness<'static, Editor>, impl Fn(usize, f32) -> egui::Pos2) {
    let path = dir.write("s/square_look.timeline.ron", SQUARE_LOOK);
    let mut harness = harness(&path);
    harness.run_steps(2);
    let tracks = harness.get_by_label("Tracks").rect();
    let names = 120.0;
    let at = move |row: usize, seconds: f32| {
        egui::pos2(
            tracks.min.x + names + (tracks.width() - names) * seconds / 4.0,
            tracks.min.y + 18.0 * (row as f32 + 0.5),
        )
    };
    (harness, at)
}

/// M6 T16a: a key dragged on the sequencer moves to whole frames, writing its time alone, as one step of undo.
#[test]
fn a_key_dragged_in_the_sequencer_writes_its_time_alone() {
    let dir = TestDir::new("sequencer_drag");
    let (mut harness, at) = on_the_square_look(&dir);
    let (from, to) = (at(2, 1.0), at(2, 1.5));
    harness.hover_at(from);
    harness.run_steps(2);
    harness.drag_at(from);
    harness.step();
    for part in 1..=4 {
        harness.hover_at(from.lerp(to, part as f32 / 4.0));
        harness.step();
    }
    harness.drop_at(to);
    harness.run_steps(3);
    let moved = SQUARE_LOOK.replacen("(at: 1.0, value: -0.35)", "(at: 1.5, value: -0.35)", 1);
    assert_eq!(text_of(&harness), moved, "the exposure's second key, at frame 90");
    assert_eq!(harness.state().playhead(), Some(0), "a drag of a key doesn't scrub");
    undo(&mut harness);
    assert_eq!(text_of(&harness), SQUARE_LOOK, "one undo for the drag");
}

/// M6 T16a: a press on a lane's name picks it, Add key adds the value it holds at the playhead, selected, and
/// Remove key takes it away again.
#[test]
fn a_key_is_added_at_the_playhead_and_removed() {
    let dir = TestDir::new("sequencer_add");
    let (mut harness, at) = on_the_square_look(&dir);
    harness.state_mut().scrub_to(150);
    let name = egui::pos2(at(2, 0.0).x - 60.0, at(2, 0.0).y);
    harness.drag_at(name);
    harness.step();
    harness.drop_at(name);
    harness.run_steps(2);
    harness.get_by_label("Add key").click();
    harness.run_steps(2);
    let added = SQUARE_LOOK.replacen(
        "(at: 1.0, value: -0.35), ",
        "(at: 1.0, value: -0.35), (at: 2.5, value: -0.35, ease: Linear), ",
        1,
    );
    assert_eq!(text_of(&harness), added, "the exposure it holds at 2.5 s");
    harness.get_by_label("Remove key").click();
    harness.run_steps(2);
    assert_eq!(text_of(&harness), SQUARE_LOOK, "and gone again");
}

const FACE_LANE: &str = include_str!("../../../crates/sapphire_timeline/test_content/face_lane.timeline.ron");

/// The face lane's test timeline in the sequencer, and where on its tracks a time of a lane is: the hero's places,
/// plays, faces, face curves, `happy`, `blinkLeft`, face clips and looks, then the holds', the cues' and the subtitles'.
fn on_the_face_lane(dir: &TestDir) -> (Harness<'static, Editor>, impl Fn(usize, f32) -> egui::Pos2) {
    let path = dir.write("s/face_lane.timeline.ron", FACE_LANE);
    let mut harness = harness(&path);
    harness.run_steps(2);
    let tracks = harness.get_by_label("Tracks").rect();
    let names = 120.0;
    let at = move |row: usize, seconds: f32| {
        egui::pos2(
            tracks.min.x + names + (tracks.width() - names) * seconds / 4.0,
            tracks.min.y + 18.0 * (row as f32 + 0.5),
        )
    };
    (harness, at)
}

/// Types `name` in the name field beside the picked lane's `label`, over whatever it held.
fn name_it(harness: &mut Harness<'static, Editor>, label: &str, name: &str) {
    beside(harness, label, Role::TextInput).click();
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(1);
    beside(harness, label, Role::TextInput).type_text(name);
    harness.run_steps(2);
}

/// A press on the name of the lane whose row is at `row`.
fn pick_lane(harness: &mut Harness<'static, Editor>, row: egui::Pos2) {
    let name = egui::pos2(row.x - 60.0, row.y);
    harness.drag_at(name);
    harness.step();
    harness.drop_at(name);
    harness.run_steps(2);
}

/// The smile's curve with a key at 2.0 s between its two of 0.8, holding 0.8, at `at` and arrived at by `ease`.
fn smile_keyed(at: &str, ease: &str) -> String {
    FACE_LANE.replacen(
        "(at: 1.0, value: 0.8, ease: Smooth), ",
        &format!("(at: 1.0, value: 0.8, ease: Smooth), (at: {at}, value: 0.8, ease: {ease}), "),
        1,
    )
}

/// M6 A23: a face curve's key added at the playhead holds the curve's weight, dragged writes its time alone, and its
/// ease picked beside Remove key writes its ease alone, each one step of undo.
#[test]
fn a_face_curve_key_is_added_dragged_and_eased() {
    let dir = TestDir::new("face_curve");
    let (mut harness, at) = on_the_face_lane(&dir);
    harness.state_mut().scrub_to(120);
    pick_lane(&mut harness, at(4, 0.0));
    harness.get_by_label("Add key").click();
    harness.run_steps(2);
    assert_eq!(text_of(&harness), smile_keyed("2.0", "Linear"), "the 0.8 the smile holds at 2 s");

    let (from, to) = (at(4, 2.0), at(4, 2.5));
    harness.hover_at(from);
    harness.run_steps(2);
    harness.drag_at(from);
    harness.step();
    for part in 1..=4 {
        harness.hover_at(from.lerp(to, part as f32 / 4.0));
        harness.step();
    }
    harness.drop_at(to);
    harness.run_steps(3);
    assert_eq!(text_of(&harness), smile_keyed("2.5", "Linear"), "dragged to frame 150");

    harness.get_by_value("Linear").click();
    harness.run_steps(2);
    harness.get_by_label("Smooth").click();
    harness.run_steps(2);
    assert_eq!(text_of(&harness), smile_keyed("2.5", "Smooth"), "its ease alone");

    undo(&mut harness);
    assert_eq!(text_of(&harness), smile_keyed("2.5", "Linear"), "one undo for the ease");
    undo(&mut harness);
    assert_eq!(text_of(&harness), smile_keyed("2.0", "Linear"), "one for the drag");
    undo(&mut harness);
    assert_eq!(text_of(&harness), FACE_LANE, "and one for the key");
}

/// M6 A23: a preset typed on the face curves' lane starts its curve at the playhead at full weight, two keys a span
/// apart, and a face clip's name on the face clips' lane places its span there, up to the next one's start; each
/// one step of undo.
#[test]
fn a_face_curve_is_started_and_a_face_clip_placed() {
    let dir = TestDir::new("face_clip");
    let (mut harness, at) = on_the_face_lane(&dir);
    harness.state_mut().scrub_to(30);
    pick_lane(&mut harness, at(3, 0.0));
    name_it(&mut harness, "hero: face curves", "sad");
    harness.get_by_label("Add key").click();
    harness.run_steps(2);
    let sad = FACE_LANE.replacen(
        "keys: [(at: 2.0, value: 0.0), (at: 2.25, value: 1.0), (at: 2.5, value: 0.0)]),",
        "keys: [(at: 2.0, value: 0.0), (at: 2.25, value: 1.0), (at: 2.5, value: 0.0)]),\n                    (\n                        expression: \"sad\",\n                        keys: [\n                            (\n                                at: 0.5,\n                                value: 1.0,\n                                ease: Linear,\n                            ),\n                            (\n                                at: 2.5,\n                                value: 1.0,\n                                ease: Linear,\n                            ),\n                        ],\n                    ),",
        1,
    );
    assert_eq!(text_of(&harness), sad, "a curve of two keys, at full weight");
    let selected = harness.state().selected_key().expect("the new curve's first key");
    assert_eq!(selected.index, 0);
    assert_eq!(selected.lane, sapphire_editor::sequence::Lane::Curve("hero".into(), "sad".into()));
    harness.get_by_label("Remove key").click();
    harness.run_steps(2);
    assert!(!text_of(&harness).contains("sad"), "the two-key curve goes");
    undo(&mut harness);
    assert_eq!(text_of(&harness), sad);
    undo(&mut harness);
    assert_eq!(text_of(&harness), FACE_LANE, "one undo");

    pick_lane(&mut harness, at(6, 0.0));
    name_it(&mut harness, "hero: face clips", "smirk");
    harness.get_by_label("Add key").click();
    harness.run_steps(2);
    let placed = FACE_LANE.replacen(
        "face_clips: [(clip: \"wince\"",
        "face_clips: [(clip: \"smirk\", from: 0.5, to: 1.5), (clip: \"wince\"",
        1,
    );
    assert_eq!(text_of(&harness), placed, "up to the wince at 1.5 s");
    undo(&mut harness);
    assert_eq!(text_of(&harness), FACE_LANE, "one undo");
}

/// M6 T16a: an undo or a save with a key still held ends the drag's gesture, and the rest of the drag is one step
/// more, not a step a frame.
#[test]
fn a_drag_held_through_an_undo_or_a_save_keeps_one_step_for_the_rest() {
    let dir = TestDir::new("sequencer_drag_undo");
    let (mut harness, at) = on_the_square_look(&dir);
    let moved = SQUARE_LOOK.replacen("(at: 1.0, value: -0.35)", "(at: 1.5, value: -0.35)", 1);
    let (from, to) = (at(2, 1.0), at(2, 1.5));
    let drag = |harness: &mut Harness<'static, Editor>, between: Command| {
        harness.hover_at(from);
        harness.run_steps(2);
        harness.drag_at(from);
        harness.step();
        for part in 1..=2 {
            harness.hover_at(from.lerp(to, part as f32 / 8.0));
            harness.step();
        }
        harness.state_mut().run(between).expect("it runs");
        for part in 3..=8 {
            harness.hover_at(from.lerp(to, part as f32 / 8.0));
            harness.step();
        }
        harness.drop_at(to);
        harness.run_steps(3);
    };
    drag(&mut harness, Command::Undo);
    assert_eq!(text_of(&harness), moved, "the key where it was let go");
    undo(&mut harness);
    assert_eq!(text_of(&harness), SQUARE_LOOK, "one undo for the drag after the undo");

    drag(&mut harness, Command::Save);
    assert_eq!(text_of(&harness), moved);
    undo(&mut harness);
    let partway = text_of(&harness);
    assert!(partway != moved && partway != SQUARE_LOOK, "back to where it was saved: {partway}");
    undo(&mut harness);
    assert_eq!(text_of(&harness), SQUARE_LOOK, "one undo for the drag up to the save");
}

/// M6 T16a: a key added after Play and Pause is recorded at the frame it went in at, so the recording replays it
/// there, with no passes between to play it.
#[test]
fn a_key_added_after_play_and_pause_is_recorded_at_its_frame() {
    let dir = TestDir::new("sequencer_add_recorded");
    let (mut harness, at) = on_the_square_look(&dir);
    harness.state_mut().record_to(dir.0.join(format!("session{SCRIPT_SUFFIX}")));
    harness.get_by_label("Play").click();
    harness.run_steps(3);
    harness.get_by_label("Pause").click();
    harness.run_steps(2);
    let frame = harness.state().playhead().expect("a timeline");
    assert!(frame > 0, "it played");
    let name = egui::pos2(at(2, 0.0).x - 60.0, at(2, 0.0).y);
    harness.drag_at(name);
    harness.step();
    harness.drop_at(name);
    harness.run_steps(2);
    harness.get_by_label("Add key").click();
    harness.run_steps(2);
    let added = text_of(&harness);
    assert_ne!(added, SQUARE_LOOK, "a key went in");
    let script = harness.state().recorded().expect("recorded").clone();
    assert!(
        script.commands.iter().any(|command| matches!(command, Command::AddKey { at, .. } if *at == frame)),
        "at frame {frame}: {script:?}"
    );
    let mut again = Editor::new(Options::default());
    again.run_script(&script).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(again.current().expect("the timeline").text(), added, "replayed where it landed");
}

/// M6 T16a: a key held while the current document goes to one that isn't a timeline lets go, closing its drag's
/// gesture, so what's done on the other isn't part of it.
#[test]
fn a_key_held_as_its_timeline_goes_ends_its_drag() {
    let dir = TestDir::new("sequencer_drag_away");
    let cue = dir.write("a/hit_heavy.cue.ron", CUE);
    let (mut harness, at) = on_the_square_look(&dir);
    let timeline = dir.0.join("s/square_look.timeline.ron");
    let (from, to) = (at(2, 1.0), at(2, 1.5));
    harness.hover_at(from);
    harness.run_steps(2);
    harness.drag_at(from);
    harness.step();
    harness.hover_at(from.lerp(to, 0.5));
    harness.step();
    assert!(harness.state().current().expect("the timeline").in_gesture(), "the drag under way");
    harness.state_mut().open(&cue);
    harness.run_steps(2);
    harness.state_mut().open(&timeline);
    harness.run_steps(1);
    assert!(!harness.state().current().expect("the timeline").in_gesture(), "its gesture closed as it went");
    harness.drop_at(to);
    harness.run_steps(2);
    undo(&mut harness);
    assert_eq!(text_of(&harness), SQUARE_LOOK, "one undo for what it moved");
}

const CHARACTER_SCREEN: &str = include_str!("../../../content/ui/character.ui.ron");
const CHARACTER_SCREEN_META: &str = include_str!("../../../content/ui/character.ui.ron.meta");
const CHARACTER_MODEL: &str = include_str!("../../../content/ui/character.model.ron");

/// A screen opens its pane, which lists what its model file's paths read, starting at the game's sample model for
/// one of the game's own, and picks the aspect and language the viewport previews it at. None of it edits the
/// document.
#[test]
fn the_screen_pane_lists_its_paths_and_picks_an_aspect() {
    let dir = TestDir::new("screen");
    let path = dir.write("u/character.ui.ron", CHARACTER_SCREEN);
    dir.write("u/character.ui.ron.meta", CHARACTER_SCREEN_META);
    dir.write("u/character.model.ron", CHARACTER_MODEL);
    let mut harness = harness(&path);
    harness.run_steps(2);
    for field in ["attack", "crit", "defense", "detail", "hp", "level", "max_hp", "name"] {
        let _ = harness.get_by_label(field);
    }
    let shown = |harness: &mut Harness<'static, Editor>| {
        let frame = harness.state_mut().viewport_frame();
        frame.screen.map(|screen| (screen.aspect, screen.language.to_owned(), screen.values.to_vec()))
    };
    let (aspect, language, values) = shown(&mut harness).expect("a screen");
    assert_eq!((aspect, language.as_str(), values.len()), (Aspect::Wide, "en", 8));
    assert!(values.contains(&("level".to_owned(), StandIn::Number(12.0))), "the sample's: {values:?}");
    harness.get_by_label("4:3").click();
    harness.get_by_label("ja").click();
    harness.run_steps(2);
    let (aspect, language, _) = shown(&mut harness).expect("a screen");
    assert_eq!((aspect, language.as_str()), (Aspect::Standard, "ja"));
    assert!(harness.state_mut().set_stand_in("hp", StandIn::Number(6240.0)));
    assert!(!harness.state_mut().set_stand_in("no_such_path", StandIn::Bool(true)));
    assert_eq!(text_of(&harness), CHARACTER_SCREEN, "previewing edits nothing");
}

const HUD_MODEL: &str = include_str!("../../../content/ui/hud.model.ron");

/// The pane follows the model file the screen names: an edit naming another lists that one's paths, keeping what
/// was typed for a path both read, and undo brings the first back. A screen that doesn't read yet holds no model
/// until it does.
#[test]
fn the_screen_pane_follows_the_model_its_document_names() {
    let dir = TestDir::new("screen_model");
    let path = dir.write("u/character.ui.ron", "(not a screen yet");
    dir.write("u/character.ui.ron.meta", CHARACTER_SCREEN_META);
    dir.write("u/character.model.ron", CHARACTER_MODEL);
    dir.write("u/hud.model.ron", HUD_MODEL);
    let mut harness = harness(&path);
    harness.run_steps(2);
    assert!(harness.state_mut().viewport_frame().screen.is_none(), "nothing to show yet");
    fs::write(&path, CHARACTER_SCREEN).expect("the screen, saved");
    harness.state_mut().documents_mut().refresh();
    harness.run_steps(2);
    let values = |harness: &mut Harness<'static, Editor>| {
        let frame = harness.state_mut().viewport_frame();
        frame.screen.expect("a screen").values.to_vec()
    };
    let reads = |values: &[(String, StandIn)], path: &str| values.iter().any(|(known, _)| known == path);
    assert!(reads(&values(&mut harness), "crit"), "the character's model, once it reads");
    assert!(harness.state_mut().set_stand_in("level", StandIn::Number(77.0)));

    let id = harness.state().current().expect("open").id();
    let document = harness.state_mut().documents_mut().any_mut(id).expect("open");
    let model = "model".parse().expect("a path");
    document.set_ron("name another model", &model, "Some(\"hud.model.ron\")").expect("an edit");
    harness.run_steps(2);
    let hud = values(&mut harness);
    assert!(reads(&hud, "touch") && !reads(&hud, "crit"), "the hud's: {hud:?}");
    assert!(hud.contains(&("level".to_owned(), StandIn::Number(77.0))), "what was typed: {hud:?}");

    harness.state_mut().undo();
    harness.run_steps(2);
    assert!(reads(&values(&mut harness), "crit"), "undo names the character's again");
    assert_eq!(text_of(&harness), CHARACTER_SCREEN);
}

/// The pane notices its model file changing on disk (M3 Z5c): an outside edit to it reads at the next poll,
/// keeping what was typed, even one that keeps the file's length. A file gone just now keeps the model held; one
/// that doesn't parse holds the preview back until it does again. None of it edits the screen.
#[test]
fn the_screen_pane_reads_its_model_file_again_when_it_changes_on_disk() {
    let dir = TestDir::new("screen_model_disk");
    let path = dir.write("u/character.ui.ron", CHARACTER_SCREEN);
    dir.write("u/character.ui.ron.meta", CHARACTER_SCREEN_META);
    let model = dir.write("u/character.model.ron", CHARACTER_MODEL);
    let mut harness = harness(&path);
    harness.run_steps(2);
    let shown = |harness: &mut Harness<'static, Editor>| {
        let frame = harness.state_mut().viewport_frame();
        frame.screen.map(|screen| screen.values.to_vec())
    };
    let reads = |values: &[(String, StandIn)], path: &str| values.iter().any(|(known, _)| known == path);
    let mut now = 10.0;
    let mut poll = |harness: &mut Harness<'static, Editor>| {
        now += 10.0;
        harness.state_mut().poll(now);
        harness.run_steps(1);
    };
    assert!(reads(&shown(&mut harness).expect("a screen"), "crit"));
    assert!(harness.state_mut().set_stand_in("level", StandIn::Number(77.0)));

    // The same length: only the bytes tell.
    let renamed = CHARACTER_MODEL.replace("\"crit\"", "\"luck\"");
    assert_eq!(renamed.len(), CHARACTER_MODEL.len());
    fs::write(&model, &renamed).expect("an outside edit");
    poll(&mut harness);
    let values = shown(&mut harness).expect("a screen");
    assert!(reads(&values, "luck") && !reads(&values, "crit"), "the edit: {values:?}");
    assert!(values.contains(&("level".to_owned(), StandIn::Number(77.0))), "what was typed: {values:?}");

    fs::remove_file(&model).expect("gone just now");
    poll(&mut harness);
    assert!(reads(&shown(&mut harness).expect("still a screen"), "luck"), "a missing file waits");

    fs::write(&model, "(not a model").expect("a broken edit");
    poll(&mut harness);
    assert!(shown(&mut harness).is_none(), "a model that doesn't parse holds the preview back");

    fs::write(&model, CHARACTER_MODEL).expect("put back");
    poll(&mut harness);
    let values = shown(&mut harness).expect("a screen again");
    assert!(reads(&values, "crit"), "{values:?}");
    assert!(values.contains(&("level".to_owned(), StandIn::Number(77.0))), "typed, all along: {values:?}");
    assert_eq!(text_of(&harness), CHARACTER_SCREEN, "following the model edits nothing");
}

const LOOKDEV_DAY: &str = include_str!("../../../content/lookdev/lookdev_day.ron");
const LOOKDEV_RIGS: &str = include_str!("../../../content/lookdev/lookdev_light_rigs.ron");

/// A day opens the look pane, whose curves hold its keys: one dragged along the day is one step of undo, and the
/// stage takes the key where it's dropped (M6 T15a).
#[test]
fn a_days_key_dragged_on_the_look_pane_is_one_step_of_undo() {
    let dir = TestDir::new("look_drag");
    let path = dir.write("l/town_day.ron", LOOKDEV_DAY);
    let mut harness = harness(&path);
    harness.run_steps(2);
    // The pane scrolls, and its curves can start below the tile's foot.
    harness.get_by_label("Day curves").scroll_to_me();
    harness.run_steps(2);
    let curves = harness.get_by_label("Day curves").rect();
    // The midday key, at 13:00, on the strip of keys along the bottom.
    let key = egui::pos2(curves.left() + curves.width() * 13.0 / 24.0, curves.bottom() - 6.0);
    // An hour on, which is past a click's slop in a pane this narrow.
    let later = key + egui::vec2(curves.width() / 24.0, 0.0);
    harness.hover_at(key);
    harness.run_steps(1);
    harness.drag_at(key);
    harness.run_steps(1);
    harness.hover_at(later);
    harness.run_steps(1);
    harness.drop_at(later);
    harness.run_steps(2);
    let shown = harness.state_mut().viewport_frame().look.expect("the look-dev stage").look.day.clone();
    let moved = shown.keys()[4].time;
    assert!((13.8..14.2).contains(&moved), "an hour later: {moved}");
    assert_ne!(text_of(&harness), LOOKDEV_DAY);
    undo(&mut harness);
    assert_eq!(text_of(&harness), LOOKDEV_DAY, "one step");
}

/// Escape in the middle of a day's key drag takes the drag back (`Cancel`, Z3's fix): the day is its bytes again with
/// no step of undo, and the rest of the drag, held and dropped, neither begins it again nor writes.
#[test]
fn escape_mid_drag_takes_a_days_key_back() {
    let dir = TestDir::new("look_escape");
    let path = dir.write("l/town_day.ron", LOOKDEV_DAY);
    let mut harness = harness(&path);
    harness.run_steps(2);
    harness.get_by_label("Day curves").scroll_to_me();
    harness.run_steps(2);
    let curves = harness.get_by_label("Day curves").rect();
    let key = egui::pos2(curves.left() + curves.width() * 13.0 / 24.0, curves.bottom() - 6.0);
    let later = key + egui::vec2(curves.width() / 24.0, 0.0);
    harness.hover_at(key);
    harness.run_steps(1);
    harness.drag_at(key);
    harness.run_steps(1);
    harness.hover_at(later);
    harness.run_steps(1);
    assert_ne!(text_of(&harness), LOOKDEV_DAY, "the key dragged");
    harness.key_press(Key::Escape);
    harness.run_steps(1);
    assert_eq!(text_of(&harness), LOOKDEV_DAY, "taken back");
    let history = harness.state().current().expect("the day").document().history();
    assert_eq!(history, (0, 0), "no step of undo");
    harness.hover_at(later + egui::vec2(curves.width() / 24.0, 0.0));
    harness.run_steps(2);
    harness.drop_at(later + egui::vec2(curves.width() / 24.0, 0.0));
    harness.run_steps(2);
    assert_eq!(text_of(&harness), LOOKDEV_DAY, "the rest of the drag writes nothing");
    assert_eq!(harness.state().current().expect("the day").document().history(), (0, 0));
    assert!(!harness.state().current().expect("the day").in_gesture(), "and begins nothing");
}

/// A save in the middle of a key's drag ends the drag's gesture under it (M6 Z3b): the rest of the drag is a step of
/// its own, one step however many frames it moves the key on, and the save keeps where the key was when it ran
/// (M6 T15a).
#[test]
fn a_save_mid_drag_leaves_the_rest_of_the_drag_one_step() {
    let dir = TestDir::new("look_drag_save");
    let path = dir.write("l/town_day.ron", LOOKDEV_DAY);
    let mut harness = harness(&path);
    harness.run_steps(2);
    harness.get_by_label("Day curves").scroll_to_me();
    harness.run_steps(2);
    let curves = harness.get_by_label("Day curves").rect();
    let hour = curves.width() / 24.0;
    let key = egui::pos2(curves.left() + curves.width() * 13.0 / 24.0, curves.bottom() - 6.0);
    harness.hover_at(key);
    harness.run_steps(1);
    harness.drag_at(key);
    harness.run_steps(1);
    harness.hover_at(key + egui::vec2(hour, 0.0));
    harness.run_steps(1);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run_steps(2);
    let saved = fs::read_to_string(&path).expect("saved");
    assert_ne!(saved, LOOKDEV_DAY, "saved an hour on");
    // Three frames more of the drag, each moving the key, then the drop.
    for hours in [1.5, 2.0, 2.5] {
        harness.hover_at(key + egui::vec2(hour * hours, 0.0));
        harness.run_steps(1);
    }
    harness.drop_at(key + egui::vec2(hour * 2.5, 0.0));
    harness.run_steps(2);
    let moved =
        harness.state_mut().viewport_frame().look.expect("the look-dev stage").look.day.keys()[4].time;
    assert!((15.3..15.7).contains(&moved), "two and a half hours on: {moved}");
    undo(&mut harness);
    assert_eq!(text_of(&harness), saved, "the rest of the drag is one step");
    undo(&mut harness);
    assert_eq!(text_of(&harness), LOOKDEV_DAY, "and the drag before the save another");
}

const CHARACTER_RAMP: &str = include_str!("../../../content/lookdev/character/character.ramp.ron");
const HERO_SKIN: &str = include_str!("../../../content/combat/hero/hero_skin.material.ron");
/// The skin's daylight ramp in [`CHARACTER_RAMP`]: stops at 0, 0.7 and 1.
const SKIN_DAY: &str = r#"materials["skin"].day[0].stops"#;
/// The skin's daylight stops once "Add a stop" puts one at 0.35, as the widget writes them and its twin in
/// `tests/scripts.rs` sets them.
const SKIN_DAY_ADDED: &str = r##"[(at: 0.0, color: "#c0b8bc", interpolation: None), (at: 0.35, color: "#c4bcbe", interpolation: None), (at: 0.7, color: "#c8c0c0", interpolation: None), (at: 1.0, color: "#d0c6c4", interpolation: None)]"##;

/// The skin's daylight stops in the document as it reads now.
fn skin_day(harness: &Harness<'static, Editor>) -> Vec<sapphire_assets::ramp::ColorStop> {
    let ramp = (sapphire_document::kinds::ramp().parse)(&text_of(harness)).expect("a ramp");
    match &ramp.materials[0].day {
        sapphire_assets::ramp::Ramp::Stops(stops) => stops.stops.clone(),
        sapphire_assets::ramp::Ramp::Image(_) => panic!("the skin's day is stops"),
    }
}

/// A ramp opens with its rows drawn: "Add a stop" on the skin's daylight row puts one halfway into its widest gap,
/// one step of undo (M6 T15b).
#[test]
fn a_ramps_stop_added_on_its_row_is_one_step_of_undo() {
    let dir = TestDir::new("ramp_add");
    let path = dir.write("l/character.ramp.ron", CHARACTER_RAMP);
    let mut harness = harness(&path);
    harness.run_steps(2);
    // The skin's daylight row is the document's first.
    harness.get_all_by_label("Add a stop").next().expect("a row").scroll_to_me();
    harness.run_steps(4);
    harness.get_all_by_label("Add a stop").next().expect("a row").click();
    harness.run_steps(2);
    let stops = skin_day(&harness);
    let places: Vec<f32> = stops.iter().map(|stop| stop.at).collect();
    assert_eq!(places, [0.0, 0.35, 0.7, 1.0], "halfway into the widest gap");
    assert_eq!(stops[1].color, "#c4bcbe".parse().expect("a color"), "the row's colour there");
    assert!(text_of(&harness).contains(SKIN_DAY_ADDED), "the list its twin writes:\n{}", text_of(&harness));
    undo(&mut harness);
    assert_eq!(text_of(&harness), CHARACTER_RAMP, "one step");
}

/// The picked stop removed is one step of undo, and leaves the others as they were (M6 T15b).
#[test]
fn a_ramps_stop_removed_is_one_step_of_undo() {
    let dir = TestDir::new("ramp_remove");
    let path = dir.write("l/character.ramp.ron", CHARACTER_RAMP);
    let mut harness = harness(&path);
    harness.run_steps(2);
    let before = skin_day(&harness);
    let handle = format!("Stop 1 of {SKIN_DAY}");
    harness.get_by_label(&handle).scroll_to_me();
    harness.run_steps(4);
    harness.get_by_label(&handle).click();
    harness.run_steps(2);
    harness.get_by_label("Remove the stop").click();
    harness.run_steps(2);
    assert_eq!(skin_day(&harness), [before[0], before[2]], "the others as they were");
    undo(&mut harness);
    assert_eq!(text_of(&harness), CHARACTER_RAMP, "one step");
}

/// A stop's handle dragged along its row moves the stop alone, held between its neighbours, one step of undo
/// however many frames it moves (M6 T15b).
#[test]
fn a_ramps_stop_dragged_along_its_row_is_one_step_of_undo() {
    let dir = TestDir::new("ramp_drag");
    let path = dir.write("l/character.ramp.ron", CHARACTER_RAMP);
    let mut harness = harness(&path);
    harness.run_steps(2);
    let handle = format!("Stop 1 of {SKIN_DAY}");
    harness.get_by_label(&handle).scroll_to_me();
    harness.run_steps(4);
    let from = harness.get_by_label(&handle).rect().center();
    harness.hover_at(from);
    harness.run_steps(1);
    harness.drag_at(from);
    harness.run_steps(1);
    for step in 1..=4 {
        harness.hover_at(from - egui::vec2(10.0 * step as f32, 0.0));
        harness.run_steps(1);
    }
    harness.drop_at(from - egui::vec2(40.0, 0.0));
    harness.run_steps(2);
    let stops = skin_day(&harness);
    assert!((0.0..0.69).contains(&stops[1].at), "dragged toward the shadow: {}", stops[1].at);
    assert_eq!((stops[0].at, stops[2].at), (0.0, 1.0), "its neighbours stay");
    assert_eq!(stops[1].color, "#c8c0c0".parse().expect("a color"), "only its place moved");
    undo(&mut harness);
    assert_eq!(text_of(&harness), CHARACTER_RAMP, "one step");

    // Escape and explicit Cancel both let go, even while the pointer keeps moving.
    for escape in [true, false] {
        let from = harness.get_by_label(&handle).rect().center();
        harness.hover_at(from);
        harness.run_steps(1);
        harness.drag_at(from);
        harness.run_steps(1);
        harness.hover_at(from - egui::vec2(25.0, 0.0));
        harness.run_steps(2);
        assert_ne!(text_of(&harness), CHARACTER_RAMP);
        if escape {
            harness.key_press(Key::Escape);
        } else {
            harness.state_mut().run(Command::Cancel).expect("cancel");
        }
        harness.run_steps(2);
        assert_eq!(text_of(&harness), CHARACTER_RAMP);
        harness.hover_at(from - egui::vec2(50.0, 0.0));
        harness.run_steps(2);
        harness.drop_at(from - egui::vec2(50.0, 0.0));
        harness.run_steps(2);
        assert_eq!(text_of(&harness), CHARACTER_RAMP);
        assert!(harness.state().current().expect("ramp").undo_label().is_none());
    }
}

/// The picked stop's colour typed as hex is one step of undo, and changes that stop alone (M6 T15b).
#[test]
fn a_ramps_stop_recolored_is_one_step_of_undo() {
    let dir = TestDir::new("ramp_recolor");
    let path = dir.write("l/character.ramp.ron", CHARACTER_RAMP);
    let mut harness = harness(&path);
    harness.run_steps(2);
    let handle = format!("Stop 1 of {SKIN_DAY}");
    harness.get_by_label(&handle).scroll_to_me();
    harness.run_steps(4);
    harness.get_by_label(&handle).click();
    harness.run_steps(2);
    type_hex(&mut harness, &format!("{SKIN_DAY}[1].color as hex"), "#a0b0c0");
    let stops = skin_day(&harness);
    assert_eq!(stops[1].color, "#a0b0c0".parse().expect("a color"));
    assert_eq!(stops[1].at, 0.7, "only its colour changed");
    undo(&mut harness);
    assert_eq!(text_of(&harness), CHARACTER_RAMP, "one step");
}

/// [`CHARACTER_RAMP`] with the skin's daylight stop at 0.7 split into two a thousandth apart, whose handles
/// overlap on the row.
fn near_stops() -> String {
    let near = CHARACTER_RAMP.replacen(
        r##"(at: 0.7, color: "#c8c0c0"),"##,
        r##"(at: 0.4, color: "#c8c0c0"), (at: 0.401, color: "#c8c0c0"),"##,
        1,
    );
    assert_ne!(near, CHARACTER_RAMP, "the skin's stop at 0.7 is in the file");
    near
}

/// Two stops a thousandth apart, whose handles overlap, stack them: each is picked by its own handle and
/// recoloured alone, a step of undo each (M6 T15b).
#[test]
fn near_stops_are_each_picked_and_recolored() {
    let dir = TestDir::new("ramp_near");
    let near = near_stops();
    let path = dir.write("l/character.ramp.ron", &near);
    let mut harness = harness(&path);
    harness.run_steps(2);
    for (index, hex) in [(1, "#a0b0c0"), (2, "#405060")] {
        let handle = format!("Stop {index} of {SKIN_DAY}");
        harness.get_by_label(&handle).scroll_to_me();
        harness.run_steps(4);
        harness.get_by_label(&handle).click();
        harness.run_steps(2);
        type_hex(&mut harness, &format!("{SKIN_DAY}[{index}].color as hex"), hex);
    }
    let stops = skin_day(&harness);
    assert_eq!((stops[1].at, stops[2].at), (0.4, 0.401), "only their colours changed");
    assert_eq!(stops[1].color, "#a0b0c0".parse().expect("a color"), "the first picked by its handle");
    assert_eq!(stops[2].color, "#405060".parse().expect("a color"), "the second by its own");
    undo(&mut harness);
    undo(&mut harness);
    assert_eq!(text_of(&harness), near, "a step each");
}

/// A region's colour in a character's material, typed as sRGB hex beside its numbers, sets its three channels in
/// linear light, one step of undo (M6 T15b).
#[test]
fn a_regions_colour_changed_is_one_step_of_undo() {
    let dir = TestDir::new("region_colour");
    let path = dir.write("l/hero_skin.material.ron", HERO_SKIN);
    let mut harness = harness(&path);
    harness.run_steps(2);
    type_hex(&mut harness, "regions[0].shade_color as hex", "#808080");
    let material = (sapphire_document::kinds::material().parse)(&text_of(&harness)).expect("a material");
    let shade = material.regions[0].shade_color;
    // sRGB 0x80 is 0.21586053 in linear light by the exact curve, exactly what its twin writes.
    assert_eq!(shade, [0.215_860_53; 3]);
    undo(&mut harness);
    assert_eq!(text_of(&harness), HERO_SKIN, "one step");
}

/// A colour being typed as hex is held as any field's text is: Escape takes it back, and a save puts it in first.
#[test]
fn a_colour_typed_as_hex_goes_at_escape_and_into_a_save() {
    let dir = TestDir::new("hex_typed");
    let path = dir.write("l/character.ramp.ron", CHARACTER_RAMP);
    let mut harness = harness(&path);
    harness.run_steps(2);
    let handle = format!("Stop 1 of {SKIN_DAY}");
    harness.get_by_label(&handle).scroll_to_me();
    harness.run_steps(4);
    harness.get_by_label(&handle).click();
    harness.run_steps(2);
    let name = format!("{SKIN_DAY}[1].color as hex");
    type_over_hex(&mut harness, &name, "#a0b0c0");
    harness.key_press(Key::Escape);
    harness.run_steps(2);
    assert_eq!(text_of(&harness), CHARACTER_RAMP, "Escape takes the colour back");
    assert!(!harness.state().is_dirty(), "with nothing left to save");

    type_over_hex(&mut harness, &name, "#a0b0c0");
    assert!(harness.state().is_dirty(), "what's typed counts as an edit");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run_steps(2);
    assert_eq!(skin_day(&harness)[1].color, "#a0b0c0".parse().expect("a color"));
    let saved = fs::read_to_string(&path).expect("the file");
    assert!(saved.contains("#a0b0c0"), "the colour is in the file:\n{saved}");
    assert!(!harness.state().is_dirty(), "and nothing's left to save");

    // One that's no colour stays in its field, as any value that can't go in does, until it's dropped.
    type_over_hex(&mut harness, &name, "#a0b0");
    harness.key_press(Key::Enter);
    harness.run_steps(2);
    assert_eq!(text_of(&harness), saved);
    let _ = harness.get_by_label_contains("nothing else can until");
    harness.key_press(Key::Escape);
    harness.run_steps(2);
    assert!(!harness.state().is_dirty());
}

/// "Add a stop" clicked with a stop's colour still being typed adds to the ramp with that colour: the click lands
/// before the field lets go, and writes the whole list.
#[test]
fn a_stop_added_keeps_the_colour_being_typed() {
    let dir = TestDir::new("hex_then_stop");
    let path = dir.write("l/character.ramp.ron", CHARACTER_RAMP);
    let mut harness = harness(&path);
    harness.run_steps(2);
    let handle = format!("Stop 1 of {SKIN_DAY}");
    harness.get_by_label(&handle).scroll_to_me();
    harness.run_steps(4);
    harness.get_by_label(&handle).click();
    harness.run_steps(2);
    type_over_hex(&mut harness, &format!("{SKIN_DAY}[1].color as hex"), "#a0b0c0");
    harness.get_all_by_label("Add a stop").next().expect("a row").click();
    harness.run_steps(2);
    let stops = skin_day(&harness);
    let places: Vec<f32> = stops.iter().map(|stop| stop.at).collect();
    assert_eq!(places, [0.0, 0.7, 0.85, 1.0], "after the stop picked");
    assert_eq!(stops[1].color, "#a0b0c0".parse().expect("a color"), "the colour typed stays");
    undo(&mut harness);
    let stops = skin_day(&harness);
    assert_eq!((stops.len(), stops[1].color), (3, "#a0b0c0".parse().expect("a color")), "a step of its own");
    undo(&mut harness);
    assert_eq!(text_of(&harness), CHARACTER_RAMP, "and the colour one before it");
}

/// Types `hex` into the colour field called `name` and lets it go with Enter.
fn type_hex(harness: &mut Harness<'static, Editor>, name: &str, hex: &str) {
    type_over_hex(harness, name, hex);
    harness.key_press(Key::Enter);
    harness.run_steps(2);
}

/// Types `hex` over what the colour field called `name` holds, and leaves the keyboard in it.
fn type_over_hex(harness: &mut Harness<'static, Editor>, name: &str, hex: &str) {
    harness.get_by_label(name).scroll_to_me();
    harness.run_steps(4);
    harness.get_by_label(name).click();
    harness.run_steps(1);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(1);
    harness.get_by_label(name).type_text(hex);
    harness.run_steps(1);
}

/// The repository's `content/`.
fn shipped_content() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("the workspace").join("content")
}

/// Every cue under `root`, as this test reads them itself: its path, its row's label (its name, with its folder's
/// when two share one) and its bus; and the buses of the one mix there, depth first.
fn audio_under(root: &Path) -> (Vec<(PathBuf, String, Bus)>, Vec<String>) {
    let mut files = Vec::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).expect("a folder") {
            let path = entry.expect("an entry").path();
            let name = path.file_name().expect("a name").to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            if path.is_dir() {
                folders.push(path);
            } else {
                files.push((path, name));
            }
        }
    }
    let cues: Vec<(PathBuf, String, Bus)> = files
        .iter()
        .filter_map(|(path, name)| {
            let stem = name.strip_suffix(".cue.ron")?;
            let cue = Cue::from_document(&fs::read_to_string(path).expect("a cue")).expect("it reads");
            Some((path.clone(), stem.to_owned(), cue.bus))
        })
        .collect();
    let labelled = cues
        .iter()
        .map(|(path, stem, bus)| {
            let shared = cues.iter().filter(|(_, other, _)| other == stem).count() > 1;
            let folder = path.parent().and_then(Path::file_name).expect("a folder").to_string_lossy();
            let label = if shared { format!("{stem} ({folder})") } else { stem.clone() };
            (path.clone(), label, *bus)
        })
        .collect();
    let mixes: Vec<&PathBuf> =
        files.iter().filter(|(_, name)| name.ends_with(".mix.ron")).map(|(path, _)| path).collect();
    assert_eq!(mixes.len(), 1, "one mix: {mixes:?}");
    let mix = Mix::from_document(&fs::read_to_string(mixes[0]).expect("the mix")).expect("it reads");
    (labelled, depth_first(&mix))
}

/// The mix's buses as its tree lists them, depth first: each with the buses under it before the next.
fn depth_first(mix: &Mix) -> Vec<String> {
    let names: Vec<&str> = mix.buses.iter().map(|bus| bus.name.as_str()).collect();
    let parent = |name: &str| name.rsplit_once('/').map(|(parent, _)| parent.to_owned());
    let mut order = Vec::new();
    let mut pending: Vec<&str> = names.iter().rev().filter(|name| parent(name).is_none()).copied().collect();
    while let Some(name) = pending.pop() {
        order.push(name.to_owned());
        pending.extend(names.iter().rev().filter(|child| parent(child).as_deref() == Some(name)));
    }
    assert_eq!(order.len(), names.len(), "every bus is under a category");
    order
}

/// An editor on no file, looking under `root`, with the audio pane in front.
fn on_audio(root: &Path, cook: &Path) -> Harness<'static, Editor> {
    let mut editor = Editor::new(Options {
        file: None,
        content: Some(cook.to_owned()),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: None,
        game: None,
    });
    editor.documents_mut().set_roots(vec![root.to_owned()]);
    editor.documents_mut().rescan().expect("a look");
    editor.run(Command::OpenPane(Pane::Audio)).expect("the pane");
    let mut harness = Harness::builder()
        .with_size((1400.0, 1400.0))
        .with_accessibility_check(false)
        .with_step_dt(0.5)
        .build_ui_state(|ui, editor: &mut Editor| editor.ui(ui), editor);
    harness.run_steps(3);
    harness
}

/// The audio list's row called `label`: a button under the list's heading, left of the slot.
fn audio_row<'a>(harness: &'a Harness<'static, Editor>, heading: egui::Rect, label: &'a str) -> Node<'a> {
    let mut rows: Vec<Node<'a>> = harness
        .get_all(By::new().role(Role::Button).label(label))
        .filter(|node| {
            let rect = node.rect();
            rect.top() > heading.top()
                && (heading.left() - 2.0..heading.left() + 120.0).contains(&rect.left())
        })
        .collect();
    assert_eq!(rows.len(), 1, "{label}");
    rows.remove(0)
}

/// The row's test: every cue the shipped content has and every bus of its mix are in the list, each cue under its
/// bus, by the documents this test reads itself.
#[test]
fn the_audio_pane_lists_every_shipped_cue_on_its_bus_and_every_bus() {
    let content = shipped_content();
    let (cues, buses) = audio_under(&content);
    assert!(cues.len() >= 10, "the walk found the cues: {cues:?}");
    let dir = TestDir::new("shipped_audio");
    let harness = on_audio(&content, &dir.0.join("no cook here"));
    let heading = harness.get_by_label("The buses of game.mix.ron").rect();
    let tops: Vec<f32> = buses.iter().map(|bus| audio_row(&harness, heading, bus).rect().top()).collect();
    assert!(tops.is_sorted(), "the buses depth first, as the mix's tree has them: {buses:?} at {tops:?}");
    for (path, label, bus) in &cues {
        let top = audio_row(&harness, heading, label).rect().top();
        let at = buses.iter().position(|name| name == bus.mix_name()).expect("a category of the mix");
        let next = tops.iter().copied().filter(|other| *other > tops[at]).fold(f32::INFINITY, f32::min);
        assert!(tops[at] < top && top < next, "{} under {}", path.display(), bus.mix_name());
    }
    let list = harness.state().audio_list();
    assert_eq!(list.cues().len(), cues.len(), "nothing more");
    assert_eq!(list.buses().len(), buses.len());
    assert!(list.cues().iter().all(|cue| cue.problem.is_none()));
}

/// What a slot was given, said as a label and kept, and a command it asks for once.
#[derive(Debug, Default)]
struct ShownSlot {
    shown: Arc<Mutex<Vec<String>>>,
    ask: Arc<Mutex<Option<Command>>>,
}

impl AudioSlot for ShownSlot {
    fn slot_ui(&mut self, ui: &mut egui::Ui, cx: &mut AudioSlotContext<'_>) {
        let said = match cx.picked {
            None => "nothing".to_owned(),
            Some(Picked::Cue(cue)) => format!("cue {} on {:?}", cue.label, cue.bus()),
            Some(Picked::Bus(bus)) => format!("bus {} with {}", bus.name, bus.cues.len()),
        };
        ui.label(format!("slot: {said}"));
        self.shown.lock().expect("not poisoned").push(said);
        if let Some(command) = self.ask.lock().expect("not poisoned").take() {
            cx.ask(command);
        }
    }
}

const MIX: &str = include_str!("../../../content/audio/game.mix.ron");
const MIX_META: &str = include_str!("../../../content/audio/game.mix.ron.meta");

/// A cue whose open is refused (its file gone since the set's last look, so still listed) leaves the bus picked,
/// as a refused pick does.
#[test]
fn a_cue_whose_open_is_refused_keeps_the_bus_pick() {
    let dir = TestDir::new("audio_refused_open");
    let heavy = dir.cue("a/hit_heavy.cue.ron", CUE);
    let gone = dir.cue("a/gone.cue.ron", CUE);
    dir.write("game.mix.ron", MIX);
    dir.write("game.mix.ron.meta", MIX_META);
    let mut harness = on_audio(&dir.0, &dir.0.join("no cook here"));
    harness.state_mut().set_audio_slot(Box::new(ShownSlot::default()));
    harness.run_steps(1);
    let heading = harness.get_by_label("The buses of game.mix.ron").rect();
    audio_row(&harness, heading, "hit_heavy").click();
    harness.run_steps(2);
    audio_row(&harness, heading, "sfx").click();
    harness.run_steps(2);
    let _ = harness.get_by_label("slot: bus sfx with 2");
    // The timer's looks are walked off the frame's thread (M6 T12g) and landed by a later pass: any look landing
    // after the delete below would drop `gone` from the list, so one lands first, and the next is ordered 5 s after
    // it, past this test's steps.
    next_look(&mut harness);

    fs::remove_file(&gone).expect("someone deletes it");
    audio_row(&harness, heading, "gone").click();
    harness.run_steps(2);
    assert_eq!(harness.state().current().expect("still open").path(), heavy, "the open was refused");
    let _ = harness.get_by_label("slot: bus sfx with 2");
}

/// A cue picked opens its document, so Properties shows it, and the slot is given it; a bus picked lasts until
/// another document is current. The list follows a cue's file at the set's next look and an open cue's edits at
/// the next draw, and what the slot asks for runs as a command.
#[test]
fn a_cue_picked_in_the_audio_pane_opens_its_document_and_the_slot_shows_it() {
    let dir = TestDir::new("audio_pick");
    let heavy = dir.cue("a/hit_heavy.cue.ron", CUE);
    let click = dir.cue("a/click.cue.ron", &CUE.replacen("bus: Sfx", "bus: Ui", 1));
    dir.write("game.mix.ron", MIX);
    dir.write("game.mix.ron.meta", MIX_META);
    let mut harness = on_audio(&dir.0, &dir.0.join("no cook here"));
    let slot = ShownSlot::default();
    let (shown, ask) = (Arc::clone(&slot.shown), Arc::clone(&slot.ask));
    harness.state_mut().set_audio_slot(Box::new(slot));
    harness.run_steps(1);
    let _ = harness.get_by_label("slot: nothing");
    let heading = harness.get_by_label("The buses of game.mix.ron").rect();

    audio_row(&harness, heading, "hit_heavy").click();
    harness.run_steps(2);
    assert_eq!(harness.state().current().expect("opened").path(), heavy);
    let _ = harness.get_by_label("slot: cue hit_heavy on Some(Sfx)");

    audio_row(&harness, heading, "sfx").click();
    harness.run_steps(2);
    let _ = harness.get_by_label("slot: bus sfx with 1");

    // Someone moves the other cue onto the effects: the list reads its file again at the set's next look.
    fs::write(&click, CUE).expect("someone's save");
    next_look(&mut harness);
    let _ = harness.get_by_label("slot: bus sfx with 2");

    // What the slot asks for runs after the pane, as a command.
    *ask.lock().expect("not poisoned") = Some(Command::SelectAudio(AudioPick::Bus("ui".into())));
    harness.run_steps(2);
    let _ = harness.get_by_label("slot: bus ui with 0");

    // Another document current lets the bus go, and it doesn't come back with the first.
    harness.state_mut().run(Command::Open(click.clone())).expect("opened");
    harness.state_mut().run(Command::Open(heavy.clone())).expect("back");
    harness.run_steps(1);
    let _ = harness.get_by_label("slot: cue hit_heavy on Some(Sfx)");

    // An open cue's edit is listed, unsaved, on the next draw.
    audio_row(&harness, heading, "click").click();
    harness.run_steps(2);
    assert_eq!(harness.state().current().expect("opened").path(), click);
    let before = harness.state().audio_list().cue(&click).expect("listed").revision;
    harness.state_mut().run(Command::SetProperty { path: "bus".into(), value: "Music".into() }).expect("set");
    harness.run_steps(1);
    let listed = harness.state().audio_list().cue(&click).expect("listed");
    assert_ne!(listed.revision, before);
    let _ = harness.get_by_label("slot: cue click on Some(Music)");
    assert!(harness.state().is_dirty(), "nothing's saved");
    assert!(shown.lock().expect("not poisoned").iter().any(|said| said == "bus sfx with 1"));
}

/// The graph pane's tests' graph: transitions 0 and 2 both from `ground` to `air`, 3 from `land` to itself.
const PAIR: &str = include_str!("graphs/pair.animgraph.ron");

/// An editor on the pair graph, its graph pane looking into the machine `locomotion`.
fn on_pair(dir: &TestDir) -> Harness<'static, Editor> {
    on_graph(dir, PAIR, &["locomotion"])
}

/// An editor on the graph `text`, its graph pane looking into the machines `scope` opens, outermost first.
fn on_graph(dir: &TestDir, text: &str, scope: &[&str]) -> Harness<'static, Editor> {
    let path = dir.write("pair.animgraph.ron", text);
    let mut harness = harness(&path);
    // The graph pane alone in the middle, so the machine is framed at a zoom its ports and text draw at.
    for pane in [Pane::Preview, Pane::Viewport, Pane::Audio, Pane::Timeline, Pane::Sequencer] {
        harness.state_mut().shell_mut().close(pane);
    }
    harness.run_steps(2);
    let scope: Vec<String> = scope.iter().map(|&machine| machine.to_owned()).collect();
    harness.state_mut().run(Command::GraphScope(scope.clone())).expect("the machine opens");
    harness.run_steps(3);
    assert_eq!(
        harness.state().graph_view().and_then(|view| view.machine()),
        scope.last().map(String::as_str)
    );
    harness
}

/// Where transition `place`'s wire passes halfway, on screen.
fn wire_at(harness: &Harness<'static, Editor>, place: u64) -> egui::Pos2 {
    let editor = harness.state();
    let view = editor.graph_view().expect("a view");
    editor.graph_canvas().wire_middle(view, WireKey(place)).expect("the wire is drawn")
}

/// Where the node at `path` has its title, on screen.
fn node_at(harness: &Harness<'static, Editor>, path: &str) -> egui::Pos2 {
    let editor = harness.state();
    let view = editor.graph_view().expect("a view");
    let (_, _, corner) = view.places().find(|(_, at, _)| *at == path).expect("the node is shown");
    editor.graph_canvas().to_screen(corner + egui::vec2(60.0, 12.0))
}

fn wires_selected(harness: &Harness<'static, Editor>) -> Vec<u64> {
    harness.state().graph_canvas().selected_wires().map(|key| key.0).collect()
}

fn press_at(harness: &mut Harness<'static, Editor>, at: egui::Pos2) {
    harness.hover_at(at);
    harness.drag_at(at);
    harness.drop_at(at);
    harness.run_steps(2);
}

#[test]
fn a_double_click_on_a_layer_opens_its_machine_and_the_breadcrumb_leaves_it() {
    let dir = TestDir::new("graph_scope");
    let path = dir.write("pair.animgraph.ron", PAIR);
    // A clock of 50 ms a step, so two clicks a step apart are a double-click.
    let mut harness = on_link(&path, "127.0.0.1:9".parse().expect("an address"), 0.05);
    harness.run_steps(3);
    assert_eq!(
        harness.state().graph_view().expect("the pane shows the graph").machine(),
        None,
        "layers first"
    );
    let layer = node_at(&harness, "layers[\"locomotion\"]");
    for _ in 0..2 {
        harness.hover_at(layer);
        harness.drag_at(layer);
        harness.drop_at(layer);
        harness.run_steps(1);
    }
    harness.run_steps(2);
    assert_eq!(harness.state().graph_view().and_then(|view| view.machine()), Some("locomotion"));
    harness.get_by_label("Layers").click();
    harness.run_steps(2);
    assert_eq!(harness.state().graph_view().and_then(|view| view.machine()), None);
    assert!(!harness.state().is_dirty(), "looking in edits nothing");
}

#[test]
fn parallel_transitions_draw_apart_and_each_is_selected_by_its_own_click() {
    let dir = TestDir::new("graph_parallel");
    let mut harness = on_pair(&dir);
    let (first, second) = (wire_at(&harness, 0), wire_at(&harness, 2));
    let zoom = harness.state().graph_canvas().view().zoom;
    assert!(first.distance(second) / zoom > 20.0, "drawn apart: {first:?} and {second:?} at {zoom}");
    press_at(&mut harness, first);
    assert_eq!(wires_selected(&harness), [0]);
    press_at(&mut harness, second);
    assert_eq!(wires_selected(&harness), [2]);
    let _ = harness.get_by_label("transition 2");
    assert!(!harness.state().is_dirty());
}

#[test]
fn a_self_transition_draws_and_is_selected_by_a_click() {
    let dir = TestDir::new("graph_self");
    let mut harness = on_pair(&dir);
    let land = node_at(&harness, "machines[\"locomotion\"].states[\"land\"]");
    let looped = wire_at(&harness, 3);
    let zoom = harness.state().graph_canvas().view().zoom;
    assert!(
        looped.distance(land) / zoom > 30.0,
        "the loop stands off its node: {looped:?} and {land:?} at {zoom}"
    );
    press_at(&mut harness, looped);
    assert_eq!(wires_selected(&harness), [3]);
}

#[test]
fn a_selected_parallel_transition_is_held_across_an_edit_that_renumbers_the_list() {
    let dir = TestDir::new("graph_held");
    let mut harness = on_pair(&dir);
    // The first of the two ground-to-air transitions, lane 0: found by its ends alone it would be the later.
    let first = wire_at(&harness, 0);
    press_at(&mut harness, first);
    assert_eq!(wires_selected(&harness), [0]);
    // Transition 1 goes: the second ground-to-air transition is now the list's second.
    harness
        .state_mut()
        .run(Command::GraphDisconnect { machine: "locomotion".into(), transitions: vec![1] })
        .expect("disconnected");
    harness.run_steps(2);
    assert_eq!(wires_selected(&harness), [0], "the same wire, by its ends and its lane");
    assert!(!text_of(&harness).contains("when: \"grounded\""), "{}", text_of(&harness));
}

#[test]
fn a_disconnect_button_removes_the_selected_transition_as_one_step() {
    let dir = TestDir::new("graph_disconnect");
    let mut harness = on_pair(&dir);
    let looped = wire_at(&harness, 3);
    press_at(&mut harness, looped);
    harness.get_by_label("Disconnect").click();
    harness.run_steps(2);
    assert!(!text_of(&harness).contains("when: \"false\""), "{}", text_of(&harness));
    assert_eq!(harness.state().graph_view().expect("a view").wire_count(), 4);
    harness.state_mut().run(Command::Undo).expect("undone");
    harness.run_steps(1);
    assert_eq!(text_of(&harness), PAIR);
}

/// A wire pulled off a state's input is the one selected into it, not the last in (M6 T17b's line review): air's
/// input carries both ground-to-air transitions, and with the first selected, a pull onto nothing disconnects it,
/// where the last in is the other.
#[test]
fn a_wire_pulled_off_a_states_input_is_the_selected_one() {
    let dir = TestDir::new("graph_pull_selected");
    let mut harness = on_pair(&dir);
    let first = wire_at(&harness, 0);
    press_at(&mut harness, first);
    assert_eq!(wires_selected(&harness), [0]);
    let input = {
        let editor = harness.state();
        let view = editor.graph_view().expect("a view");
        let air = "machines[\"locomotion\"].states[\"air\"]";
        let (_, _, corner) = view.places().find(|(_, at, _)| *at == air).expect("air is shown");
        editor.graph_canvas().to_screen(port_point(corner, Side::Input, 0))
    };
    // Let go on the self-transition's loop, which stands off its node: on no port.
    let nowhere = wire_at(&harness, 3);
    harness.hover_at(input);
    harness.drag_at(input);
    for part in 1..=10 {
        harness.hover_at(input.lerp(nowhere, part as f32 / 10.0));
        harness.run_steps(1);
    }
    harness.drop_at(nowhere);
    harness.run_steps(3);
    let text = text_of(&harness);
    assert!(!text.contains("when: \"!grounded\""), "the selected one, disconnected: {text}");
    assert!(text.contains("when: \"smoothed_speed > 9.0\""), "the last in, kept: {text}");
    harness.state_mut().run(Command::Undo).expect("undone");
    harness.run_steps(1);
    assert_eq!(text_of(&harness), PAIR, "one step");
}

#[test]
fn a_node_dragged_in_the_graph_pane_writes_its_place_as_one_step() {
    let dir = TestDir::new("graph_move");
    let mut harness = on_pair(&dir);
    let air = node_at(&harness, "machines[\"locomotion\"].states[\"air\"]");
    harness.hover_at(air);
    harness.drag_at(air);
    for part in 1..=10 {
        harness.hover_at(air + egui::vec2(8.0 * part as f32, 4.0 * part as f32));
        harness.run_steps(1);
    }
    harness.drop_at(air + egui::vec2(80.0, 40.0));
    harness.run_steps(3);
    let layout = harness.state().graph_layout_shown().expect("a layout made beside the graph");
    assert_eq!(harness.state().current().expect("current").id(), layout, "the layout is the step's document");
    let text = text_of(&harness);
    assert!(text.contains(r#"node: "machines[\"locomotion\"].states[\"air\"]""#), "{text}");
    assert_eq!(text.matches("node:").count(), 1, "one place, however long the drag: {text}");
    harness.state_mut().run(Command::Undo).expect("undone");
    harness.run_steps(1);
    assert!(!text_of(&harness).contains("node:"), "{}", text_of(&harness));
}

#[test]
fn a_selected_parallel_transition_moved_later_stays_selected() {
    let dir = TestDir::new("graph_later");
    let mut harness = on_pair(&dir);
    let first = wire_at(&harness, 0);
    press_at(&mut harness, first);
    assert_eq!(wires_selected(&harness), [0]);
    harness.get_by_label("Later").click();
    harness.run_steps(3);
    // Swapped with the other ground-to-air transition, it's the list's third, and still the one selected.
    assert!(text_of(&harness).find("smoothed_speed > 9.0") < text_of(&harness).find("!grounded"));
    assert_eq!(wires_selected(&harness), [2], "the moved transition, at its new place");
    let _ = harness.get_by_label("transition 2");
    harness.get_by_label("Earlier").click();
    harness.run_steps(3);
    assert_eq!(text_of(&harness), PAIR, "back where it was");
    assert_eq!(wires_selected(&harness), [0]);
    // Disconnected by the bar, nothing is left selected: not its sibling.
    harness.get_by_label("Disconnect").click();
    harness.run_steps(3);
    assert!(wires_selected(&harness).is_empty(), "{:?}", wires_selected(&harness));
}

/// In the editor's own layout, no pane closed (M6 T17b), a machine first shows at no less than the zoom its
/// titles and order numbers draw at, round its start state, which a press selects.
#[test]
fn a_machine_first_shows_round_its_start_at_a_zoom_its_titles_draw_at() {
    let dir = TestDir::new("graph_first_fit");
    let path = dir.write("pair.animgraph.ron", PAIR);
    let mut harness = harness(&path);
    harness.run_steps(2);
    harness.state_mut().run(Command::GraphScope(vec!["locomotion".into()])).expect("the machine opens");
    harness.run_steps(3);
    let canvas = harness.state().graph_canvas();
    assert!(canvas.view().zoom >= 0.55, "zoom {}", canvas.view().zoom);
    let start = node_at(&harness, r#"machines["locomotion"].states["ground"]"#);
    assert!(harness.state().graph_canvas().rect().contains(start), "the start state shows: {start:?}");
    press_at(&mut harness, start);
    let editor = harness.state();
    let selected: Vec<_> = editor.graph_canvas().selection().iter().copied().collect();
    let view = editor.graph_view().expect("a view");
    assert_eq!(selected.len(), 1, "{selected:?}");
    assert_eq!(selected.first().and_then(|key| view.state_of(*key)), Some("ground"));
}

/// Adds the wire under `at` to the selection, as a shift-press does.
fn shift_press_at(harness: &mut Harness<'static, Editor>, at: egui::Pos2) {
    harness.event(egui::Event::ModifiersChanged(Modifiers::SHIFT));
    harness.hover_at(at);
    harness.drag_at(at);
    harness.drop_at(at);
    harness.run_steps(1);
    harness.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    harness.run_steps(1);
}

/// The selection keeps a transition by its content (M6 T17b): moved later, undone and redone, the one selected is
/// the one moved, at whichever place it has, not whatever transition has the lane it had.
#[test]
fn a_selected_transition_moved_later_undone_and_redone_stays_selected() {
    let dir = TestDir::new("graph_later_undo");
    let mut harness = on_pair(&dir);
    let first = wire_at(&harness, 0);
    press_at(&mut harness, first);
    assert_eq!(wires_selected(&harness), [0]);
    harness.get_by_label("Later").click();
    harness.run_steps(3);
    assert_eq!(wires_selected(&harness), [2], "the moved transition");
    harness.state_mut().run(Command::Undo).expect("undone");
    harness.run_steps(3);
    assert_eq!(text_of(&harness), PAIR);
    assert_eq!(wires_selected(&harness), [0], "the first transition again, `!grounded`");
    harness.state_mut().run(Command::Redo).expect("redone");
    harness.run_steps(3);
    assert!(text_of(&harness).find("smoothed_speed > 9.0") < text_of(&harness).find("!grounded"));
    assert_eq!(wires_selected(&harness), [2], "the moved wire, again");
}

/// A rewire selects the rewired transition only if it was selected, and leaves the rest of the selection.
#[test]
fn a_rewire_keeps_the_selection_as_it_was() {
    let dir = TestDir::new("graph_rewire_selection");
    let mut harness = on_pair(&dir);
    let (first, back) = (wire_at(&harness, 0), wire_at(&harness, 1));
    press_at(&mut harness, first);
    shift_press_at(&mut harness, back);
    assert_eq!(wires_selected(&harness), [0, 1]);
    harness
        .state_mut()
        .run(Command::GraphRewire { machine: "locomotion".into(), transition: 0, to: "land".into() })
        .expect("rewired");
    harness.run_steps(3);
    let mut selected = wires_selected(&harness);
    selected.sort_unstable();
    assert_eq!(selected, [0, 1], "the rewired wire, selected, stays so with its new end, beside the other");
    press_at(&mut harness, back);
    assert_eq!(wires_selected(&harness), [1]);
    harness
        .state_mut()
        .run(Command::GraphRewire { machine: "locomotion".into(), transition: 0, to: "air".into() })
        .expect("rewired back");
    harness.run_steps(3);
    assert_eq!(text_of(&harness), PAIR);
    assert_eq!(wires_selected(&harness), [1], "the other wire stays selected, the rewired one isn't");
}

/// A disconnect of one selected wire leaves the rest selected, at their new places.
#[test]
fn a_disconnect_keeps_the_rest_of_the_selection() {
    let dir = TestDir::new("graph_disconnect_selection");
    let mut harness = on_pair(&dir);
    let (back, own) = (wire_at(&harness, 1), wire_at(&harness, 3));
    press_at(&mut harness, back);
    shift_press_at(&mut harness, own);
    assert_eq!(wires_selected(&harness), [1, 3]);
    harness
        .state_mut()
        .run(Command::GraphDisconnect { machine: "locomotion".into(), transitions: vec![1] })
        .expect("disconnected");
    harness.run_steps(3);
    assert_eq!(wires_selected(&harness), [2], "the self-transition, one place earlier");
}

/// A disconnect naming a place twice removes it once, and the rest of the selection keeps its place among what's
/// left (M6 T17b's second review).
#[test]
fn a_disconnect_naming_a_place_twice_keeps_the_rest_selected() {
    let dir = TestDir::new("graph_disconnect_twice");
    let mut harness = on_pair(&dir);
    let back = wire_at(&harness, 1);
    press_at(&mut harness, back);
    assert_eq!(wires_selected(&harness), [1]);
    harness
        .state_mut()
        .run(Command::GraphDisconnect { machine: "locomotion".into(), transitions: vec![0, 0] })
        .expect("disconnected");
    harness.run_steps(3);
    assert_eq!(wires_selected(&harness), [0], "`grounded`, one place earlier");
}

/// An unselected transition disconnected before a selected parallel one leaves that one selected, one place
/// earlier (round 1's case).
#[test]
fn a_disconnect_before_a_selected_parallel_wire_keeps_it_selected() {
    let dir = TestDir::new("graph_disconnect_before");
    let mut harness = on_pair(&dir);
    let later = wire_at(&harness, 2);
    press_at(&mut harness, later);
    assert_eq!(wires_selected(&harness), [2]);
    harness
        .state_mut()
        .run(Command::GraphDisconnect { machine: "locomotion".into(), transitions: vec![0] })
        .expect("disconnected");
    harness.run_steps(3);
    assert_eq!(wires_selected(&harness), [1], "`smoothed_speed > 9.0`, one place earlier");
}

/// A rewire's undo and redo change the selected transition's own content in place: the place it was read at
/// keeps it selected each time.
#[test]
fn a_rewire_undone_and_redone_keeps_its_selection() {
    let dir = TestDir::new("graph_rewire_undo");
    let mut harness = on_pair(&dir);
    let first = wire_at(&harness, 0);
    press_at(&mut harness, first);
    harness
        .state_mut()
        .run(Command::GraphRewire { machine: "locomotion".into(), transition: 0, to: "land".into() })
        .expect("rewired");
    harness.run_steps(3);
    assert_eq!(wires_selected(&harness), [0]);
    harness.state_mut().run(Command::Undo).expect("undone");
    harness.run_steps(3);
    assert_eq!(text_of(&harness), PAIR);
    assert_eq!(wires_selected(&harness), [0], "undone");
    harness.state_mut().run(Command::Redo).expect("redone");
    harness.run_steps(3);
    assert_eq!(wires_selected(&harness), [0], "redone");
}

/// The property pane's edit of a selected transition's condition keeps it selected.
#[test]
fn a_property_edit_of_a_selected_transitions_condition_keeps_it() {
    let dir = TestDir::new("graph_when_edit");
    let mut harness = on_pair(&dir);
    let first = wire_at(&harness, 0);
    press_at(&mut harness, first);
    harness
        .state_mut()
        .run(Command::SetProperty {
            path: r#"machines["locomotion"].transitions[0].when"#.into(),
            value: r#""!grounded && true""#.into(),
        })
        .expect("edited");
    harness.run_steps(3);
    assert!(text_of(&harness).contains("!grounded && true"));
    assert_eq!(wires_selected(&harness), [0]);
}

/// Two transitions of a state equal but for their decay aren't interchangeable: the one selected and moved
/// later is the one kept selected.
#[test]
fn a_reorder_of_siblings_equal_but_for_decay_keeps_the_one_selected() {
    let dir = TestDir::new("graph_decay_siblings");
    let path = dir.write("pair.animgraph.ron", &decay_siblings());
    let mut harness = harness(&path);
    for pane in [Pane::Preview, Pane::Viewport, Pane::Audio, Pane::Timeline, Pane::Sequencer] {
        harness.state_mut().shell_mut().close(pane);
    }
    harness.run_steps(2);
    harness.state_mut().run(Command::GraphScope(vec!["locomotion".into()])).expect("the machine opens");
    harness.run_steps(3);
    let first = wire_at(&harness, 0);
    press_at(&mut harness, first);
    assert_eq!(wires_selected(&harness), [0]);
    harness.get_by_label("Later").click();
    harness.run_steps(3);
    assert!(text_of(&harness).find("decay: 3") < text_of(&harness).find("decay: 6"), "{}", text_of(&harness));
    assert_eq!(wires_selected(&harness), [2], "the one with decay 6, moved");
}

/// The pair graph with its third transition made the first's but for its decay.
fn decay_siblings() -> String {
    let third = "when: \"smoothed_speed > 9.0\",\n                        decay: 6,";
    assert_eq!(PAIR.matches(third).count(), 1);
    PAIR.replace(third, "when: \"!grounded\",\n                        decay: 3,")
}

/// The pair graph with its `air` playing a machine of its own, `upper`, whose first transition is the same as
/// `locomotion`'s second (`air` to `land` when `grounded`) and whose second is `land` back to itself.
fn nested() -> String {
    let air = "plays: Clip(\n                            clip: \"fall\",\n                            looping: true,\n                        ),";
    assert_eq!(PAIR.matches(air).count(), 1);
    let end = "        ],\n        layers: [";
    assert_eq!(PAIR.matches(end).count(), 1);
    PAIR.replace(air, "plays: Machine(\"upper\"),").replace(end, &format!("{UPPER}{end}"))
}

/// The machine `nested` adds.
const UPPER: &str = r#"            (
                name: "upper",
                start: "air",
                states: [
                    (
                        name: "air",
                        plays: Clip(
                            clip: "fall",
                            looping: true,
                        ),
                    ),
                    (
                        name: "land",
                        plays: Clip(
                            clip: "idle",
                        ),
                    ),
                ],
                transitions: [
                    (
                        from: "air",
                        to: "land",
                        when: "grounded",
                        decay: 4,
                    ),
                    (
                        from: "land",
                        to: "land",
                        when: "false",
                        decay: 2,
                    ),
                ],
            ),
"#;

/// The pair graph with its fourth transition made its third's twin, the same in everything.
fn twins() -> String {
    let fourth = "from: \"land\",\n                        to: \"land\",\n                        when: \"false\",\n                        decay: 2,";
    assert_eq!(PAIR.matches(fourth).count(), 1);
    PAIR.replace(
        fourth,
        "from: \"ground\",\n                        to: \"air\",\n                        when: \"smoothed_speed > 9.0\",\n                        decay: 6,",
    )
}

/// A rename that takes away the machine the pane looks into trims the scope to its parent and clears the
/// selection, rather than finding it again by its content there (M6 T17b's third review).
#[test]
fn a_rename_that_trims_the_scope_clears_the_selection() {
    let dir = TestDir::new("graph_trim_clears");
    let mut harness = on_graph(&dir, &nested(), &["locomotion", "upper"]);
    let first = wire_at(&harness, 0);
    press_at(&mut harness, first);
    assert_eq!(wires_selected(&harness), [0]);
    harness
        .state_mut()
        .run(Command::SetProperty { path: r#"machines["upper"].name"#.into(), value: r#""upper2""#.into() })
        .expect("renamed");
    harness.run_steps(3);
    assert_eq!(harness.state().graph_view().and_then(|view| view.machine()), Some("locomotion"), "trimmed");
    assert_eq!(wires_selected(&harness), [] as [u64; 0], "not `locomotion`'s twin of it");
}

/// An edit of a machine the pane doesn't show leaves the selection in the one it does.
#[test]
fn an_edit_of_another_machine_keeps_the_selection_shown() {
    let dir = TestDir::new("graph_other_machine");
    let mut harness = on_graph(&dir, &nested(), &["locomotion"]);
    let later = wire_at(&harness, 2);
    press_at(&mut harness, later);
    assert_eq!(wires_selected(&harness), [2]);
    harness
        .state_mut()
        .run(Command::GraphRewire { machine: "upper".into(), transition: 1, to: "air".into() })
        .expect("rewired");
    harness.run_steps(3);
    assert_eq!(wires_selected(&harness), [2]);
}

/// A transition made the same as a selected one ahead of it doesn't take the selection.
#[test]
fn a_twin_made_ahead_of_a_selected_transition_leaves_it_selected() {
    let dir = TestDir::new("graph_twin_ahead");
    let mut harness = on_pair(&dir);
    let later = wire_at(&harness, 2);
    press_at(&mut harness, later);
    harness
        .state_mut()
        .run(Command::SetProperty {
            path: r#"machines["locomotion"].transitions[0].when"#.into(),
            value: r#""smoothed_speed > 9.0""#.into(),
        })
        .expect("edited");
    harness.run_steps(3);
    assert_eq!(wires_selected(&harness), [2], "not the one just edited");
}

/// An edit that makes the selected transition a later one's twin, then its undo and redo, keep the one selected:
/// the list differs from the one read at its place alone, so it isn't looked for by its content.
#[test]
fn a_selected_transition_made_a_twin_keeps_its_selection_through_undo_and_redo() {
    let dir = TestDir::new("graph_made_twin");
    let mut harness = on_pair(&dir);
    let first = wire_at(&harness, 0);
    press_at(&mut harness, first);
    harness
        .state_mut()
        .run(Command::SetProperty {
            path: r#"machines["locomotion"].transitions[0].when"#.into(),
            value: r#""smoothed_speed > 9.0""#.into(),
        })
        .expect("edited");
    harness.run_steps(3);
    assert_eq!(wires_selected(&harness), [0], "made a twin of 2");
    harness.state_mut().run(Command::Undo).expect("undone");
    harness.run_steps(3);
    assert_eq!(text_of(&harness), PAIR);
    assert_eq!(wires_selected(&harness), [0], "undone");
    harness.state_mut().run(Command::Redo).expect("redone");
    harness.run_steps(3);
    assert_eq!(wires_selected(&harness), [0], "redone");
}

/// A reorder carries the selection with it before the next draw: an edit of the moved transition straight after
/// keeps it, not the sibling now where it was.
#[test]
fn an_edit_straight_after_a_reorder_keeps_the_one_moved() {
    let dir = TestDir::new("graph_reorder_then_edit");
    let mut harness = on_pair(&dir);
    let first = wire_at(&harness, 0);
    press_at(&mut harness, first);
    harness
        .state_mut()
        .run(Command::GraphReorder { machine: "locomotion".into(), transition: 0, by: 1 })
        .expect("reordered");
    harness
        .state_mut()
        .run(Command::SetProperty {
            path: r#"machines["locomotion"].transitions[2].when"#.into(),
            value: r#""!grounded && true""#.into(),
        })
        .expect("edited");
    harness.run_steps(3);
    assert_eq!(wires_selected(&harness), [2], "the one moved and edited");
}

/// A disconnect before the later of two twins keeps that one selected: content alone can't tell which it was.
#[test]
fn a_disconnect_before_a_selected_twin_keeps_it_selected() {
    let dir = TestDir::new("graph_disconnect_twin");
    let mut harness = on_graph(&dir, &twins(), &["locomotion"]);
    let last = wire_at(&harness, 3);
    press_at(&mut harness, last);
    assert_eq!(wires_selected(&harness), [3]);
    harness
        .state_mut()
        .run(Command::GraphDisconnect { machine: "locomotion".into(), transitions: vec![2] })
        .expect("disconnected");
    harness.run_steps(3);
    assert_eq!(wires_selected(&harness), [2], "the twin left, one place earlier");
}

#[test]
fn opening_a_graph_leaves_the_viewport_showing() {
    let dir = TestDir::new("graph_beside_viewport");
    let path = dir.write("pair.animgraph.ron", PAIR);
    let mut harness = harness(&path);
    harness.state_mut().shell_mut().open(Pane::Viewport);
    harness.run_steps(2);
    assert!(harness.state_mut().viewport().drawn_this_pass(), "the viewport shows");
    harness.state_mut().run(Command::GraphScope(vec!["locomotion".into()])).expect("the machine opens");
    harness.run_steps(2);
    assert!(harness.state().graph_view().is_some_and(|view| view.machine() == Some("locomotion")));
    assert!(harness.state_mut().viewport().drawn_this_pass(), "beside the graph pane, not behind it");
}

/// The shipped effects library, which is schema 5 (M6 N2): the effects pane edits its v4 fields.
const EFFECTS: &str = include_str!("../../../crates/sapphire_vfx/default_effects.ron");

/// Scrolls the widget labelled `label` into the pane's view, as a person would before using it, and lets the
/// scroll's animation end: the effects pane is a narrow tab under the browser.
fn bring(harness: &mut Harness<'static, Editor>, label: &str) {
    harness.get_by_label(label).scroll_to_me();
    harness.run_steps(4);
}

/// Clicks the button labelled `label`, in view.
fn press(harness: &mut Harness<'static, Editor>, label: &str) {
    bring(harness, label);
    harness.get_by_label(label).click();
    harness.run_steps(2);
}

/// The shipped effects library open on the effects pane, its first effect's first emitter picked and its size
/// curve, `[(0.0, 0.16), (0.3, 0.3), (1.0, 0.04)]`, in view (M6 T14).
fn on_the_effects_pane(dir: &TestDir) -> Harness<'static, Editor> {
    let path = dir.write("fx/default_effects.ron", EFFECTS);
    let mut harness = harness(&path);
    harness.run_steps(2);
    press(&mut harness, "Emitter flash");
    bring(&mut harness, "Curve Size");
    harness
}

/// The plot of the curve widget labelled `label` as it is now: the widget less 8 points at its left, 8 and the scroll
/// bar's width at its right, clear of where the bar is sensed, and 10 top and bottom.
fn plot_of(harness: &Harness<'static, Editor>, label: &str) -> egui::Rect {
    let rect = harness.get_by_label(label).rect();
    let bar = harness.ctx.global_style().spacing.scroll.bar_width;
    egui::Rect::from_min_max(rect.min + egui::vec2(8.0, 10.0), rect.max - egui::vec2(8.0 + bar, 10.0))
}

/// Where a time and value of the size curve stand on its widget as it is now ([`plot_of`]), from 0 to a sixth over
/// the curve's greatest, 0.3 (0.345).
fn on_size(harness: &Harness<'static, Editor>, t: f32, value: f32) -> egui::Pos2 {
    let plot = plot_of(harness, "Curve Size");
    egui::pos2(plot.left() + plot.width() * t, plot.bottom() - plot.height() * value / 0.345)
}

/// A press and a release where nothing moves: a click on the curve widget, which picks the key under it.
fn click_at(harness: &mut Harness<'static, Editor>, at: egui::Pos2) {
    harness.hover_at(at);
    harness.run_steps(1);
    harness.drag_at(at);
    harness.drop_at(at);
    harness.run_steps(2);
}

/// The size curve's keys of the first emitter of the effects pane's effect, as the stage plays them.
fn size_keys(harness: &mut Harness<'static, Editor>) -> Vec<(f32, f32)> {
    let shown = harness.state_mut().viewport_frame().look.and_then(|look| look.effect).expect("an effect");
    shown.library.effects()[0].emitters[0].size.0.clone()
}

/// A key of an effect's curve dragged in time and value is one step of undo, and the stage plays the curve as it's
/// dropped (M6 T14).
#[test]
fn an_effect_curves_key_dragged_is_one_step_of_undo() {
    let dir = TestDir::new("curve_drag");
    let mut harness = on_the_effects_pane(&dir);
    let (key, between, later) =
        (on_size(&harness, 0.3, 0.3), on_size(&harness, 0.4, 0.2), on_size(&harness, 0.5, 0.12));
    harness.hover_at(key);
    harness.run_steps(1);
    harness.drag_at(key);
    harness.run_steps(1);
    harness.hover_at(between);
    harness.run_steps(1);
    harness.hover_at(later);
    harness.run_steps(1);
    harness.drop_at(later);
    harness.run_steps(2);
    let size = size_keys(&mut harness);
    assert!(
        (size[1].0 - 0.5).abs() < 0.02 && (size[1].1 - 0.12).abs() < 0.02,
        "dropped there: {size:?}, {:?}",
        harness.state().notice()
    );
    assert_ne!(text_of(&harness), EFFECTS);
    undo(&mut harness);
    assert_eq!(text_of(&harness), EFFECTS, "one step");
}

/// A curve's first key dragged sideways moves only in value: it stays at 0, as a step of undo (a review dragged one
/// to 0.3, which left t = 0). The last key keeps 1 by the same rule, which `Keys::dragged_time`'s unit test holds:
/// in this narrow pane it stands under the floating scroll bar, which takes a press there.
#[test]
fn an_effect_curves_first_key_dragged_keeps_its_time() {
    let dir = TestDir::new("curve_first");
    let mut harness = on_the_effects_pane(&dir);
    let (first, sideways) = (on_size(&harness, 0.0, 0.16), on_size(&harness, 0.3, 0.1));
    harness.hover_at(first);
    harness.run_steps(1);
    harness.drag_at(first);
    harness.run_steps(1);
    harness.hover_at(sideways);
    harness.run_steps(1);
    harness.drop_at(sideways);
    harness.run_steps(2);
    let size = size_keys(&mut harness);
    assert!(size[0].0 == 0.0 && (size[0].1 - 0.1).abs() < 0.02, "the first key: {size:?}");
    undo(&mut harness);
    assert_eq!(text_of(&harness), EFFECTS, "one step");
}

/// A key dragged past what the library allows, here the flash's alpha above its widget, is held to it, so the library
/// reads throughout and the same drag brings the key back to 0.5 (M6 T14's line review: a value over 1 made the
/// library unreadable, after which the drag's every move was refused).
#[test]
fn a_curves_key_dragged_past_its_bounds_is_held_and_comes_back() {
    let dir = TestDir::new("curve_bounds");
    let mut harness = on_the_effects_pane(&dir);
    press(&mut harness, "Alpha");
    bring(&mut harness, "Curve Alpha");
    // `[(0.0, 1.0), (0.5, 0.9), (1.0, 0.0)]`: its plot spans 0 to 1.15.
    let rect = harness.get_by_label("Curve Alpha").rect();
    let plot = plot_of(&harness, "Curve Alpha");
    let on = |t: f32, value: f32| {
        egui::pos2(plot.left() + plot.width() * t, plot.bottom() - plot.height() * value / 1.15)
    };
    let alpha = |harness: &Harness<'static, Editor>| {
        let library = sapphire_vfx::EffectLibrary::from_ron(&text_of(harness)).expect("it reads");
        library.effects()[0].emitters[0].alpha.0.clone()
    };
    let (key, above) = (on(0.5, 0.9), egui::pos2(on(0.5, 0.9).x, rect.top() - 40.0));
    harness.hover_at(key);
    harness.run_steps(1);
    harness.drag_at(key);
    harness.run_steps(1);
    harness.hover_at(above);
    harness.run_steps(1);
    assert_eq!(alpha(&harness), [(0.0, 1.0), (0.5, 1.0), (1.0, 0.0)], "held at 1, above the widget");
    harness.hover_at(on(0.5, 0.5));
    harness.run_steps(1);
    harness.drop_at(on(0.5, 0.5));
    harness.run_steps(2);
    let keys = alpha(&harness);
    assert!(
        (keys[1].0 - 0.5).abs() < 0.01 && (keys[1].1 - 0.5).abs() < 0.01,
        "back to 0.5: {keys:?}, {:?}",
        harness.state().notice()
    );
    undo(&mut harness);
    assert_eq!(text_of(&harness), EFFECTS, "one step");
}

/// A layer's number dragged past what the library allows stays within it: the flash's least lifetime, dragged far
/// below 0, stops at a thousandth, and the library reads (M6 T14's line review).
#[test]
fn a_layer_number_dragged_past_its_bounds_stays_within_them() {
    let dir = TestDir::new("effects_number_bounds");
    let mut harness = on_the_effects_pane(&dir);
    bring(&mut harness, "Lifetime, least");
    let field = beside(&harness, "Lifetime, least", Role::SpinButton).rect().center();
    harness.hover_at(field);
    harness.run_steps(1);
    harness.drag_at(field);
    harness.run_steps(1);
    for step in 1..=6 {
        harness.hover_at(field - egui::vec2(50.0 * step as f32, 0.0));
        harness.run_steps(1);
    }
    harness.drop_at(field - egui::vec2(300.0, 0.0));
    harness.run_steps(2);
    let library = sapphire_vfx::EffectLibrary::from_ron(&text_of(&harness))
        .unwrap_or_else(|error| panic!("it reads: {error}, {:?}", harness.state().notice()));
    assert_eq!(library.effects()[0].emitters[0].lifetime, (0.001, 0.1), "held above 0");
    undo(&mut harness);
    assert_eq!(text_of(&harness), EFFECTS, "one step");
}

/// A bend's strength (a mesh's `distortion?.strength`, M5 L6) is a curve the pane lists and edits like any other:
/// its key dragged is one step of undo, written through the optional field (M6 T14).
#[test]
fn a_bends_strength_key_dragged_is_one_step_of_undo() {
    let dir = TestDir::new("curve_bend");
    let mut harness = on_the_effects_pane(&dir);
    press(&mut harness, "scorch_mark");
    press(&mut harness, "Mesh shockwave");
    press(&mut harness, "Strength");
    bring(&mut harness, "Curve Strength");
    // Its plot spans 0 to 0.1, the least a widget spans, over the curve's greatest of 0.03.
    let plot = plot_of(&harness, "Curve Strength");
    let on = |t: f32, value: f32| {
        egui::pos2(plot.left() + plot.width() * t, plot.bottom() - plot.height() * value / 0.1)
    };
    let (key, later) = (on(0.1, 0.03), on(0.3, 0.06));
    harness.hover_at(key);
    harness.run_steps(1);
    harness.drag_at(key);
    harness.run_steps(1);
    harness.hover_at(later);
    harness.run_steps(1);
    harness.drop_at(later);
    harness.run_steps(2);
    let text = text_of(&harness);
    assert!(
        !text.contains("strength: [(0.0, 0.0), (0.1, 0.03), (1.0, 0.006)]"),
        "moved: {:?}",
        harness.state().notice()
    );
    let library = sapphire_vfx::EffectLibrary::from_ron(&text).expect("it reads");
    let scorch = library.effect(library.find("scorch_mark").expect("there")).expect("there");
    let strength = &scorch.meshes[0].distortion.as_ref().expect("a bend").strength.0;
    assert!((strength[1].0 - 0.3).abs() < 0.02 && (strength[1].1 - 0.06).abs() < 0.005, "{strength:?}");
    undo(&mut harness);
    assert_eq!(text_of(&harness), EFFECTS, "one step");
}

/// A particle bend's strength (M6 N13, `render[0].strength`) is a curve the pane lists and shows in its colour's
/// place, as a mesh's bend's is: its first key and its last, at the plot's right edge beside the scroll bar, each
/// dragged is one step of undo, as the script twin's `MoveCurveKey`.
#[test]
fn a_particle_bends_strength_is_a_curve_in_the_effects_pane() {
    let shipped = sapphire_vfx::EffectLibrary::default_effects();
    let haze = shipped.effect(shipped.find("heat_haze").expect("shipped")).expect("there");
    let names: Vec<_> =
        sapphire_editor::effects::Layer::Emitter(0).curves(haze).iter().map(|curve| curve.0).collect();
    assert_eq!(names, ["Size", "Strength", "Alpha"], "a bend shows no colour");
    let dir = TestDir::new("curve_sprite_bend");
    let mut harness = on_the_effects_pane(&dir);
    press(&mut harness, "heat_haze");
    press(&mut harness, "Emitter haze");
    press(&mut harness, "Strength");
    bring(&mut harness, "Curve Strength");
    assert_eq!(text_of(&harness), EFFECTS, "looking edits nothing");
    // `[(0.0, 0.012), (1.0, 0.008)]`: its plot spans 0 to 0.1, the least a widget spans. Each move is some 45 points,
    // well past what egui takes for a click.
    let haze_strength = |harness: &Harness<'static, Editor>| {
        let library = sapphire_vfx::EffectLibrary::from_ron(&text_of(harness)).expect("it reads");
        let haze = library.effect(library.find("heat_haze").expect("there")).expect("there");
        match &haze.emitters[0].render {
            sapphire_vfx::Render::Bend(distortion) => distortion.strength.0.clone(),
            other => panic!("a bend: {other:?}"),
        }
    };
    for (t, from, keys) in
        [(0.0, 0.012, [(0.0, 0.05), (1.0, 0.008)]), (1.0, 0.008, [(0.0, 0.012), (1.0, 0.05)])]
    {
        let plot = plot_of(&harness, "Curve Strength");
        let on = |value: f32| {
            egui::pos2(plot.left() + plot.width() * t, plot.bottom() - plot.height() * value / 0.1)
        };
        harness.hover_at(on(from));
        harness.run_steps(1);
        harness.drag_at(on(from));
        harness.run_steps(1);
        harness.hover_at(on(0.05));
        harness.run_steps(1);
        harness.drop_at(on(0.05));
        harness.run_steps(2);
        assert_eq!(haze_strength(&harness), keys, "the key at {t} moved: {:?}", harness.state().notice());
        undo(&mut harness);
        assert_eq!(text_of(&harness), EFFECTS, "one step");
    }
}

/// A key is added halfway to the next with the value the curve has there, and taken out again to the bytes, each a
/// step of undo; a ninth key is refused and leaves the bytes (M6 T14).
#[test]
fn an_effect_curves_keys_are_added_removed_and_refused() {
    let dir = TestDir::new("curve_keys");
    let mut harness = on_the_effects_pane(&dir);
    let key = on_size(&harness, 0.3, 0.3);
    click_at(&mut harness, key);
    press(&mut harness, "Add key");
    let added = text_of(&harness);
    let size = size_keys(&mut harness);
    assert_eq!(size.len(), 4, "{size:?} {:?}", harness.state().notice());
    assert!(
        (size[2].0 - 0.65).abs() < 1e-6 && (size[2].1 - 0.17).abs() < 1e-5,
        "halfway, on the curve: {size:?}"
    );
    press(&mut harness, "Remove key");
    assert_eq!(text_of(&harness), EFFECTS, "taken out to the bytes");
    undo(&mut harness);
    assert_eq!(text_of(&harness), added, "the removal is a step");
    undo(&mut harness);
    assert_eq!(text_of(&harness), EFFECTS, "and the addition");

    // Each key added is picked, and the next goes halfway past it: 0.65, 0.825, 0.9125 and on make eight.
    bring(&mut harness, "Curve Size");
    let key = on_size(&harness, 0.3, 0.3);
    click_at(&mut harness, key);
    for _ in 0..5 {
        press(&mut harness, "Add key");
    }
    assert_eq!(size_keys(&mut harness).len(), 8);
    let full = text_of(&harness);
    press(&mut harness, "Add key");
    assert_eq!(text_of(&harness), full, "a ninth key is refused");
    let said = harness.state().notice().map(|notice| notice.text.clone()).unwrap_or_default();
    assert!(said.contains("at most 8"), "{said}");
    for _ in 0..5 {
        undo(&mut harness);
    }
    assert_eq!(text_of(&harness), EFFECTS, "five steps back");
}

/// A layer's number dragged, its last move and its drop in one frame, is one step of undo (M6 T14).
/// The pane's queued writes all land before the gesture ends.
#[test]
fn a_layer_number_dragged_and_dropped_in_a_frame_is_one_step() {
    let dir = TestDir::new("effects_number");
    let mut harness = on_the_effects_pane(&dir);
    bring(&mut harness, "Lifetime, most");
    let field = beside(&harness, "Lifetime, most", Role::SpinButton).rect().center();
    harness.hover_at(field);
    harness.run_steps(1);
    harness.drag_at(field);
    harness.run_steps(1);
    harness.hover_at(field + egui::vec2(10.0, 0.0));
    harness.run_steps(1);
    // The last move and the release in one frame.
    harness.hover_at(field + egui::vec2(20.0, 0.0));
    harness.drop_at(field + egui::vec2(20.0, 0.0));
    harness.run_steps(2);
    let text = text_of(&harness);
    assert_ne!(text, EFFECTS, "moved");
    let library = sapphire_vfx::EffectLibrary::from_ron(&text).expect("it reads");
    assert_ne!(library.effects()[0].emitters[0].lifetime, (0.1, 0.1), "the flash's lifetime moved");
    undo(&mut harness);
    assert_eq!(text_of(&harness), EFFECTS, "one step");
}

const PRESETS: &str = include_str!("../../../content/weather/presets.weather.ron");
const WEATHER_DAY: &str = include_str!("zones/weather_day.zone.ron");
const CAVE_DAY: &str = include_str!("../../../content/looks/biomes/cave_day.ron");

/// The weather fixture in `dir`, the presets and the cave biome's look beside it: the zone's path.
fn weather_day(dir: &TestDir) -> PathBuf {
    dir.write("w/presets.weather.ron", PRESETS);
    dir.write("w/cave_day.ron", CAVE_DAY);
    dir.write("w/weather_day.zone.ron", WEATHER_DAY)
}

/// The weather fixture's zone open, current, and the weather pane open beside it.
fn on_the_weather_plan(dir: &TestDir) -> Harness<'static, Editor> {
    let mut harness = harness(&weather_day(dir));
    harness.state_mut().run(Command::OpenPane(Pane::Weather)).expect("the weather pane");
    harness.run_steps(3);
    harness
}

/// Types `typed` into the number on the row of `label`, as a person does: one step of undo.
fn type_beside(harness: &mut Harness<'static, Editor>, label: &str, typed: &str) {
    bring(harness, label);
    beside(harness, label, Role::SpinButton).focus();
    harness.run_steps(3);
    harness
        .get_all(By::new().role(Role::SpinButton))
        .find(|number| number.is_focused())
        .expect("a number has the keyboard")
        .type_text(typed);
    harness.run_steps(2);
    harness.key_press(Key::Enter);
    harness.run_steps(3);
}

/// A weather library opens the weather pane: a state picked there shows all day on the stage, and a key of its
/// partial day dragged on its curves is one step of undo (M6 Y8).
#[test]
fn a_weather_states_key_dragged_is_one_step_of_undo() {
    let dir = TestDir::new("weather_key");
    let path = dir.write("w/presets.weather.ron", PRESETS);
    let mut harness = harness(&path);
    harness.run_steps(2);
    press(&mut harness, "overcast");
    bring(&mut harness, "State curves");
    let curves = harness.get_by_label("State curves").rect();
    // Overcast's noon key, at 12:00, on the strip of keys along the bottom, and an hour on.
    let key = egui::pos2(curves.left() + curves.width() * 12.0 / 24.0, curves.bottom() - 6.0);
    let later = key + egui::vec2(curves.width() / 24.0, 0.0);
    harness.hover_at(key);
    harness.run_steps(1);
    harness.drag_at(key);
    harness.run_steps(1);
    harness.hover_at(later);
    harness.run_steps(1);
    harness.drop_at(later);
    harness.run_steps(2);
    let shown = harness.state_mut().viewport_frame().look.expect("the look-dev stage").look.clone();
    let weather = shown.weather.as_ref().expect("the weather's");
    assert_eq!(weather.blend.to, 1, "overcast, all day");
    let moved = weather.states.states()[1].look.as_ref().expect("a partial day").keys()[2].time;
    assert!((12.8..13.2).contains(&moved), "an hour later: {moved}, {:?}", harness.state().notice());
    assert_ne!(text_of(&harness), PRESETS);
    undo(&mut harness);
    assert_eq!(text_of(&harness), PRESETS, "one step");
}

/// The state picked on the weather pane is a command (Z3's fix): the recording holds `WeatherState`, and the recording
/// replayed scrubs the state the pane drew all day.
#[test]
fn a_weather_state_picked_is_recorded_and_replays() {
    let dir = TestDir::new("weather_state");
    let path = dir.write("w/presets.weather.ron", PRESETS);
    let mut harness = harness(&path);
    harness.run_steps(2);
    harness.state_mut().record_to(dir.0.join(format!("session{SCRIPT_SUFFIX}")));
    press(&mut harness, "drizzle");
    let drawn = harness.state_mut().weather_scrub().expect("a scrub").expect("it reads").blend;
    assert_eq!(drawn.to, 2, "drizzle, all day");
    let script = harness.state().recorded().expect("recorded").clone();
    let texts: Vec<String> = script.commands.iter().map(Command::to_text).collect();
    assert!(texts.iter().any(|text| text == r#"WeatherState("drizzle")"#), "{texts:?}");
    let mut again = Editor::new(Options::default());
    again.run_script(&script).unwrap_or_else(|error| panic!("{error}"));
    let replayed = again.weather_scrub().expect("a scrub").expect("it reads").blend;
    assert_eq!(replayed, drawn, "the replay draws the state the pane did");
    assert_eq!(text_of(&harness), PRESETS, "picking edits nothing");
}

/// A choice of a slot weighted on the weather pane, by its number typed, is one step of undo (M6 Y8).
#[test]
fn a_slots_choice_weighted_on_the_weather_pane_is_one_step() {
    let dir = TestDir::new("weather_weight");
    let mut harness = on_the_weather_plan(&dir);
    type_beside(&mut harness, "clear", "5");
    let weighted = WEATHER_DAY.replacen("(state: \"clear\", weight: 3)", "(state: \"clear\", weight: 5)", 1);
    assert_eq!(text_of(&harness), weighted);
    undo(&mut harness);
    assert_eq!(text_of(&harness), WEATHER_DAY, "one step");
}

/// A weather region added on the pane and moved by its number is a step of undo each, and its row selects it on the
/// zone's view (M6 Y8).
#[test]
fn a_weather_region_added_and_moved_is_a_step_each() {
    let dir = TestDir::new("weather_region");
    let mut harness = on_the_weather_plan(&dir);
    press(&mut harness, "Add a region");
    let added = text_of(&harness);
    assert!(added.contains("name: \"region-1\""), "{:?}", harness.state().notice());
    type_beside(&mut harness, "region-1 (clear)", "2");
    let moved = text_of(&harness);
    assert!(moved.contains("position: (2.0, 0.0, 0.0)"), "{moved}");
    press(&mut harness, "peak (snow)");
    let picked: Vec<String> =
        harness.state().selection().iter().map(|picked| picked.path.to_string()).collect();
    assert_eq!(picked, ["weather_plan?.regions[\"peak\"]"]);
    undo(&mut harness);
    assert_eq!(text_of(&harness), added, "the move, one step");
    undo(&mut harness);
    assert_eq!(text_of(&harness), WEATHER_DAY, "the region, another");
}

/// Standing in a region that's then taken out, the weather pane says why it shows no weather.
#[test]
fn a_weather_pane_standing_nowhere_known_says_so() {
    let dir = TestDir::new("weather_stand_gone");
    let mut harness = on_the_weather_plan(&dir);
    press(&mut harness, "Add a region");
    harness.state_mut().run(Command::WeatherStand(Some("region-1".to_owned()))).expect("stands there");
    harness.run_steps(2);
    assert!(harness.query_by_label_contains("Shares on arriving").is_some());
    undo(&mut harness);
    assert_eq!(text_of(&harness), WEATHER_DAY);
    assert!(harness.query_by_label_contains("Shares on arriving").is_none());
    assert!(harness.query_by_label_contains("no matching weather stand called \"region-1\"").is_some());
}

/// A click on the weather pane's day scrubs to its hour, which edits nothing: about halfway through the change into
/// the rain at 10:00, half a minute of world time on a day of 24 (M6 Y8).
#[test]
fn a_click_on_the_weather_day_scrubs_to_its_hour() {
    let dir = TestDir::new("weather_scrub");
    let zone = weather_day(&dir);
    let mut harness = harness(&zone);
    harness.run_steps(2);
    harness.state_mut().run(Command::Open(dir.0.join("w/presets.weather.ron"))).expect("the library");
    harness.run_steps(3);
    bring(&mut harness, "Weather day");
    let strip = harness.get_by_label("Weather day").rect();
    let at = egui::pos2(strip.left() + strip.width() * 10.25 / 24.0, strip.center().y);
    harness.hover_at(at);
    harness.run_steps(1);
    harness.drag_at(at);
    harness.step();
    harness.drop_at(at);
    harness.run_steps(2);
    let hour = harness.state().weather_view().hour;
    assert!((hour - 10.25).abs() < 0.1, "about 10:15: {hour}");
    let scrubbed = harness.state_mut().weather_scrub().expect("a scrub").expect("it reads");
    let live: Vec<_> = scrubbed.blend.live().collect();
    assert_eq!(live.len(), 2, "mid-change: {live:?}");
    assert_eq!(live[1].0, 3, "into the rain");
    let shown = harness.state_mut().viewport_frame().look.expect("the look-dev stage").look.clone();
    assert_eq!(
        shown.weather.as_ref().expect("the weather's").blend,
        scrubbed.blend,
        "the stage shows the scrub"
    );
    assert_eq!(text_of(&harness), PRESETS, "scrubbing edits nothing");
}

/// The grove of `foliage_cook` in `dir`, cooked if `cooked`, open on the foliage pane.
fn on_the_grove(dir: &TestDir, cooked: bool) -> (Harness<'static, Editor>, foliage_cook::Grove) {
    let grove = foliage_cook::Grove::new(&dir.0);
    if cooked {
        grove.cook();
    }
    let editor = foliage_cook::editor(&grove);
    let mut harness = Harness::builder()
        .with_size((1400.0, 900.0))
        .with_accessibility_check(false)
        .with_step_dt(0.5)
        .build_ui_state(|ui, editor: &mut Editor| editor.ui(ui), editor);
    harness.state_mut().run(Command::OpenPane(Pane::Foliage)).expect("the foliage pane");
    harness.run_steps(3);
    (harness, grove)
}

#[test]
fn the_brush_button_starts_with_something_the_zone_has() {
    use sapphire_editor::brush::Paints;
    for terrain in [true, false] {
        let dir = TestDir::new("brush_toggle");
        let grove = foliage_cook::Grove::on_terrain(&dir.0);
        let zone = grove.foliage.with_file_name("grove.zone.ron");
        let mut harness = harness(&zone);
        let editor = harness.state_mut();
        editor.documents_mut().set_roots(vec![grove.root.clone()]);
        editor.documents_mut().rescan().expect("a look");
        if !terrain {
            editor
                .run(Command::SetProperty { path: "terrain".to_owned(), value: "None".to_owned() })
                .expect("foliage only");
        }
        editor.run(Command::OpenPane(Pane::Zone)).expect("zone pane");
        harness.run_steps(3);
        press(&mut harness, "Brush");
        let brush = harness.state().brush().expect("the brush is up");
        assert_eq!(matches!(brush.paints, Paints::Terrain(_)), terrain);
    }
}

#[test]
fn the_next_rule_name_skips_wall_strokes() {
    let dir = TestDir::new("rule_wall");
    let text = foliage_cook::with_rule_wall();
    let grove = foliage_cook::Grove::with(&dir.0, &text);
    let mut harness = harness(&grove.foliage);
    harness.state_mut().run(Command::OpenPane(Pane::Foliage)).expect("foliage pane");
    harness.run_steps(3);
    press(&mut harness, "Add a rule");
    assert!(text_of(&harness).contains(r#"name: "rule 4""#), "{:?}", harness.state().notice());
    undo(&mut harness);
    assert_eq!(text_of(&harness), text);
}

/// A rule's density typed on the foliage pane is one step of undo (M6 G7).
#[test]
fn a_foliage_rules_density_typed_is_one_step_of_undo() {
    let dir = TestDir::new("foliage_density");
    let (mut harness, _grove) = on_the_grove(&dir, false);
    type_beside(&mut harness, "ferns (fern)", "12");
    let typed = foliage_cook::GROVE.replacen("per_100m2: 20.0", "per_100m2: 12.0", 1);
    assert_eq!(text_of(&harness), typed, "{:?}", harness.state().notice());
    undo(&mut harness);
    assert_eq!(text_of(&harness), foliage_cook::GROVE, "one step");
}

/// The foliage pane's Viewport row is a command (Z3's fix): the level and Proxies picked are `FoliageView` in the
/// recording, which replayed shows the cell as the pane did.
#[test]
fn the_foliage_view_picked_is_recorded_and_replays() {
    let dir = TestDir::new("foliage_view");
    let (mut harness, _grove) = on_the_grove(&dir, false);
    harness.state_mut().record_to(dir.0.join(format!("session{SCRIPT_SUFFIX}")));
    bring(&mut harness, "Proxies");
    harness.get_by_value("Auto").click();
    harness.run_steps(2);
    harness.get_by_label("LOD2").click();
    harness.run_steps(2);
    harness.get_by_label("Proxies").click();
    harness.run_steps(2);
    let shown = harness.state().foliage_view();
    assert_eq!((shown.level, shown.proxies), (Some(2), true), "LOD2 and the proxies");
    let script = harness.state().recorded().expect("recorded").clone();
    let texts: Vec<String> = script.commands.iter().map(Command::to_text).collect();
    assert!(texts.iter().any(|text| text.starts_with("FoliageView(")), "{texts:?}");
    let mut again = Editor::new(Options::default());
    again.run_script(&script).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(again.foliage_view(), shown, "the replay shows what the pane did");
    assert_eq!(text_of(&harness), foliage_cook::GROVE, "picking edits nothing");
}

/// A rule added on the foliage pane and taken out again is a step of undo each (M6 G7).
#[test]
fn a_foliage_rule_added_and_removed_is_a_step_each() {
    let dir = TestDir::new("foliage_rule");
    let (mut harness, _grove) = on_the_grove(&dir, false);
    press(&mut harness, "Add a rule");
    let added = text_of(&harness);
    assert!(added.contains("name: \"rule 3\""), "{:?}", harness.state().notice());
    bring(&mut harness, "rule 3 (oak)");
    beside(&harness, "rule 3 (oak)", Role::Button).click();
    harness.run_steps(2);
    assert!(!text_of(&harness).contains("rule 3"), "{:?}", harness.state().notice());
    undo(&mut harness);
    assert_eq!(text_of(&harness), added, "the removal, one step");
    undo(&mut harness);
    assert_eq!(text_of(&harness), foliage_cook::GROVE, "the rule, another");
}

/// A cell picked on the foliage pane shows its plan: the cooked set read back from the packs and drawn, which the
/// pane's is byte for byte (M6 G7).
#[test]
fn a_cell_picked_on_the_foliage_pane_shows_its_cooked_plan() {
    let dir = TestDir::new("foliage_cell");
    let (mut harness, grove) = on_the_grove(&dir, true);
    let (_, first, _) = harness
        .state()
        .foliage_plan()
        .unwrap_or_else(|| panic!("a plan: {:?}", harness.state().foliage_trouble()));
    assert_eq!([first.x, first.z], [-2, -2], "the cook's first cell");
    harness.get(By::new().role(Role::ComboBox).value("cell (-2, -2)")).click();
    harness.run_steps(2);
    press(&mut harness, "cell (0, 0)");
    let (shown, cell, drawn) = harness.state().foliage_plan().expect("a plan");
    assert_eq!([cell.x, cell.z], [0, 0]);
    assert!(drawn.is_some(), "drawn");
    let expected = foliage_cook::plan_of(&grove, cell, shown.size);
    assert!(shown == &expected, "the pane's plan is the cooked set's");
    assert!(expected.rgba.chunks(4).any(|pixel| pixel[..3] != [34, 40, 36]), "it shows plants");
}

/// A picked cell the next cook places nothing in gives way to the cook's first, in the pane and the viewport both, and
/// the picker stays to choose another.
#[test]
fn a_picked_foliage_cell_the_cook_no_longer_has_gives_way_to_its_first() {
    let dir = TestDir::new("foliage_cell_gone");
    let (mut harness, grove) = on_the_grove(&dir, true);
    harness.state_mut().cook_with(Box::new(foliage_cook::StandIn(grove)));
    harness.state_mut().run(Command::FoliageCell(Some([1, 1]))).expect("a cell");
    harness.run_steps(3);
    let shown = |harness: &Harness<'static, Editor>| {
        let trouble = harness.state().foliage_trouble();
        let (_, cell, _) = harness.state().foliage_plan().unwrap_or_else(|| panic!("a plan: {trouble:?}"));
        [cell.x, cell.z]
    };
    assert_eq!(shown(&harness), [1, 1]);

    // The wood drawn in to the meadow's quarter, saved and cooked: nothing's placed in the cell picked.
    let outlines = Command::SetProperty {
        path: "layers[0].outlines".to_owned(),
        value: "[[(-40.0, -40.0), (-1.0, -40.0), (-1.0, -1.0), (-40.0, -1.0)]]".to_owned(),
    };
    harness.state_mut().run(outlines).expect("the outline");
    harness.state_mut().run(Command::SaveAll).expect("saved");
    harness.state_mut().finish_cooks();
    harness.run_steps(3);
    assert_eq!(shown(&harness), [-2, -2], "the cook's first cell");
    let preview = harness.state_mut().foliage_preview().expect("a foliage document").expect("a preview");
    assert_eq!([preview.cell.x, preview.cell.z], [-2, -2], "the viewport's too");
    harness.get(By::new().role(Role::ComboBox).value("cell (-2, -2)")).click();
    harness.run_steps(2);
    press(&mut harness, "cell (-1, -1)");
    assert_eq!(shown(&harness), [-1, -1]);
}

/// A drag across the foliage plan is a stroke: one step of undo across the document and the tile it made, which
/// takes both back (M6 G7).
#[test]
fn a_stroke_dragged_on_the_foliage_plan_is_one_step_of_undo() {
    let dir = TestDir::new("foliage_stroke");
    let (mut harness, _grove) = on_the_grove(&dir, true);
    harness.state_mut().run(Command::FoliageCell(Some([0, 0]))).expect("a cell");
    harness.run_steps(3);
    let (_, _, drawn) = harness.state().foliage_plan().expect("a plan");
    let plan = drawn.expect("drawn");
    let from = egui::pos2(plan.left() + plan.width() * 0.25, plan.center().y);
    let to = egui::pos2(plan.left() + plan.width() * 0.75, plan.center().y);
    harness.hover_at(from);
    harness.run_steps(1);
    harness.drag_at(from);
    harness.run_steps(1);
    harness.hover_at(to);
    harness.run_steps(1);
    harness.drop_at(to);
    harness.run_steps(2);
    let stroked = text_of(&harness);
    let tiles = foliage_cook::tiles_of(&stroked);
    assert_eq!(
        tiles.iter().map(|(cell, _)| *cell).collect::<Vec<_>>(),
        [[0, 0]],
        "{:?}",
        harness.state().notice()
    );
    let tile = tiles[0].1;
    let bytes = |harness: &Harness<'static, Editor>| {
        harness.state().documents().binary(tile).expect("the tile open").bytes().to_vec()
    };
    let painted = bytes(&harness);
    let fresh = sapphire_zone::foliage::edit::new_tile(
        foliage_cook::GRID,
        sapphire_zone::grid::CellCoord { x: 0, z: 0 },
    );
    assert_ne!(painted, fresh, "painted");
    undo(&mut harness);
    assert_eq!(text_of(&harness), foliage_cook::GROVE, "one step");
    assert_eq!(bytes(&harness), fresh, "the tile too");
    harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    harness.run_steps(2);
    assert_eq!(text_of(&harness), stroked, "redone");
    assert_eq!(bytes(&harness), painted, "the tile too");
}

/// Escape in the middle of a stroke across the foliage plan drops it: nothing is painted and no tile is made, then or
/// as the button comes up.
#[test]
fn escape_mid_drag_drops_a_foliage_stroke() {
    let dir = TestDir::new("foliage_escape");
    let (mut harness, _grove) = on_the_grove(&dir, true);
    harness.state_mut().run(Command::FoliageCell(Some([0, 0]))).expect("a cell");
    harness.run_steps(3);
    let (_, _, drawn) = harness.state().foliage_plan().expect("a plan");
    let plan = drawn.expect("drawn");
    let from = egui::pos2(plan.left() + plan.width() * 0.25, plan.center().y);
    let to = egui::pos2(plan.left() + plan.width() * 0.75, plan.center().y);
    harness.hover_at(from);
    harness.run_steps(1);
    harness.drag_at(from);
    harness.run_steps(1);
    harness.hover_at(to);
    harness.run_steps(1);
    harness.key_press(Key::Escape);
    harness.run_steps(2);
    assert_eq!(text_of(&harness), foliage_cook::GROVE, "Escape paints nothing");
    harness.drop_at(to);
    harness.run_steps(2);
    assert_eq!(text_of(&harness), foliage_cook::GROVE, "nor does the button coming up");
    assert!(!harness.state().is_dirty());
}

/// Escape between a press on the foliage plan and its release, with nothing moved, drops the dab too; the next click
/// dabs.
#[test]
fn escape_before_a_foliage_clicks_release_drops_its_dab() {
    let dir = TestDir::new("foliage_escape_click");
    let (mut harness, _grove) = on_the_grove(&dir, true);
    // The passes here are half a second long, too long for a click of three.
    harness.ctx.options_mut(|options| options.input_options.max_click_duration = 10.0);
    harness.state_mut().run(Command::FoliageCell(Some([0, 0]))).expect("a cell");
    harness.run_steps(3);
    let (_, _, drawn) = harness.state().foliage_plan().expect("a plan");
    let at = drawn.expect("drawn").center();
    harness.hover_at(at);
    harness.run_steps(1);
    harness.drag_at(at);
    harness.run_steps(1);
    harness.key_press(Key::Escape);
    harness.run_steps(2);
    harness.drop_at(at);
    harness.run_steps(2);
    assert_eq!(text_of(&harness), foliage_cook::GROVE, "dropped");
    assert!(!harness.state().is_dirty());
    harness.drag_at(at);
    harness.drop_at(at);
    harness.run_steps(2);
    assert_ne!(text_of(&harness), foliage_cook::GROVE, "a click of its own dabs");
    undo(&mut harness);
    assert_eq!(text_of(&harness), foliage_cook::GROVE, "one step");
}

/// A drag across the plan with a grass kind picked paints the terrain's cover (M6 G8): the pane says so under the
/// row, and how much grass the cell holds; the stroke is one step of undo, which the foliage document has no part in.
#[test]
fn a_grass_stroke_dragged_on_the_foliage_plan_paints_the_terrains_cover() {
    let dir = TestDir::new("foliage_grass_stroke");
    let grove = foliage_cook::Grove::on_terrain(&dir.0);
    grove.cook();
    let editor = foliage_cook::editor(&grove);
    let mut harness = Harness::builder()
        .with_size((1400.0, 900.0))
        .with_accessibility_check(false)
        .with_step_dt(0.5)
        .build_ui_state(|ui, editor: &mut Editor| editor.ui(ui), editor);
    harness.state_mut().run(Command::OpenPane(Pane::Foliage)).expect("the foliage pane");
    harness.state_mut().run(Command::FoliageCell(Some([-1, -1]))).expect("a cell");
    harness.run_steps(3);
    assert!(harness.query_by_label_contains("clumps, one in 8 drawn").is_some(), "its grass counted");
    harness.get(By::new().role(Role::ComboBox).value("oak")).click();
    harness.run_steps(2);
    press(&mut harness, "clump");
    assert!(harness.query_by_label_contains("A stroke paints the terrain's cover on `meadow`").is_some());
    let cell = sapphire_zone::grid::CellCoord { x: -1, z: -1 };
    let before = grove.tile(cell).to_bytes();
    let (_, _, drawn) = harness.state().foliage_plan().expect("a plan");
    let plan = drawn.expect("drawn");
    let from = egui::pos2(plan.left() + plan.width() * 0.25, plan.center().y);
    let to = egui::pos2(plan.left() + plan.width() * 0.75, plan.center().y);
    for at in [from, to] {
        harness.hover_at(at);
        harness.run_steps(1);
        if at == from {
            harness.drag_at(at);
            harness.run_steps(1);
        }
    }
    harness.drop_at(to);
    harness.run_steps(2);
    let bytes = |harness: &Harness<'static, Editor>| {
        let tile = harness.state().documents().binary(foliage_cook::Grove::tile_id(cell));
        tile.unwrap_or_else(|| panic!("{:?}", harness.state().notice())).bytes().to_vec()
    };
    let painted = bytes(&harness);
    assert_ne!(painted, before, "painted");
    assert_eq!(text_of(&harness), foliage_cook::GROVE, "the document has no part in it");
    undo(&mut harness);
    assert_eq!(bytes(&harness), before, "one step");
    harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    harness.run_steps(2);
    assert_eq!(bytes(&harness), painted, "redone");
}

/// A tile stroked, its entry in `strokes` then taken out, is named on the foliage pane while its strokes are unsaved,
/// and Cmd+S writes it with the document (M6 G7's leftovers).
#[test]
fn a_tile_no_stroke_names_shows_on_the_foliage_pane_until_saved() {
    let dir = TestDir::new("foliage_kept");
    let (mut harness, grove) = on_the_grove(&dir, true);
    let stroke = |kind: &str, from: [f32; 2], to: [f32; 2], radius: f32| Command::FoliageStroke {
        kind: kind.to_owned(),
        from,
        to,
        radius,
        density: 0,
    };
    let editor = harness.state_mut();
    editor.run(stroke("oak", [8.0, 16.0], [24.0, 16.0], 4.0)).expect("a stroke");
    editor.run(Command::SaveAll).expect("saved");
    let file = grove.foliage.with_file_name("grove.0.0.foliagetile");
    let oaks = fs::read(&file).expect("saved");
    editor.run(stroke("fern", [10.0, 10.0], [20.0, 10.0], 3.0)).expect("a stroke into the named tile");
    editor.run(Command::RemoveEntry("strokes[0]".to_owned())).expect("its entry taken out");
    harness.run_steps(2);
    let shown = "though no stroke names it now: grove.0.0.foliagetile";
    assert!(harness.query_by_label_contains(shown).is_some(), "{:?}", harness.state().notice());
    let kept = harness.state().foliage_kept();
    assert_eq!(kept.len(), 1);
    let held = harness.state().documents().binary(kept[0]).expect("open").bytes().to_vec();
    assert_ne!(held, oaks, "the ferns' stroke");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run_steps(2);
    assert_eq!(fs::read(&file).expect("there"), held, "written with its document");
    assert!(harness.query_by_label_contains(shown).is_none(), "saved, let go");
}

/// The hit spark's flash as the library reads now: the emitter the effects pane's tests edit (M6 N12).
fn flash(harness: &Harness<'static, Editor>) -> sapphire_vfx::EmitterDesc {
    let library = sapphire_vfx::EffectLibrary::from_ron(&text_of(harness))
        .unwrap_or_else(|error| panic!("it reads: {error}, {:?}", harness.state().notice()));
    library.effects()[0].emitters[0].clone()
}

/// What the pane wrote is what `command` writes on the same text: the pane's edit undone, the command run and its
/// text compared, which leaves the command's edit in the pane's place. Two frames follow, so the pane lays out the
/// text the command wrote before the next press: without them, the next press missed its button.
fn same_as(harness: &mut Harness<'static, Editor>, command: Command) {
    let written = text_of(harness);
    undo(harness);
    harness.state_mut().run(command).expect("the twin's command");
    assert_eq!(text_of(harness), written, "the pane writes what its command does");
    harness.run_steps(2);
}

/// A force added in the effects pane is its whole list, written through reflection as its command writes it, one
/// step of undo; a second added and moved before the first are a step each (M6 N12).
#[test]
fn a_force_added_in_the_effects_pane_is_one_step() {
    let dir = TestDir::new("effects_force");
    let mut harness = on_the_effects_pane(&dir);
    press(&mut harness, "+ Noise");
    let noise = sapphire_vfx::Force::Noise { strength: 1.0, frequency: 1.0, octaves: 1, drift: 0.0 };
    assert_eq!(flash(&harness).forces, [noise]);
    let path = "effects[0].emitters[0].forces".to_owned();
    let value = "[Noise(strength: 1.0, frequency: 1.0, octaves: 1, drift: 0.0)]".to_owned();
    same_as(&mut harness, Command::SetProperty { path, value });
    press(&mut harness, "+ LimitSpeed");
    press(&mut harness, "Earlier 2");
    let limit = sapphire_vfx::Force::LimitSpeed { max: 4.0 };
    assert_eq!(flash(&harness).forces, [limit, noise], "{:?}", harness.state().notice());
    for _ in 0..3 {
        undo(&mut harness);
    }
    assert_eq!(text_of(&harness), EFFECTS, "a step each");
}

/// An event added in the effects pane keeps another event's emitter still being typed in Properties: the click lands
/// before the field lets go, and writes the whole list.
#[test]
fn an_event_added_keeps_the_emitter_being_typed() {
    let dir = TestDir::new("typed_then_event");
    let path = dir.write("fx/default_effects.ron", EFFECTS);
    let mut harness = harness(&path);
    harness.run_steps(2);
    let chips = |harness: &Harness<'static, Editor>| {
        let library = sapphire_vfx::EffectLibrary::from_ron(&text_of(harness)).expect("it reads");
        let at = library.names().position(|name| name == "debris_splash").expect("the splash");
        let fired = library.effects()[at].emitters[0].events.iter().map(|event| event.emitter.clone());
        (at, fired.collect::<Vec<_>>())
    };
    let (at, fired) = chips(&harness);
    assert_eq!(fired, ["flash", "dust"]);
    harness.state_mut().run(Command::PickEffect("debris_splash".to_owned())).expect("the effect");
    harness.run_steps(2);
    press(&mut harness, "Emitter chips");
    bring(&mut harness, "+ flash");
    let field = sapphire_editor::commands::Picked {
        document: path,
        path: format!("effects[{at}].emitters[0].events[0].emitter"),
    };
    harness.state_mut().run(Command::SelectField(field)).expect("its field");
    harness.run_steps(4);
    harness.get(By::new().role(Role::TextInput).value("\"flash\"")).click();
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(1);
    harness.get(By::new().role(Role::TextInput).value("\"flash\"")).type_text("\"dust\"");
    harness.run_steps(2);
    harness.get_by_label("+ flash").click();
    harness.run_steps(2);
    assert_eq!(chips(&harness).1, ["dust", "dust", "flash"], "{:?}", harness.state().notice());
    undo(&mut harness);
    assert_eq!(chips(&harness).1, ["dust", "dust"], "a step of its own");
    undo(&mut harness);
    assert_eq!(text_of(&harness), EFFECTS, "and the typed one before it");
}

/// A ground turned on in the effects pane and set to end what lands are a step each (M6 N12).
#[test]
fn the_ground_turned_on_in_the_effects_pane_is_one_step() {
    let dir = TestDir::new("effects_ground");
    let mut harness = on_the_effects_pane(&dir);
    press(&mut harness, "Meets the ground");
    assert_eq!(flash(&harness).collide, Some(sapphire_vfx::Ground::default()));
    press(&mut harness, "Ends where it lands");
    let ground = sapphire_vfx::Ground { dies: true, ..sapphire_vfx::Ground::default() };
    assert_eq!(flash(&harness).collide, Some(ground));
    undo(&mut harness);
    undo(&mut harness);
    assert_eq!(text_of(&harness), EFFECTS, "a step each");
}

/// A light cast in the effects pane is the whole light, written through reflection as its command writes it, one
/// step of undo; its intensity's row shows with it, and turned off it's one step more
/// (M6 N13).
#[test]
fn a_light_cast_in_the_effects_pane_is_one_step() {
    let dir = TestDir::new("effects_light");
    let mut harness = on_the_effects_pane(&dir);
    press(&mut harness, "Casts a light");
    assert_eq!(flash(&harness).point_light, Some(sapphire_editor::effects::light_added()));
    let path = "effects[0].emitters[0].point_light".to_owned();
    let value = LIGHT_CAST.to_owned();
    same_as(&mut harness, Command::SetProperty { path, value });
    assert!(harness.query_by_label_contains("Light intensity").is_some(), "its numbers show");
    press(&mut harness, "Casts a light");
    assert_eq!(flash(&harness).point_light, None);
    undo(&mut harness);
    undo(&mut harness);
    assert_eq!(text_of(&harness), EFFECTS, "a step each");
}

/// A bend turned on in the effects pane is the whole render, written through reflection as its command writes it,
/// one step of undo; its way picked is one more, and turned off it draws again (M6 N13).
#[test]
fn a_bend_turned_on_in_the_effects_pane_is_one_step() {
    let dir = TestDir::new("effects_bend");
    let mut harness = on_the_effects_pane(&dir);
    press(&mut harness, "Bends the picture");
    let bend = sapphire_vfx::Render::Bend(sapphire_editor::effects::bend_added());
    assert_eq!(flash(&harness).render, bend);
    let path = "effects[0].emitters[0].render".to_owned();
    same_as(&mut harness, Command::SetProperty { path, value: BEND_ADDED.to_owned() });
    press(&mut harness, "Bend Outward");
    let sapphire_vfx::Render::Bend(outward) = flash(&harness).render else { panic!("a bend") };
    assert_eq!(outward.bend, sapphire_vfx::Bend::Outward);
    press(&mut harness, "Bends the picture");
    assert_eq!(flash(&harness).render, sapphire_vfx::Render::Sprite);
    undo(&mut harness);
    undo(&mut harness);
    undo(&mut harness);
    assert_eq!(text_of(&harness), EFFECTS, "a step each");
}

/// What the effects pane's "Bends the picture" writes (M6 N13): [`sapphire_editor::effects::bend_added`], spelled.
const BEND_ADDED: &str = "Bend((bend: Shimmer, strength: [(0.0, 0.006), (1.0, 0.004)]))";

/// What the effects pane's "Casts a light" writes (M6 N13): [`sapphire_editor::effects::light_added`], spelled.
const LIGHT_CAST: &str = "Some((color: (1.0, 0.6, 0.3), intensity: 4.0, radius: 4.0, over_life: [(0.0, 1.0), (0.8, 1.0), (1.0, 0.0)]))";

/// The stateless path picked in the effects pane, and its wrap box turned on, are a step each; banded light, which
/// the library refuses a stateless emitter, is refused in its words with the text as it was (M6 N12).
#[test]
fn stateless_picked_in_the_effects_pane_wraps_and_is_one_step() {
    let dir = TestDir::new("effects_stateless");
    let mut harness = on_the_effects_pane(&dir);
    press(&mut harness, "Stateless");
    assert_eq!(flash(&harness).sim, sapphire_vfx::Sim::Stateless, "{:?}", harness.state().notice());
    press(&mut harness, "Wraps about its centre");
    assert_eq!(flash(&harness).wrap, Some([2.0, 2.0, 2.0]));
    let path = "effects[0].emitters[0].wrap".to_owned();
    same_as(&mut harness, Command::SetProperty { path, value: "Some((2.0, 2.0, 2.0))".to_owned() });
    let wrapped = text_of(&harness);
    press(&mut harness, "Banded");
    assert_eq!(text_of(&harness), wrapped, "refused");
    let notice = harness.state().notice().map(|notice| notice.text.clone()).unwrap_or_default();
    assert!(notice.contains("a stateless emitter takes no banded light"), "{notice}");
    undo(&mut harness);
    undo(&mut harness);
    assert_eq!(text_of(&harness), EFFECTS, "a step each");
}

/// A stateless emitter's far opacity in the effects pane (M6 line 51): turned on, its line is the falls' haze's,
/// written through reflection as its command writes it, one step, its rows showing; a far opacity past what the
/// flash's opacity allows is refused in the library's words with the text as it was; turned off with its far opacity
/// moved, the opacity goes back to 1 and the line goes as one step; a far opacity with no line is refused; and every
/// step undoes, to the byte.
#[test]
fn a_far_opacity_set_in_the_effects_pane_is_one_step() {
    let dir = TestDir::new("effects_far");
    let mut harness = on_the_effects_pane(&dir);
    press(&mut harness, "Stateless");
    press(&mut harness, "Grows more opaque far off");
    let line = Some(sapphire_editor::effects::FAR_LINE);
    assert_eq!(flash(&harness).far_line, line, "{:?}", harness.state().notice());
    let path = "effects[0].emitters[0].far_line".to_owned();
    same_as(&mut harness, Command::SetProperty { path, value: "Some((80.0, 140.0))".to_owned() });
    assert!(harness.query_by_label_contains("Far opacity").is_some(), "its numbers show");
    let far_alpha = |value: &str| Command::SetProperty {
        path: "effects[0].emitters[0].far_alpha".to_owned(),
        value: value.to_owned(),
    };
    harness.state_mut().run(far_alpha("0.5")).expect("half as opaque far off");
    harness.run_steps(2);
    assert_eq!(flash(&harness).far_alpha, 0.5);
    let set = text_of(&harness);
    let why = harness.state_mut().run(far_alpha("2.0")).expect_err("the flash's opacity peaks at 1");
    assert!(why.contains("its opacity times `far_alpha` must be at most 1"), "{why}");
    assert_eq!(text_of(&harness), set, "refused");
    harness.run_steps(2);
    press(&mut harness, "Grows more opaque far off");
    assert_eq!(
        (flash(&harness).far_alpha, flash(&harness).far_line),
        (1.0, None),
        "{:?}",
        harness.state().notice()
    );
    let why = harness.state_mut().run(far_alpha("0.5")).expect_err("no line");
    assert!(why.contains("a `far_alpha` other than 1 needs its far line"), "{why}");
    harness.run_steps(2);
    undo(&mut harness);
    assert_eq!(text_of(&harness), set, "turned off as one step");
    for _ in 0..3 {
        undo(&mut harness);
    }
    assert_eq!(text_of(&harness), EFFECTS, "a step each");
}

/// What an emitter draws as, picked in the effects pane (M6 N11, N7's picker): a mesh particle, then its shape and
/// its turning, each one step, as their commands write them.
#[test]
fn a_render_picked_in_the_effects_pane_is_one_step() {
    let dir = TestDir::new("effects_render");
    let mut harness = on_the_effects_pane(&dir);
    press(&mut harness, "Mesh");
    let mesh = |shape, align| sapphire_vfx::Render::Mesh { shape, spin: (0.0, 0.0), align };
    use sapphire_vfx::{MeshAlign, MeshShape};
    assert_eq!(
        flash(&harness).render,
        mesh(MeshShape::Shard, MeshAlign::Tumble),
        "{:?}",
        harness.state().notice()
    );
    press(&mut harness, "Petal");
    assert_eq!(flash(&harness).render, mesh(MeshShape::Petal, MeshAlign::Tumble));
    let path = "effects[0].emitters[0].render.align".to_owned();
    press(&mut harness, "Velocity");
    assert_eq!(flash(&harness).render, mesh(MeshShape::Petal, MeshAlign::Velocity));
    same_as(&mut harness, Command::PickVariant { path, variant: "Velocity".to_owned() });
    undo(&mut harness);
    undo(&mut harness);
    undo(&mut harness);
    assert_eq!(text_of(&harness), EFFECTS, "a step each");
}

/// A painted sheet of the test's own, with its sidecar, beside the library: what the effects pane's sheet picker
/// lists by its file's name (M6 N12).
const EMBER_SHEET: &str = "5e1f0c2a-7b3d-4e8a-9c61-2d4f8a0b7e13";

fn write_ember_sheet(dir: &TestDir) {
    dir.write(
        "fx/ember_test.sheet.ron",
        "(\n    type: \"sapphire::pipeline::EffectSheetDocument\",\n    version: 1,\n    data: (\n        image: \
         \"ember_test.sheet.png\",\n        columns: 2,\n        rows: 2,\n        frames: 4,\n        timing: Life,\n    \
         ),\n)\n",
    );
    dir.write(
        "fx/ember_test.sheet.ron.meta",
        &format!(
            "(\n    type: \"sapphire::assets::AssetMeta\",\n    version: 1,\n    data: (\n        id: \
             \"{EMBER_SHEET}\",\n        importer: EffectSheet(()),\n    ),\n)\n"
        ),
    );
}

/// The effects pane's sheet picker lists the project's sheets by name: the test's own picked from it is the flash's
/// sheet by its ID, one step of undo, as its command writes it, and the picker shows its name; a sheet the project
/// hasn't is shown by its ID (M6 N12).
#[test]
fn a_sheet_picked_in_the_effects_pane_is_one_step() {
    let dir = TestDir::new("effects_sheet_picker");
    write_ember_sheet(&dir);
    let mut harness = on_the_effects_pane(&dir);
    let picker = |value: &'static str| By::new().role(Role::ComboBox).value(value);
    harness.get(picker("its shape")).scroll_to_me();
    harness.run_steps(4);
    harness.get(picker("its shape")).click();
    harness.run_steps(2);
    harness.get_by_label("ember_test").click();
    harness.run_steps(3);
    let id = sapphire_assets::AssetId::from_text(EMBER_SHEET);
    assert_eq!(flash(&harness).sheet, Some(id), "{:?}", harness.state().notice());
    assert!(harness.query(picker("ember_test")).is_some(), "the picker names it");
    let path = "effects[0].emitters[0].sheet".to_owned();
    same_as(
        &mut harness,
        Command::SetProperty { path: path.clone(), value: format!("Some(\"{EMBER_SHEET}\")") },
    );
    undo(&mut harness);
    assert_eq!(text_of(&harness), EFFECTS, "one step");
    let stranger = "0f0f0f0f-1111-4222-8333-444444444444";
    harness
        .state_mut()
        .run(Command::SetProperty { path, value: format!("Some(\"{stranger}\")") })
        .expect("set");
    harness.run_steps(2);
    let shown = format!("{}, not one sheet the project holds", sapphire_assets::AssetId::from_text(stranger));
    assert!(
        harness.query(By::new().role(Role::ComboBox).value(&shown)).is_some(),
        "shown by its ID: {shown}"
    );
}

/// Escape in the middle of a sequencer key's drag takes it back (Z3's fix): the timeline is its bytes again with no step
/// of undo, and the rest of the press holds nothing.
#[test]
fn escape_mid_drag_takes_a_sequencer_key_back() {
    let dir = TestDir::new("seq_escape");
    let (mut harness, at) = on_the_square_look(&dir);
    let (from, to) = (at(2, 1.0), at(2, 1.5));
    harness.hover_at(from);
    harness.run_steps(2);
    harness.drag_at(from);
    harness.step();
    for part in 1..=2 {
        harness.hover_at(from.lerp(to, part as f32 / 4.0));
        harness.step();
    }
    assert_ne!(text_of(&harness), SQUARE_LOOK, "dragged");
    harness.key_press(Key::Escape);
    harness.run_steps(1);
    assert_eq!(text_of(&harness), SQUARE_LOOK, "taken back");
    for part in 3..=4 {
        harness.hover_at(from.lerp(to, part as f32 / 4.0));
        harness.step();
    }
    harness.drop_at(to);
    harness.run_steps(3);
    assert_eq!(text_of(&harness), SQUARE_LOOK, "rest writes nothing");
    assert_eq!(harness.state().current().expect("t").document().history(), (0, 0));
    assert!(!harness.state().current().expect("t").in_gesture());
}

/// Escape in the middle of an effects curve key's drag takes it back (Z3's fix), and the rest of the drag writes nothing.
#[test]
fn escape_mid_drag_takes_an_effect_curves_key_back() {
    let dir = TestDir::new("curve_escape");
    let mut harness = on_the_effects_pane(&dir);
    let (key, between, later) =
        (on_size(&harness, 0.3, 0.3), on_size(&harness, 0.4, 0.2), on_size(&harness, 0.5, 0.12));
    harness.hover_at(key);
    harness.run_steps(1);
    harness.drag_at(key);
    harness.run_steps(1);
    harness.hover_at(between);
    harness.run_steps(1);
    assert_ne!(text_of(&harness), EFFECTS, "dragged");
    harness.key_press(Key::Escape);
    harness.run_steps(1);
    assert_eq!(text_of(&harness), EFFECTS, "taken back");
    harness.hover_at(later);
    harness.run_steps(1);
    harness.drop_at(later);
    harness.run_steps(2);
    assert_eq!(text_of(&harness), EFFECTS, "rest writes nothing");
    assert_eq!(harness.state().current().expect("fx").document().history(), (0, 0));
    assert!(!harness.state().current().expect("fx").in_gesture());
}

/// Escape in the middle of a weather state's key drag takes it back (Z3's fix), and the rest of the drag writes nothing.
#[test]
fn escape_mid_drag_takes_a_weather_key_back() {
    let dir = TestDir::new("weather_escape");
    let path = dir.write("w/presets.weather.ron", PRESETS);
    let mut harness = harness(&path);
    harness.run_steps(2);
    press(&mut harness, "overcast");
    bring(&mut harness, "State curves");
    let curves = harness.get_by_label("State curves").rect();
    let key = egui::pos2(curves.left() + curves.width() * 12.0 / 24.0, curves.bottom() - 6.0);
    let later = key + egui::vec2(curves.width() / 24.0, 0.0);
    harness.hover_at(key);
    harness.run_steps(1);
    harness.drag_at(key);
    harness.run_steps(1);
    harness.hover_at(later);
    harness.run_steps(1);
    assert_ne!(text_of(&harness), PRESETS, "dragged");
    harness.key_press(Key::Escape);
    harness.run_steps(1);
    assert_eq!(text_of(&harness), PRESETS, "taken back");
    harness.hover_at(later + egui::vec2(curves.width() / 24.0, 0.0));
    harness.run_steps(1);
    harness.drop_at(later + egui::vec2(curves.width() / 24.0, 0.0));
    harness.run_steps(2);
    assert_eq!(text_of(&harness), PRESETS, "rest writes nothing");
    assert_eq!(harness.state().current().expect("w").document().history(), (0, 0));
    assert!(!harness.state().current().expect("w").in_gesture());
}

/// What the window does when its focus goes with a button down: the button is up, and nothing is dragged.
fn lose_focus(harness: &mut Harness<'static, Editor>) {
    harness.ctx.input_mut_for(egui::ViewportId::ROOT, |input| input.pointer = egui::PointerState::default());
    harness.ctx.stop_dragging();
    harness.run_steps(2);
}

/// A press at `from`, dragged to `to` and let go there.
fn drag(harness: &mut Harness<'static, Editor>, from: egui::Pos2, to: egui::Pos2) {
    harness.hover_at(from);
    harness.run_steps(1);
    harness.drag_at(from);
    harness.run_steps(1);
    harness.hover_at(to);
    harness.run_steps(1);
    harness.drop_at(to);
    harness.run_steps(2);
}

/// An effects curve's key whose drag lost its button with the window's focus is let go: a press on the curve away
/// from every key, later, doesn't bring it there.
#[test]
fn an_effect_curves_key_is_let_go_when_the_focus_goes() {
    let dir = TestDir::new("curve_focus");
    let mut harness = on_the_effects_pane(&dir);
    let (key, between) = (on_size(&harness, 0.3, 0.3), on_size(&harness, 0.4, 0.2));
    harness.hover_at(key);
    harness.run_steps(1);
    harness.drag_at(key);
    harness.run_steps(1);
    harness.hover_at(between);
    harness.run_steps(1);
    lose_focus(&mut harness);
    let moved = text_of(&harness);
    assert_ne!(moved, EFFECTS, "dragged");
    let (from, to) = (on_size(&harness, 0.7, 0.3), on_size(&harness, 0.75, 0.28));
    drag(&mut harness, from, to);
    assert_eq!(text_of(&harness), moved, "nothing held");
    undo(&mut harness);
    assert_eq!(text_of(&harness), EFFECTS, "one step");
}

/// A weather state's key whose drag lost its button with the window's focus is let go, as an effects curve's is.
#[test]
fn a_weather_key_is_let_go_when_the_focus_goes() {
    let dir = TestDir::new("weather_focus");
    let path = dir.write("w/presets.weather.ron", PRESETS);
    let mut harness = harness(&path);
    harness.run_steps(2);
    press(&mut harness, "overcast");
    bring(&mut harness, "State curves");
    let curves = harness.get_by_label("State curves").rect();
    let at = |hour: f32| egui::pos2(curves.left() + curves.width() * hour / 24.0, curves.bottom() - 6.0);
    harness.hover_at(at(12.0));
    harness.run_steps(1);
    harness.drag_at(at(12.0));
    harness.run_steps(1);
    harness.hover_at(at(13.0));
    harness.run_steps(1);
    lose_focus(&mut harness);
    let moved = text_of(&harness);
    assert_ne!(moved, PRESETS, "dragged");
    drag(&mut harness, at(15.0), at(16.0));
    assert_eq!(text_of(&harness), moved, "nothing held");
    undo(&mut harness);
    assert_eq!(text_of(&harness), PRESETS, "one step");
}

/// A repository's first cook, made after a save found none, is the one the next save remakes, and the top bar
/// stops saying there's none. The current document is a zone: a cook is looked for beside whatever is open.
#[test]
fn a_first_cook_made_after_a_save_is_found_and_remade() {
    let dir = TestDir::new("first_cook");
    let path = dir.write("content/yard.zone.ron", YARD);
    let mut harness = harness_without_content(&path);
    harness.run_steps(3);
    let resize = |harness: &mut Harness<'static, Editor>, size: &str| {
        let set = Command::SetProperty { path: "grid.cell_size".into(), value: size.into() };
        harness.state_mut().run(set).expect("an edit");
        harness.state_mut().run(Command::Save).expect("a save");
        harness.run_steps(2);
    };
    resize(&mut harness, "8.0");
    assert!(harness.query_by_label("no cook").is_some(), "there's none yet");
    fs::create_dir_all(dir.0.join("target/content/editor")).expect("a first cook's folder");
    harness.run_steps(6);
    assert!(harness.query_by_label("no cook").is_none(), "it's found before the next save");
    resize(&mut harness, "16.0");
    assert!(harness.state().cook_stats().is_some(), "the save asked for a cook");
    assert!(harness.query_by_label("no cook").is_none(), "and the top bar says how it goes");
}

/// An editor on `path` as [`harness`] starts one, which looks for its cook itself.
fn harness_without_content(path: &Path) -> Harness<'static, Editor> {
    let options = Options {
        file: Some(path.to_owned()),
        content: None,
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: Some(path.with_file_name("no_pipeline")),
        game: None,
    };
    Harness::builder()
        .with_size((1400.0, 900.0))
        .with_accessibility_check(false)
        .with_step_dt(0.5)
        .build_ui_state(|ui, editor: &mut Editor| editor.ui(ui), Editor::new(options))
}

/// Escape in the middle of a turn of the key light's dial takes it back (Z3's fix): the rigs are their bytes again with
/// no step of undo, and the rest of the turn neither writes nor begins again.
#[test]
fn escape_mid_turn_takes_the_key_lights_dial_back() {
    let dir = TestDir::new("dial_escape");
    let path = dir.write("l/town_rigs.ron", LOOKDEV_RIGS);
    let mut harness = harness(&path);
    harness.run_steps(2);
    bring(&mut harness, "Key light dial");
    let dial = harness.get_by_label("Key light dial").rect();
    let (from, to) = (
        dial.center() + egui::vec2(dial.width() * 0.2, 0.0),
        dial.center() + egui::vec2(0.0, -dial.height() * 0.3),
    );
    harness.hover_at(from);
    harness.run_steps(1);
    harness.drag_at(from);
    harness.run_steps(1);
    harness.hover_at(from.lerp(to, 0.5));
    harness.run_steps(1);
    assert_ne!(text_of(&harness), LOOKDEV_RIGS, "turned");
    harness.key_press(Key::Escape);
    harness.run_steps(1);
    assert_eq!(text_of(&harness), LOOKDEV_RIGS, "taken back");
    harness.hover_at(to);
    harness.run_steps(1);
    harness.drop_at(to);
    harness.run_steps(2);
    assert_eq!(text_of(&harness), LOOKDEV_RIGS, "the rest of the turn writes nothing");
    assert_eq!(harness.state().current().expect("the rigs").document().history(), (0, 0));
    assert!(!harness.state().current().expect("the rigs").in_gesture());
}

fn water_pane(editor: Editor) -> Harness<'static, Editor> {
    let mut harness = Harness::builder()
        .with_size((2400.0, 1700.0))
        .with_accessibility_check(false)
        .build_ui_state(|ui, editor: &mut Editor| editor.ui(ui), editor);
    harness.state_mut().run(Command::OpenPane(Pane::Water)).expect("pane");
    harness.run_steps(4);
    harness
}

#[test]
fn displaying_water_leaves_the_river_and_wave_directions_alone() {
    let dir = TestDir::new("water_display");
    let shore = water_cook::Shore::new(&dir.0);
    let wide = water_cook::ZONE.replace("width: 4.0", "width: 120.0").replace("width: 5.0", "width: 1024.0");
    let material =
        water_cook::MATERIAL.replace("(1.0, 0.0)", "(1.0, -0.0002)").replace("(0.0, 1.0)", "(1.0, -0.0001)");
    fs::write(&shore.zone, &wide).expect("river");
    fs::write(&shore.material, &material).expect("material");
    let mut harness = water_pane(water_cook::editor(&shore));
    harness.get_by_label("brook (river)").click();
    harness.run_steps(4);
    assert_eq!(text_of(&harness), wide);
    let editor = harness.state_mut();
    editor
        .run(Command::SetProperty {
            path: r#"water["brook"].shape.points[0].width"#.into(),
            value: "130.0".into(),
        })
        .expect("widen");
    editor.run(Command::Undo).expect("undo");
    harness.run_steps(3);
    assert_eq!(text_of(&harness), wide);
    assert!(harness.state().history_labels().1.is_some());
    harness.get_by_label("pond (lake)").click();
    harness.run_steps(4);
    harness.get_by_label("Shape its waves: pond.material.ron").click();
    harness.run_steps(4);
    assert_eq!(text_of(&harness), material);
    assert!(!harness.state().is_dirty());
    harness.get_by_label("Place it here").click();
    harness.run_steps(4);
    assert!(text_of(&harness).contains("pond probe"));
    harness.state_mut().run(Command::Undo).expect("undo");
    assert_eq!(text_of(&harness), wide);
    assert!(!harness.state().is_dirty());
}

#[test]
fn typing_a_heading_does_not_feed_back_rounded_components() {
    use sapphire_assets::{AssetId, material::WaterMaterial};
    let dir = TestDir::new("water_heading");
    let shore = water_cook::Shore::new(&dir.0);
    let material = water_cook::MATERIAL.replace("(1.0, 0.0)", "(0.0003, 0.0)");
    fs::write(&shore.material, &material).expect("material");
    let mut editor = water_cook::editor(&shore);
    editor.run(Command::Open(shore.material)).expect("material");
    let mut harness = water_pane(editor);
    let field = By::new().role(Role::SpinButton);
    harness
        .get_all(field.clone())
        .find(|node| node.accesskit_node().numeric_value() == Some(0.0) && node.rect().center().x < 650.0)
        .expect("heading")
        .click();
    harness.run_steps(3);
    for key in ["1", "2", "3", ".", "4"] {
        harness.get_all(field.clone()).find(|node| node.is_focused()).expect("heading").type_text(key);
        harness.run_steps(2);
    }
    harness.key_press(Key::Enter);
    harness.run_steps(3);
    let id = AssetId::from_text(water_cook::MATERIAL_ID);
    let wave = harness
        .state()
        .documents()
        .get::<WaterMaterial>(id)
        .expect("material")
        .value()
        .expect("reads")
        .waves
        .gerstner[0]
        .direction;
    assert!((sapphire_editor::water::heading(wave) - 123.4).abs() < 0.05);
    assert!((wave[0].hypot(wave[1]) - 0.0003).abs() < 1e-9);
    assert!(harness.state().water_problems().is_empty());
    harness.state_mut().run(Command::Undo).expect("undo");
    assert_eq!(text_of(&harness), material);
}

#[test]
fn a_heading_being_typed_is_an_edit_and_goes_into_a_save() {
    let dir = TestDir::new("water_heading_saved");
    let shore = water_cook::Shore::new(&dir.0);
    let turned = water_cook::MATERIAL.replace("(1.0, 0.0)", "(0.0, 1.0)");
    let mut editor = water_cook::editor(&shore);
    editor.run(Command::Open(shore.material.clone())).expect("material");
    let mut harness = water_pane(editor);
    let field = By::new().role(Role::SpinButton);
    harness
        .get_all(field.clone())
        .find(|node| node.accesskit_node().numeric_value() == Some(0.0) && node.rect().center().x < 650.0)
        .expect("heading")
        .click();
    harness.run_steps(3);
    let type_keys = |harness: &mut Harness<'static, Editor>, keys: [&str; 2]| {
        for key in keys {
            harness.get_all(field.clone()).find(|node| node.is_focused()).expect("heading").type_text(key);
            harness.run_steps(2);
        }
    };
    type_keys(&mut harness, ["9", "0"]);
    assert!(harness.state().is_dirty(), "what's typed counts as an edit");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run_steps(2);
    assert_eq!(fs::read_to_string(&shore.material).expect("the file"), turned, "and goes into a save");
    assert!(!harness.state().is_dirty());

    type_keys(&mut harness, [".", "5"]);
    assert_ne!(text_of(&harness), turned);
    harness.key_press(Key::Escape);
    harness.run_steps(2);
    assert_eq!(text_of(&harness), turned, "Escape takes back what was typed since");
    assert!(!harness.state().is_dirty());
}

#[test]
fn the_water_pane_can_start_from_a_dry_zone() {
    use sapphire_editor::commands::Picked;
    use sapphire_zone::{WaterShape, ZoneDocument};
    let dir = TestDir::new("dry_zone");
    let shore = water_cook::Shore::new(&dir.0);
    fs::write(&shore.zone, water_cook::DRY).expect("zone");
    let mut harness = water_pane(water_cook::editor(&shore));
    let click = |harness: &mut Harness<'static, Editor>, label: &str| {
        harness.get_by_label(label).click();
        harness.run_steps(4);
    };
    let read =
        |harness: &Harness<'static, Editor>| ZoneDocument::from_ron(&text_of(harness)).expect("valid zone");
    click(&mut harness, "Add lake");
    assert!(matches!(read(&harness).water[0].shape, WaterShape::Lake { .. }));
    click(&mut harness, "water1 (lake)");
    harness.get_all_by_value("Choose water material").next().expect("material picker").click();
    harness.run_steps(4);
    click(
        &mut harness,
        &shore.material.strip_prefix(&shore.root).expect("relative path").display().to_string(),
    );
    assert_eq!(
        read(&harness).water[0].material,
        Some(sapphire_assets::AssetId::from_text(water_cook::MATERIAL_ID))
    );
    click(&mut harness, "Make river");
    let river = text_of(&harness);
    click(&mut harness, "Extend river");
    let WaterShape::River { points } = &read(&harness).water[0].shape else { panic!("river") };
    assert_eq!(points.len(), 3);
    assert_eq!((points[2].at, points[2].width, points[2].speed), ([24.0, 0.0, 0.0], 4.0, 1.0));
    harness.state_mut().run(Command::Undo).expect("undo");
    assert_eq!(text_of(&harness), river);
    harness
        .state_mut()
        .run(Command::SelectObjects(vec![Picked {
            document: shore.zone,
            path: r#"instances["boat"]"#.to_owned(),
        }]))
        .expect("select boat");
    harness.run_steps(4);
    for on in [true, false, true] {
        click(&mut harness, "Float selected instance");
        assert_eq!(
            read(&harness).instances[0].floats,
            on.then_some(sapphire_zone::Floats { size: 1.0, tether: 0.0 })
        );
    }
    harness.state_mut().run(Command::Open(shore.material)).expect("material");
    harness.run_steps(4);
    for label in ["Add to the gerstner waves", "Add to the detail normals"] {
        click(&mut harness, label);
        assert!(harness.state().water_problems().is_empty());
    }
}
