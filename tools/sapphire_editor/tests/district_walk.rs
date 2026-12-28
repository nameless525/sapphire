//! The district walk, shortened (M6 T12): an editor on a zone at the `budget` district's scale (its 6,943 props,
//! 469 instances and 518 lights, `bench/README.md`, here generated in place so CI needs no bench cook) draws passes
//! at rest, picks, draws a box and drags a placement, as `walks/district.commands.ron` does on the district itself,
//! and what each did is counted: a pass at rest makes nothing of the zone, a drag frame makes the one object it
//! moves and moves its one handle, and what it made is what making it all anew makes. The times are the sitting's,
//! on the `tools` profile; these are the counts that say why.

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use sapphire_editor::commands::{Command, Script};
use sapphire_editor::gizmo::Axis;
use sapphire_editor::handles::Handle;
use sapphire_editor::markers::ZoneObjects;
use sapphire_editor::shell::Pane;
use sapphire_editor::timing::Work;
use sapphire_editor::{Editor, Options};
use sapphire_zone::ZoneDocument;

const PLACEMENTS: usize = 6943;
const INSTANCES: usize = 469;
const LIGHTS: usize = 518;

/// Where placement `at` stands: a grid 3.05 m apart, 84 a row.
fn placed(at: usize) -> (f32, f32) {
    ((at % 84) as f32 * 3.05 - 128.0, (at / 84) as f32 * 3.05 - 128.0)
}

/// The zone, as a generator writes one.
fn zone_text() -> String {
    zone_of(PLACEMENTS, INSTANCES, LIGHTS)
}

/// A zone of so many placements, instances and lights.
fn zone_of(placements: usize, instances: usize, lights: usize) -> String {
    let mut text = String::from(
        "(\n    type: \"sapphire::zone::ZoneDocument\",\n    version: 2,\n    data: (\n        grid: (cell_size: 32.0),\n        placements: [\n",
    );
    for at in 0..placements {
        let (x, z) = placed(at);
        let _ = writeln!(
            text,
            "            (id: \"placement-{at}\", prefab: \"2c0ce8b4-10c6-4cdd-b546-4249a9601188\", at: ({x:?}, 0.0, {z:?})),"
        );
    }
    text.push_str("        ],\n        instances: [\n");
    for at in 0..instances {
        let (x, z) = ((at % 23) as f32 * 11.1 - 126.0, (at / 23) as f32 * 11.1 - 126.0);
        let _ = writeln!(
            text,
            "            (id: \"instance-{at}\", mesh: \"f6dcae8b-5937-4299-ba5e-e2f026fc2762\", at: ({x:?}, 0.5, {z:?})),"
        );
    }
    text.push_str("        ],\n        lights: [\n");
    for at in 0..lights {
        let (x, z) = ((at % 23) as f32 * 11.1 - 125.0, (at / 23) as f32 * 11.1 - 125.0);
        let _ = writeln!(
            text,
            "            (id: \"light-{at}\", position: ({x:?}, 2.5, {z:?}), color: (1.0, 0.6, 0.3), intensity: 1.2, range: 6.0),"
        );
    }
    text.push_str("        ],\n    ),\n)\n");
    text
}

/// A folder of the test's own, gone when it ends.
struct TestDir(PathBuf);

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(editor: &mut Editor, commands: Vec<Command>) {
    if let Err(error) = editor.run_script(&Script::new(commands)) {
        panic!("{error}");
    }
}

fn idle(passes: u32) -> Command {
    Command::Idle { passes, width: 1400, height: 900 }
}

/// Runs passes until a look at the roots lands after `looks` (M6 T12g), waiting for each walk under way: the timer
/// orders one 5 s after the last landed, or 100 times that walk's time if that's longer, and a later pass lands it.
fn until_a_look_lands(editor: &mut Editor, looks: u64) {
    for _ in 0..6000 {
        if editor.documents().scans() > looks {
            return;
        }
        run(editor, vec![idle(1)]);
        editor.settle_roots();
    }
    panic!("no look landed within 600 s of passes");
}

/// A ray straight down onto `(x, z)`.
fn down(x: f32, z: f32) -> ([f32; 3], [f32; 3]) {
    ([x, 200.0, z], [0.0, -1.0, 0.0])
}

fn pick(x: f32, z: f32) -> Command {
    let (from, toward) = down(x, z);
    Command::PickInZone { from, toward, reach: 0.001, adding: false }
}

/// The walks the sitting runs read as scripts, so a command they use can't change under them unseen.
#[test]
fn the_committed_walks_read() {
    let walks = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("walks");
    for walk in ["district.commands.ron", "save_to_pixel.commands.ron", "terrain_brush.commands.ron"] {
        let script = Script::read(&walks.join(walk)).unwrap_or_else(|error| panic!("{walk}: {error}"));
        assert!(
            script.commands.iter().any(|command| matches!(command, Command::Idle { .. })),
            "{walk} draws"
        );
    }
}

/// An editor on `text`, written as a zone in a folder of the test's own.
fn editor_on(name: &str, text: &str) -> (TestDir, Editor) {
    let dir = TestDir(std::env::temp_dir().join(format!("sapphire_editor_{name}_{}", std::process::id())));
    let _ = fs::remove_dir_all(&dir.0);
    fs::create_dir_all(&dir.0).expect("a folder");
    let path = dir.0.join("district.zone.ron");
    fs::write(&path, text).expect("the zone");
    let editor = Editor::new(Options {
        file: Some(path),
        content: Some(dir.0.join("no cook here")),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: None,
        game: None,
    });
    (dir, editor)
}

/// A drag frame follows only its own move: an edit between the zone's objects as last made and the frame's (here an
/// undo of another placement's move while a handle is held) makes them all anew, so a pick finds that placement
/// where it is, not where the undone move put it.
#[test]
fn an_undo_under_a_held_handle_is_not_skipped_by_the_drag() {
    let (_dir, mut editor) = editor_on("drag_after_undo", &zone_of(200, 0, 0));
    let (x, z) = placed(10);
    run(
        &mut editor,
        vec![
            idle(1),
            Command::SetProperty {
                path: "placements[\"placement-10\"].at[0]".to_owned(),
                value: "50.0".to_owned(),
            },
            idle(1),
            pick(50.0, z),
        ],
    );
    assert_eq!(editor.selected_placement(), Some(10), "moved, and followed");
    let (gx, gz) = placed(100);
    let (from, toward) = down(gx + 0.5, gz);
    run(
        &mut editor,
        vec![
            Command::SelectPlacement(None),
            pick(gx, gz),
            idle(1),
            Command::Grab { handle: Handle::Move(Axis::X), from, toward },
            Command::Undo,
        ],
    );
    let (from, toward) = down(gx + 2.5, gz);
    run(
        &mut editor,
        vec![Command::DragTo { from, toward }, idle(1), Command::End, Command::SelectPlacement(None)],
    );
    let zone = ZoneDocument::from_ron(editor.current().expect("the zone").text()).expect("reads");
    assert_eq!(zone.placements[10].at, [x, 0.0, z], "the undo took the move back");
    assert_eq!(*editor.zone_objects().expect("the objects"), ZoneObjects::of(&zone));
    run(&mut editor, vec![pick(x, z)]);
    assert_eq!(editor.selected_placement(), Some(10), "picked where it is");
    run(&mut editor, vec![Command::SelectPlacement(None), pick(50.0, z)]);
    assert_eq!(editor.selected_placement(), None, "and not where the undone move put it");
}

#[test]
fn a_district_at_rest_makes_nothing_and_a_drag_frame_makes_what_it_moves() {
    let (_dir, mut editor) = editor_on("district_walk", &zone_text());
    let objects = PLACEMENTS + INSTANCES + LIGHTS;

    // Opened, with the Properties pane shown, then at rest: the zone's objects and its properties' tree made once,
    // by the first pass, and nothing more while it rests. (Not the viewport: with no window no stage stands, and a
    // viewport with no camera lets go of a held handle.)
    run(&mut editor, vec![Command::OpenPane(Pane::Properties), idle(5)]);
    let timings = editor.timings();
    assert_eq!(timings.open.taken(), 1, "the open, to its first pass");
    let opened = editor.work_done();
    assert_eq!(opened.objects_made, objects as u64, "made once: {opened:?}");
    assert_eq!(opened.handles_indexed, objects as u64);
    assert!(opened.nodes_made > 10 * PLACEMENTS as u64, "the tree of every property: {opened:?}");
    // The tree's every keyed step through one index a list (each list's entries once), where a walk alone looks
    // through its list for each: thousands times thousands.
    assert!(opened.key_steps < 4 * objects as u64, "{opened:?}");
    let rest = timings.at_rest;
    assert_eq!(rest.frames, 4, "the passes after the first, which ended the open");
    assert_eq!(
        rest.most,
        Work { rows_shown: rest.most.rows_shown, browser_rows: rest.most.browser_rows, ..Work::default() },
        "a pass at rest makes nothing of the zone, looks nothing up by key and reads no file"
    );
    assert!(rest.most.rows_shown > 0 && rest.most.rows_shown < 100, "only the rows that show: {rest:?}");

    // Five picks, and a box over the middle, each with passes after it.
    for at in [0, 3000, 4000, 6000, 6942] {
        let (x, z) = placed(at);
        let before = editor.work_done();
        editor.run(pick(x, z)).expect("a pick");
        assert_eq!(editor.work_done().since(before).key_steps, 0, "no scan of the old selection");
        run(&mut editor, vec![idle(2)]);
    }
    assert_eq!(editor.selected_placement(), Some(6942), "the last pick holds the last placement");
    let half = 20.0;
    let mut view = [0.0; 16];
    (view[0], view[9], view[14], view[15]) = (1.0 / half, 1.0 / half, 0.5, 1.0);
    let before = editor.work_done();
    editor
        .run(Command::SelectInBox { view, from: [-1.0, -1.0], to: [1.0, 1.0], adding: false })
        .expect("a box");
    assert_eq!(editor.work_done().since(before).key_steps, 0, "a box needs no scan either");
    run(&mut editor, vec![idle(3)]);
    assert_eq!(editor.timings().pick.taken(), 6, "each pick and the box timed");
    assert!(editor.selected_placements().len() > 100, "the box holds the middle's placements");
    let selected = editor.timings().at_rest;
    assert_eq!(selected.most.objects_made, 0, "a selection makes nothing: {selected:?}");
    // What's worked out of a selection of hundreds, whether each still reads and the fields they share, is worked
    // out once a selection and revision, each entry through one index of its list (a list's entries once), and a
    // pass at rest after it does none of it again (each entry looked for through its list, every pass and poll).
    assert!(selected.most.key_steps <= objects as u64, "{selected:?}");
    // The first poll after it prunes the selection, once; then nothing.
    run(&mut editor, vec![idle(30)]);
    assert!(editor.timings().at_rest.most.key_steps <= objects as u64);
    let before = editor.work_done();
    run(&mut editor, vec![idle(30)]);
    let rested = editor.work_done().since(before);
    assert_eq!(
        rested,
        Work {
            rows_shown: rested.rows_shown,
            browser_rows: rested.browser_rows,
            documents_read: rested.documents_read.min(1),
            ..Work::default()
        },
        "at rest, with hundreds selected (a whole look at the files may fall in it, which reads the zone)"
    );

    // A placement dragged along X, a pass a frame.
    let at = 3000;
    let (x, z) = placed(at);
    let (from, toward) = down(x + 0.5, z);
    run(
        &mut editor,
        // Passes past a poll after the pick, as the walk has: a selection's first check (once a selection, through
        // an index of its list) falls at the next poll or edit, and isn't a drag frame's.
        vec![pick(x, z), idle(12), Command::Grab { handle: Handle::Move(Axis::X), from, toward }],
    );
    let before = editor.work_done();
    let frames = 3;
    // Each frame's keyed looks: the document's set alone, the rest of its command, and the pass after it.
    let (mut by_set, mut by_command, mut by_pass) = (0, 0, 0);
    for frame in 1..=frames {
        let (from, toward) = down(x + 0.5 + 2.0 * frame as f32, z);
        let (start, set) = (editor.work_done(), editor.drag_set_key_steps());
        run(&mut editor, vec![Command::DragTo { from, toward }]);
        let commanded = editor.work_done();
        let set = editor.drag_set_key_steps() - set;
        run(&mut editor, vec![idle(1)]);
        by_set = by_set.max(set);
        by_command = by_command.max(commanded.since(start).key_steps - set);
        by_pass = by_pass.max(editor.work_done().since(commanded).key_steps);
    }
    eprintln!(
        "a drag frame's keyed looks: the set {by_set}, the editor's command {by_command} and pass {by_pass}"
    );
    let timings = editor.timings();
    assert_eq!(timings.edit_frame.taken(), frames, "each drag frame timed to its pass");
    let dragged = timings.drag_frames;
    assert_eq!(dragged.frames, frames);
    assert_eq!(dragged.most.objects_made, 1, "a drag frame makes the one object it moves: {dragged:?}");
    assert_eq!(dragged.most.handles_indexed, 1, "and moves its one handle");
    assert_eq!(dragged.most.rows_made, 0, "and the list stays");
    assert!(
        dragged.most.nodes_made > 0 && dragged.most.nodes_made < 40,
        "and the Properties pane makes the tree of the one placement: {dragged:?}"
    );
    let made = editor.work_done().since(before);
    assert_eq!(made.objects_made, frames, "three frames, an object each: {made:?}");
    // A frame, one entry dragged, looks nothing up through a list: its entry is found by its place (its numbers
    // before the set, the set itself, M6 T12d, and the Properties pane after), and the selection isn't looked for
    // again (a frame moves numbers).
    assert_eq!(by_set, 0, "the set finds its entry by its place");
    assert_eq!(by_command, 0, "the drag's command looks nothing up by key");
    assert_eq!(by_pass, 0, "the editor's pass after a drag frame looks nothing up by key");
    assert_eq!(dragged.most.key_steps, 0, "a frame looks nothing up by key");
    // Its set is made in place (M6 T12d): no whole read of the zone, the colliders looked for at the dragged
    // entry alone, before the set and after (not the zone's 7,412 placements and instances), and nothing of the
    // zone copied to roll back to.
    assert_eq!((timings.drag_sets.in_place, timings.drag_sets.whole), (frames, 0), "{:?}", timings.drag_sets);
    assert_eq!(dragged.most.placed, 2, "the dragged entry's, before and after: {dragged:?}");
    assert_eq!(dragged.most.mark_bytes, 0, "a mark copies nothing of the zone: {dragged:?}");
    // Every pass at rest is timed as one (`editor.pass_ms`), and every pass as `editor.pass_all_ms`.
    assert_eq!(timings.pass.taken(), timings.at_rest.frames);
    assert!(timings.pass_all.taken() > timings.pass.taken());

    // What it made is what making it all anew makes, and the index finds the placement where it went.
    let text = editor.current().expect("the zone").text().to_owned();
    let zone = ZoneDocument::from_ron(&text).expect("reads");
    assert_eq!(zone.placements[at].at[0], x + 6.0, "dragged 6 m along X");
    let kept = editor.zone_objects().expect("the zone's objects");
    assert_eq!(*kept, ZoneObjects::of(&zone), "the objects as the zone has them now");
    run(&mut editor, vec![Command::End, Command::SelectPlacement(None), pick(x + 6.0, z)]);
    assert_eq!(editor.selected_placement(), Some(at), "picked where it went");
    run(&mut editor, vec![pick(x, z)]);
    assert_eq!(editor.selected_placement(), None, "and not where it was");
    // What it counted, for a reader with `--nocapture`: the times say nothing under a test's load.
    eprintln!("opened: {opened:?}\n{}", editor.timings().report());
}

/// A placement of the district dragged 64 frames, as the walk drags one, with a journal kept (M6 T12f): the zone is
/// written whole at the drag's first frame and at its end, and each frame between appends a change the size of the
/// moved placement's step, not of the zone. An editor that stops mid-drag, as a crash stops it, loses nothing: the
/// next takes the zone back as the last frame left it.
#[test]
fn a_district_drag_journals_each_frames_change_and_a_crash_loses_nothing() {
    let (dir, mut editor) = editor_on("district_journal", &zone_text());
    let root = dir.0.join("journal");
    editor.keep_journal_at(&root);
    let stats = |editor: &Editor| editor.journal().expect("kept").stats();
    let at = 3000;
    let (x, z) = placed(at);
    // The placement standing at `x` dragged `frames` frames of half a metre, and the size of its entry's file after
    // each.
    let drag = |editor: &mut Editor, x: f32, frames: usize| -> Vec<u64> {
        let (from, toward) = down(x + 0.5, z);
        run(editor, vec![pick(x, z), idle(2), Command::Grab { handle: Handle::Move(Axis::X), from, toward }]);
        let mut sizes = Vec::new();
        for frame in 1..=frames {
            let (from, toward) = down(x + 0.5 + 0.5 * frame as f32, z);
            run(editor, vec![Command::DragTo { from, toward }, idle(1)]);
            let session = editor.journal().expect("kept").session().to_owned();
            let entry = fs::read_dir(session)
                .expect("its folder")
                .filter_map(|file| file.ok())
                .find(|file| file.file_name().to_string_lossy().ends_with(".journal.ron"))
                .expect("an entry");
            sizes.push(entry.metadata().expect("its size").len());
        }
        sizes
    };
    let sizes = drag(&mut editor, x, 64);
    let dragged = stats(&editor);
    assert_eq!((dragged.writes, dragged.changes), (1, 63), "whole at the first frame, then a change a frame");
    let whole = editor.current().expect("the zone").text().len() as u64;
    assert!(
        whole > 800_000 && sizes[0] > whole,
        "the district's zone whole: {whole} B, its entry {} B",
        sizes[0]
    );
    let each = sizes.windows(2).map(|pair| pair[1] - pair[0]).max().expect("63");
    assert!(each < 2048, "a change is the size of the placement's step: {each} B");
    assert_eq!(dragged.bytes, sizes[63], "every byte written is in the file");
    run(&mut editor, vec![Command::End, idle(1)]);
    let ended = stats(&editor);
    assert_eq!((ended.writes, ended.changes), (2, 63), "written whole at its end");

    // A second drag, and a crash in its middle.
    drag(&mut editor, x + 32.0, 10);
    assert!(editor.current().expect("the zone").in_gesture());
    assert_eq!((stats(&editor).writes, stats(&editor).changes), (3, 72));
    let unsaved = editor.current().expect("the zone").text().to_owned();
    let path = editor.current().expect("the zone").path().to_owned();
    eprintln!(
        "the district's zone {whole} B, its entry whole {} B, a change at most {each} B; the 64-frame drag {dragged:?}, \
         ended {ended:?}, with the second {:?}",
        sizes[0],
        stats(&editor)
    );
    drop(editor);

    let mut next = Editor::new(Options {
        file: None,
        content: Some(dir.0.join("no cook here")),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: None,
        game: None,
    });
    next.keep_journal_at(&root);
    assert_eq!(next.journal().expect("kept").offers().len(), 1);
    next.run(Command::Recover(path.clone())).expect("taken back");
    let current = next.current().expect("the zone");
    assert_eq!(current.text(), unsaved, "as the last frame left it");
    assert!(current.is_dirty());
    let zone = ZoneDocument::from_ron(current.text()).expect("reads");
    let moved = zone.placements[at].at[0] - x;
    assert!((moved - 37.0).abs() < 1e-3, "the second drag's 5 m on the first's 32: {moved}");
    assert_eq!(fs::read_to_string(&path).expect("the file"), zone_text(), "no source written");
}

/// The district's folder at rest (M6 T12b): beside the zone, as many documents as the `budget` district's folder
/// has sidecars, every one a row of the browser's, which builds only the rows that show; and the zone open is read
/// whole by the look at the files only at the rescan's pace, or when its length or modified time moved, never at
/// each second's poll.
#[test]
fn a_district_folder_at_rest_builds_the_rows_that_show_and_reads_the_zone_only_when_it_moved() {
    const DOCUMENTS: usize = 2302;
    let (dir, mut editor) = editor_on("district_folder", &zone_text());
    for at in 0..DOCUMENTS {
        fs::write(dir.0.join(format!("prefab-{at:04}.assembly.ron")), "()\n").expect("a prefab");
    }
    // Opened, then a pass past the first rescan, which finds the prefabs: walked off the frame's thread and landed
    // by a later poll (M6 T12g), so waited for here.
    run(&mut editor, vec![idle(60)]);
    editor.settle_roots();
    run(&mut editor, vec![idle(1)]);
    let listed = editor.documents().sidecars().documents().count();
    assert_eq!(listed, DOCUMENTS + 1, "the prefabs and the zone, under the roots");

    // Ten seconds at rest: two whole looks at the files at most, and the rows that show built in each pass.
    let (before, looks) = (editor.work_done(), editor.documents().scans());
    let rest_before = editor.timings().at_rest;
    run(&mut editor, vec![idle(100)]);
    let rested = editor.work_done().since(before);
    let passes = editor.timings().at_rest.frames - rest_before.frames;
    assert_eq!(passes, 100);
    let most = editor.timings().at_rest.most;
    assert!(most.browser_rows > 0 && most.browser_rows < 100, "a pass builds the rows that show: {most:?}");
    assert!(
        rested.browser_rows < DOCUMENTS as u64,
        "a hundred passes build fewer rows than one pass of every row: {rested:?}"
    );
    // A whole look falls at the first poll 5 s after the last, and a poll at the first pass a second after the last,
    // so whole looks are 5 s apart or a little over, and ten seconds hold one or two of them by where they start.
    assert!(
        (1..=2).contains(&rested.documents_read),
        "the zone read whole at the rescan's pace, not at each of nine polls: {rested:?}"
    );

    // The looks at the roots (M6 T12g): each walked on a thread of its own, so no pass walked the folder's thousands
    // of entries (the walk the poll made itself before, on this thread, as `rescan` still makes one); and each found
    // nothing new, so no listing was made again. One comes 5 s after the last landed, or 100 times a slow walk's time
    // (a debug build's walk of these thousands can be one), so one is waited for, after any under way is settled, so
    // none is under way when the new prefab below is written.
    editor.settle_roots();
    until_a_look_lands(&mut editor, looks);
    let rested = editor.work_done().since(before);
    assert_eq!(rested.roots_walked, 0, "no pass walked the roots: {rested:?}");
    assert_eq!(rested.listings_made, 0, "nothing new, so the listing stands: {rested:?}");
    let walked = editor.work_done().roots_walked;
    editor.documents_mut().rescan().expect("a look");
    let here = editor.work_done().roots_walked - walked;
    assert!(here > DOCUMENTS as u64, "a look made here walks every entry here: {here}");

    // A new prefab: the next look lists it, and the listing is made once.
    fs::write(dir.0.join("prefab-new.assembly.ron"), "()\n").expect("a new prefab");
    let (before, looks) = (editor.work_done(), editor.documents().scans());
    until_a_look_lands(&mut editor, looks);
    run(&mut editor, vec![idle(1)]);
    let found = editor.work_done().since(before);
    assert_eq!(editor.documents().sidecars().documents().count(), DOCUMENTS + 2, "and it's listed");
    assert_eq!((found.roots_walked, found.listings_made), (0, 1), "{found:?}");

    // Someone's save, a line longer, past a whole look: read by the next poll's look by length and time.
    run(&mut editor, vec![idle(3)]);
    let path = editor.current().expect("the zone").path().to_owned();
    let theirs = format!("// someone's note\n{}", zone_text());
    fs::write(&path, &theirs).expect("someone's save");
    let before = editor.work_done();
    run(&mut editor, vec![idle(11)]);
    assert_eq!(editor.work_done().since(before).documents_read, 1, "its length moved: read once, then not");
    assert_eq!(editor.current().expect("the zone").text(), theirs, "and it's taken");
}
