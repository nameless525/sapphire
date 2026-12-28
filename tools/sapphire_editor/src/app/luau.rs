//! Luau for the editor (M6 T20): [`Editor::run_luau`] runs a `.edit.luau` script on the editor's own VM
//! (`sapphire_editor_script`), and this is the host it runs against.
//!
//! A script acts only through commands: `editor.run` parses its text as a script of commands does and runs it
//! with [`Editor::run`], so it reaches what a `.commands.ron` reaches, any command added later included, and an
//! edit outside a step is a step of its own, as a command's is. `editor.step` is the set's gesture of
//! [`Command::Begin`] to [`Command::End`], with [`Command::Cancel`] if its function raises, so whatever documents
//! it edited are one step of undo, or as they were. A command that would end the step half way (a save, an undo)
//! is refused inside one. One that ends it anyway raises, caught by the set's gesture count
//! ([`sapphire_document::DocumentSet::gestures`]), and what the step did before it is then a step of its own.
//! `Begin`, `End` and `Cancel` are `editor.step`'s alone, and a pointer's `Grab` and `DragTo` are refused, since a
//! script could never let go of what it grabbed. A step still under way when the host goes (a panic unwinding
//! past the script) is cancelled. As with undo, new tile files and sidecars remain on disk when cancelled.
//! Retry TerrainTiles with matching bytes (the same height and layer) to reuse them.
//!
//! Reads go by property path, the paths `SetProperty` takes, a value at a time: an open document as it is now,
//! with its edits, and any other as its file says, read and parsed again only when its length or time of change
//! does. A read opens nothing and writes no sidecar.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use bevy_reflect::{PartialReflect, ReflectRef};
use sapphire_assets::AssetId;
use sapphire_document::walk::{self, Shape};
use sapphire_document::{Kind, PropertyPath, Step};
use sapphire_editor_script::{EditorVm, Host, Key, Limits, Listed, Read, ScriptError};

use super::Editor;
use crate::commands::Command;

impl Editor {
    /// Runs the editor script at `path` (a `.edit.luau`) with its own VM and the default limits. Relative paths
    /// it names, in commands and reads, are from its folder. An error names the script's file and, where the VM
    /// knows it, the line.
    pub fn run_luau(&mut self, path: &Path) -> Result<(), String> {
        let source = std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let vm = EditorVm::new(Limits::default()).map_err(|error| format!("{}: {error}", path.display()))?;
        let folder = path.parent().unwrap_or(Path::new("")).to_owned();
        let mut host = ScriptHost::new(self, folder);
        vm.run(&path.display().to_string(), &source, &mut host).map_err(|error| match error {
            ScriptError::Vm(_) => format!("{}: {error}", path.display()),
            _ => error.to_string(),
        })
    }
}

/// The editor, as a script sees it.
struct ScriptHost<'e> {
    editor: &'e mut Editor,
    /// Where relative paths start: the script's folder.
    folder: PathBuf,
    /// The set's gesture count ([`sapphire_document::DocumentSet::gestures`]) as the step under way began it, if
    /// one is under way.
    stepping: Option<u64>,
    /// Documents read from their files, by path.
    read: HashMap<PathBuf, Kept>,
    /// Each open document's path as the file system has it, by the path it's open at: found once, not each read.
    canonical: HashMap<PathBuf, Option<PathBuf>>,
}

/// A document read from its file, kept while its file's length and time of change stay as they were.
struct Kept {
    modified: Option<SystemTime>,
    len: u64,
    value: Box<dyn PartialReflect>,
}

impl Drop for ScriptHost<'_> {
    /// A step still under way when the host goes, which only a panic unwinding past the script leaves, is taken
    /// back, so the editor never keeps half a step's gesture open for the next edit to join.
    fn drop(&mut self) {
        if self.stepping.take().is_none() {
            return;
        }
        if std::thread::panicking() {
            // The set's own cancel, alone: a whole command dispatched mid-unwind could panic again, which aborts.
            // A panic in a command's handler leaves `Editor::run`'s depth raised, and that stays as it is: the
            // command line, the one caller, exits after a panic.
            self.editor.documents.cancel_gesture();
        } else {
            self.cancel_step();
        }
    }
}

/// Where a script's document is.
enum Source {
    Open(AssetId),
    File(PathBuf, Kind),
}

impl<'e> ScriptHost<'e> {
    fn new(editor: &'e mut Editor, folder: PathBuf) -> Self {
        Self { editor, folder, stepping: None, read: HashMap::new(), canonical: HashMap::new() }
    }

    /// The document a script names, by its path or its ID.
    fn source(&mut self, document: &str) -> Result<Source, String> {
        let documents = &self.editor.documents;
        let known = &mut self.canonical;
        let path = match document.parse::<AssetId>() {
            Ok(id) if documents.any(id).is_some() => return Ok(Source::Open(id)),
            Ok(id) => documents
                .sidecars()
                .source_of(id)
                .ok_or_else(|| format!("no document under the editor's roots has the ID {id}"))?,
            Err(_) => {
                let path = Path::new(document);
                std::path::absolute(self.folder.join(path)).unwrap_or_else(|_| path.to_owned())
            }
        };
        let canonical = path.canonicalize().ok();
        let open = documents.ids().find(|id| {
            documents.path(*id).is_some_and(|open| {
                open == path
                    || (canonical.is_some()
                        && *known.entry(open.to_owned()).or_insert_with(|| open.canonicalize().ok())
                            == canonical)
            })
        });
        if let Some(id) = open {
            return match documents.any(id) {
                Some(_) => Ok(Source::Open(id)),
                None => Err(format!("{}: a binary document, which a script can't read", path.display())),
            };
        }
        match Kind::of(&path) {
            Some(kind) => Ok(Source::File(path, kind)),
            None => Err(Kind::why_none(&path, || {
                std::fs::read_to_string(&path).map_err(|error| error.to_string())
            })),
        }
    }

    /// What's at `path` in `document`, given to `answer`, or why there's nothing. A refusal names the document.
    fn at<R>(
        &mut self,
        document: &str,
        path: &str,
        answer: impl FnOnce(&dyn PartialReflect) -> Result<R, String>,
    ) -> Result<R, String> {
        let property: PropertyPath =
            path.parse().map_err(|error| format!("`{path}` isn't a path: {error}"))?;
        let (name, root) = match self.source(document)? {
            Source::Open(id) => {
                let documents = &self.editor.documents;
                let name =
                    documents.path(id).map_or_else(|| id.to_string(), |path| path.display().to_string());
                let root = documents.any(id).and_then(|open| open.value_reflect()).ok_or_else(|| {
                    format!("{name}: its text doesn't read as its kind now, so there's nothing to read")
                })?;
                return answer(walk::get(root, &property).map_err(|error| format!("{name}: {error}"))?)
                    .map_err(|why| format!("{name}: `{path}` {why}"));
            }
            Source::File(file, kind) => {
                let name = file.display().to_string();
                let meta = std::fs::metadata(&file).map_err(|error| format!("{name}: {error}"))?;
                let (modified, len) = (meta.modified().ok(), meta.len());
                let stale = self.read.get(&file).is_none_or(|kept| {
                    kept.modified.is_none() || kept.modified != modified || kept.len != len
                });
                if stale {
                    let text = std::fs::read_to_string(&file).map_err(|error| format!("{name}: {error}"))?;
                    let value = kind.value(&text).ok_or_else(|| match kind.read(&text) {
                        Err(why) => format!("{name}: {why}"),
                        Ok(_) => format!("{name}: doesn't read as {}", kind.title()),
                    })?;
                    self.read.insert(file.clone(), Kept { modified, len, value });
                }
                let root = &*self.read.get(&file).expect("just read").value;
                (name, root)
            }
        };
        answer(walk::get(root, &property).map_err(|error| format!("{name}: {error}"))?)
            .map_err(|why| format!("{name}: `{path}` {why}"))
    }
}

impl ScriptHost<'_> {
    /// Whether the step under way is still the gesture it began, if one is: a command that ended it, or ended it
    /// and began another (a grab does), is refused after the fact, since what the step did before it is a step of
    /// its own now. Each command a step can't hold is refused before it runs ([`ends_a_step`]); this catches any
    /// that list misses.
    fn step_held(&self) -> Result<(), String> {
        let documents = &self.editor.documents;
        match self.stepping {
            Some(began) if !documents.in_gesture() || documents.gestures() != began => {
                Err("it ended the step under way: what the step did before it is a step of its own now"
                    .to_owned())
            }
            _ => Ok(()),
        }
    }
}

impl Host for ScriptHost<'_> {
    fn run(&mut self, text: &str) -> Result<(), String> {
        let mut command = Command::parse(text).map_err(|error| format!("isn't a command: {error}"))?;
        command.name_from(&self.folder);
        // Only commands write files, so what was read from one may be stale after any of them.
        self.read.clear();
        if matches!(command, Command::Begin(_) | Command::End | Command::Cancel) {
            return Err(format!("{} is `editor.step`'s: a script makes a step with it", command.name()));
        }
        if matches!(command, Command::Grab { .. } | Command::DragTo { .. }) {
            return Err(format!(
                "{} is a pointer's, whose drag only `End` or `Cancel` lets go of: a script moves things by \
                 `SetProperty`",
                command.name()
            ));
        }
        if matches!(
            command,
            Command::BrushDown { .. } | Command::BrushTo { .. } | Command::BrushUp | Command::BrushCancel
        ) {
            return Err(format!(
                "{} is a pointer's, a stroke of the brush: a script strokes terrain by `TerrainEdit` and foliage \
                 by `FoliageStroke`",
                command.name()
            ));
        }
        if self.stepping.is_some() && ends_a_step(&command) {
            return Err(format!(
                "{} would end the step under way: run it after the step's function",
                command.name()
            ));
        }
        let ran = self.editor.run(command).and_then(|()| self.editor.settle_game());
        self.step_held()?;
        ran
    }

    fn get(&mut self, document: &str, path: &str) -> Result<Read, String> {
        self.at(document, path, scalar)
    }

    fn keys(&mut self, document: &str, path: &str) -> Result<Vec<Key>, String> {
        self.at(document, path, keys)
    }

    fn documents(&mut self, kind: &str) -> Result<Vec<Listed>, String> {
        let Some(kind) = Kind::ALL.into_iter().find(|known| format!("{known:?}") == kind) else {
            let known: Vec<String> = Kind::ALL.iter().map(|known| format!("{known:?}")).collect();
            return Err(format!("no kind of document `{kind}`: one of {}", known.join(", ")));
        };
        // A look at the roots as they are now, as the poll takes one, but never mid-step, as the poll never does
        // mid-gesture: what it notices can close or re-key a document the step has edited.
        if self.stepping.is_none() {
            match self.editor.documents.rescan() {
                Ok(noticed) => self.editor.say_noticed(noticed),
                Err(error) => tracing::warn!(%error, "couldn't look at what's under the roots"),
            }
        }
        let documents = &self.editor.documents;
        let sidecars = documents.sidecars();
        let ids: HashMap<PathBuf, AssetId> = sidecars.assets().collect();
        let mut listed: BTreeMap<PathBuf, Option<AssetId>> = sidecars
            .documents()
            .filter(|(_, of)| *of == kind)
            .map(|(path, _)| (path.to_owned(), ids.get(path).copied()))
            .collect();
        for id in documents.ids() {
            let (Some(path), Some(open)) = (documents.path(id), documents.any(id)) else { continue };
            if Kind::of_text(path, || Some(open.text().to_owned())) == Some(kind) {
                listed.insert(path.to_owned(), Some(id));
            }
        }
        Ok(listed
            .into_iter()
            .map(|(path, id)| Listed { path: path.display().to_string(), id: id.map(|id| id.to_string()) })
            .collect())
    }

    fn begin_step(&mut self, label: &str) -> Result<(), String> {
        self.editor
            .run(Command::Begin(label.to_owned()))
            .map_err(|why| format!("a step can't begin: {why}: open a document first"))?;
        self.stepping = Some(self.editor.documents.gestures());
        Ok(())
    }

    fn end_step(&mut self) -> Result<(), String> {
        self.stepping = None;
        self.editor.run(Command::End)
    }

    fn cancel_step(&mut self) {
        self.stepping = None;
        if let Err(why) = self.editor.run(Command::Cancel) {
            tracing::warn!(%why, "a script's step wasn't taken back");
        }
    }
}

/// Commands that end the gesture or write files that cancelling it can't restore.
fn ends_a_step(command: &Command) -> bool {
    matches!(
        command,
        Command::Begin(_)
            | Command::End
            | Command::Cancel
            // A pass with no button down lets go of any gesture.
            | Command::Idle { .. }
            | Command::New { .. }
            | Command::NewAs { .. }
            | Command::Undo
            | Command::Redo
            | Command::Save
            | Command::SaveAndPush
            | Command::SaveAll
            | Command::Close
            | Command::SaveAndClose
            | Command::CloseWithoutSaving
            | Command::Quit
            | Command::SaveAndQuit
            | Command::QuitWithoutSaving
            | Command::TakeTile(_)
            | Command::KeepTile(_)
            | Command::TakeFile
            | Command::MineOnTop
            | Command::KeepMine
            | Command::Recover(_)
            | Command::RecoverOffer(_)
            | Command::DropRecovered(_)
            | Command::DropRecoveredOffer(_)
            | Command::MigrateZone
            | Command::Grab { .. }
            | Command::DragTo { .. }
    )
}

/// A leaf as Luau has it: an `Option` as nil or what it holds, an enum as its variant's name (its values are
/// read by their own paths), a number, a string or an ID.
fn scalar(value: &dyn PartialReflect) -> Result<Read, String> {
    let value = walk::through(value);
    if walk::is_option(value) {
        return match value.reflect_ref() {
            ReflectRef::Enum(option) => option.field_at(0).map_or(Ok(Read::Nil), scalar),
            _ => Ok(Read::Nil),
        };
    }
    if let Some(number) = value.try_downcast_ref::<f64>() {
        return Ok(Read::Number(*number));
    }
    if let Some(number) = value.try_downcast_ref::<f32>() {
        return Ok(Read::Number(widened(*number)));
    }
    macro_rules! exact {
        ($($kind:ty),*) => {
            $(if let Some(number) = value.try_downcast_ref::<$kind>() {
                return Ok(Read::Number(f64::from(*number)));
            })*
        };
    }
    exact!(i8, i16, i32, u8, u16, u32);
    macro_rules! wide {
        ($($kind:ty),*) => {
            $(if let Some(number) = value.try_downcast_ref::<$kind>() {
                return Ok(integer(i128::try_from(*number).expect("64 bits fit 128")));
            })*
        };
    }
    wide!(i64, isize, u64, usize);
    if let Some(on) = value.try_downcast_ref::<bool>() {
        return Ok(Read::Bool(*on));
    }
    if let Some(text) = value.try_downcast_ref::<String>() {
        return Ok(Read::Text(text.clone()));
    }
    if let Some(id) = value.try_downcast_ref::<AssetId>() {
        return Ok(Read::Text(id.to_string()));
    }
    if let Some(variant) = walk::variant(value) {
        return Ok(Read::Text(variant.to_owned()));
    }
    match walk::shape(value) {
        Shape::Fields(_) => Err("has fields: `editor.keys` lists them".to_owned()),
        Shape::Items(_) => Err("is a list: `editor.keys` lists its entries".to_owned()),
        Shape::Leaf => Err(format!(
            "holds a {}, which a script can't read",
            value.get_represented_type_info().map_or("value of no known type", |info| info.type_path())
        )),
    }
}

/// An `f32` as the `f64` of its shortest decimal, `1.2` as `1.2` rather than `1.2000000476837158`: what a script
/// that reads it and writes it back writes, so the file says what it said.
fn widened(number: f32) -> f64 {
    if !number.is_finite() {
        return f64::from(number);
    }
    number.to_string().parse().unwrap_or_else(|_| f64::from(number))
}

/// The most a Luau number holds of every integer up to: 2^53.
const EXACT: i128 = 1 << 53;

/// A 64-bit integer as a Luau number where one holds it exactly, else as its decimal text, so a seed or a hash
/// past 2^53 is never read back rounded to another.
fn integer(number: i128) -> Read {
    if (-EXACT..=EXACT).contains(&number) {
        #[allow(clippy::cast_precision_loss, reason = "within 2^53, exact")]
        let exact = number as f64;
        return Read::Number(exact);
    }
    Read::Text(number.to_string())
}

/// The keys under a value: a list's entries by ID or name where one has its own and else by place, a struct's
/// fields, a tuple's places; an `Option`'s are what it holds (a path steps into it with `?`).
fn keys(value: &dyn PartialReflect) -> Result<Vec<Key>, String> {
    let value = walk::through(value);
    if walk::is_option(value) {
        return match value.reflect_ref() {
            ReflectRef::Enum(option) => option.field_at(0).map_or(Ok(Vec::new()), keys),
            _ => Ok(Vec::new()),
        };
    }
    if let ReflectRef::List(list) = value.reflect_ref() {
        return Ok((0..list.len())
            .map(|at| match walk::step_to_entry(list, at) {
                Step::Key(name) => Key::Name(name),
                _ => Key::Index(at),
            })
            .collect());
    }
    match walk::shape(value) {
        Shape::Fields(fields) => {
            Ok(fields.into_iter().map(|field| Key::Name(field.name.into_owned())).collect())
        }
        Shape::Items(items) => Ok((0..items.len()).map(Key::Index).collect()),
        Shape::Leaf => Err("holds a value, with no keys: `editor.get` reads it".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_read_as_luau_values_and_lists_by_their_keys() {
        let text = include_str!("../../../../content/zones/lantern_ward/court.encounter.ron");
        let encounter = Kind::Encounter.value(text).expect("the court's encounter reads");
        let at = |path: &str| walk::get(&*encounter, &path.parse().expect("a path")).expect(path);
        assert_eq!(scalar(at("starts_on")), Ok(Read::Text("court_entered".to_owned())));
        assert_eq!(scalar(at("tokens")), Ok(Read::Number(2.0)));
        assert_eq!(scalar(at("waves[1].when")), Ok(Read::Text("Remaining".to_owned())));
        assert_eq!(scalar(at("waves[1].when[0]")), Ok(Read::Number(1.0)));
        assert_eq!(scalar(at("waves[0].spawners[2]")), Ok(Read::Text("court_spawn_b".to_owned())));
        assert!(scalar(at("waves")).is_err());
        assert_eq!(keys(at("waves")), Ok(vec![Key::Index(0), Key::Index(1)]));
        assert_eq!(keys(at("waves[1].spawners")), Ok(vec![Key::Index(0), Key::Index(1)]));
        let fields = keys(at("waves[0]")).expect("fields");
        assert!(fields.contains(&Key::Name("spawners".to_owned())), "{fields:?}");
        assert!(keys(at("tokens")).is_err());

        let text = include_str!("../../../../content/zones/lantern_ward/lantern_ward.zone.ron");
        let zone = Kind::Zone.value(text).expect("the ward reads");
        let spawners =
            keys(walk::get(&*zone, &"spawners".parse().expect("a path")).expect("spawners")).expect("named");
        assert_eq!(spawners.first(), Some(&Key::Name("player_start".to_owned())));
        assert_eq!(spawners.last(), Some(&Key::Name("boss".to_owned())));
        let encounter = walk::get(&*zone, &"encounters[2]".parse().expect("a path")).expect("an ID");
        assert_eq!(scalar(encounter), Ok(Read::Text("3e7d6965-beed-4aee-86c8-ea292239a816".to_owned())));
        let probes = walk::get(&*zone, &"probes".parse().expect("a path")).expect("an option");
        assert_eq!(scalar(probes), Ok(Read::Text("c5472ef5-bd92-5f9f-98d8-cc2a6e5f3f7a".to_owned())));
    }

    /// An `f32` reads as its shortest decimal, so a script that writes it back writes what the file said; an
    /// integer a Luau number can't hold exactly reads as its decimal text, never as another number.
    #[test]
    fn numbers_read_as_the_file_spells_them_and_never_rounded_to_another() {
        assert_eq!(scalar(&1.2_f32), Ok(Read::Number(1.2)));
        assert_eq!(scalar(&-0.1_f32), Ok(Read::Number(-0.1)));
        assert_eq!(scalar(&f32::INFINITY), Ok(Read::Number(f64::INFINITY)));
        assert_eq!(scalar(&(1_u64 << 53)), Ok(Read::Number(9_007_199_254_740_992.0)));
        assert_eq!(scalar(&((1_u64 << 53) + 1)), Ok(Read::Text("9007199254740993".to_owned())));
        assert_eq!(scalar(&u64::MAX), Ok(Read::Text("18446744073709551615".to_owned())));
        assert_eq!(scalar(&i64::MIN), Ok(Read::Text("-9223372036854775808".to_owned())));
        assert_eq!(scalar(&-7_i64), Ok(Read::Number(-7.0)));
        assert_eq!(scalar(&7_usize), Ok(Read::Number(7.0)));
        assert_eq!(scalar(&-3_i32), Ok(Read::Number(-3.0)));
    }

    /// A copy of the Lantern Ward's zone, with an ID of its own, in a folder of its own, and an editor on it.
    struct Copy {
        dir: PathBuf,
        zone: PathBuf,
    }

    impl Copy {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("sapphire_editor_luau_host_{name}_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("a temp dir");
            let zone = dir.join("lantern_ward.zone.ron");
            std::fs::write(
                &zone,
                include_str!("../../../../content/zones/lantern_ward/lantern_ward.zone.ron"),
            )
            .expect("a copy");
            let id = sapphire_document::identity::new_id().expect("an ID");
            std::fs::write(
                sapphire_document::identity::sidecar_path(&zone),
                sapphire_document::identity::sidecar_text(id, Some("Zone(())")),
            )
            .expect("its sidecar");
            Self { dir, zone }
        }

        fn editor(&self) -> Editor {
            Editor::new(crate::Options {
                file: Some(self.zone.clone()),
                content: Some(self.dir.join("no cook here")),
                link: Some("127.0.0.1:9".parse().expect("an address")),
                pipeline: None,
                game: None,
            })
        }

        fn text(&self) -> String {
            std::fs::read_to_string(&self.zone).expect("the zone")
        }
    }

    impl Drop for Copy {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    const RENAME: &str = r#"SetProperty(path: "spawners[\"boss\"].name", value: "\"court_dais\"")"#;

    /// A command that ends the step's gesture and begins another, as a grab would, is caught by the set's gesture
    /// count though `in_gesture` still holds; `Begin`, `End` and `Cancel` are refused through `editor.run`, and so
    /// are a pointer's `Grab` and `DragTo`, in a step or out.
    #[test]
    fn a_command_that_ends_the_step_and_begins_another_gesture_raises() {
        let copy = Copy::new("serial");
        let mut editor = copy.editor();
        let mut host = ScriptHost::new(&mut editor, copy.dir.clone());
        for command in [r#"Begin("mine")"#, "End", "Cancel"] {
            let error = host.run(command).expect_err(command);
            assert!(error.contains("is `editor.step`'s"), "{error}");
        }
        for command in [
            "Grab(handle: Move(X), from: (0.0, 10.0, 0.0), toward: (0.0, -1.0, 0.0))",
            "DragTo(from: (0.0, 10.0, 0.0), toward: (0.0, -1.0, 0.0))",
        ] {
            let error = host.run(command).expect_err(command);
            assert!(error.contains("is a pointer's") && error.contains("`SetProperty`"), "{error}");
        }
        host.begin_step("rename").expect("a step");
        host.run(RENAME).expect("an edit");
        // What an unlisted command that begins a gesture of its own would do.
        host.editor.documents.begin_gesture("a grab's own");
        assert!(host.editor.documents.in_gesture());
        let zone = format!("Open({:?})", copy.zone.display().to_string());
        let error = host.run(&zone).expect_err("the step was ended");
        assert!(error.contains("it ended the step under way"), "{error}");
        host.cancel_step();
    }

    #[test]
    fn a_script_step_cannot_make_files_it_cannot_roll_back() {
        let copy = Copy::new("creation");
        let mut editor = copy.editor();
        let vm = EditorVm::new(Limits::default()).expect("a VM");
        let mut host = ScriptHost::new(&mut editor, copy.dir.clone());
        for command in [
            r#"New(kind: Zone, path: "new.zone.ron")"#,
            r#"NewAs(kind: Zone, path: "new.zone.ron", id: "bd4875b9-430b-47f7-83b3-72e646d71883")"#,
        ] {
            let script = format!(
                "editor.step(\"rename\", function() editor.run({RENAME:?}) editor.run({command:?}) end)"
            );
            let error = vm.run("make.edit.luau", &script, &mut host).expect_err("a creation").to_string();
            let name = command.split('(').next().expect("a command name");
            assert!(error.contains(&format!("{name} would end the step")), "{error}");
            assert!(host.editor.documents().dirty().is_empty());
            assert!(!copy.dir.join("new.zone.ron").exists());
            assert!(!copy.dir.join("new.zone.ron.meta").exists());
        }
        host.begin_step("another").expect("a new step");
        host.run(RENAME).expect("the same edit");
        host.end_step().expect("the step can finish");
        host.run(r#"New(kind: Zone, path: "new.zone.ron")"#).expect("creation outside a step");
        assert!(copy.dir.join("new.zone.ron").exists());
    }

    /// The editor's script host with a binding made to panic: `Panic` panics in the host, before any command
    /// runs, so it models a panic between the VM and the editor, not one inside a command's handler.
    struct Panicking<'h, 'e>(&'h mut ScriptHost<'e>);

    impl Host for Panicking<'_, '_> {
        fn run(&mut self, command: &str) -> Result<(), String> {
            assert_ne!(command, "Panic", "a binding made to panic, as asked");
            self.0.run(command)
        }
        fn get(&mut self, document: &str, path: &str) -> Result<Read, String> {
            self.0.get(document, path)
        }
        fn keys(&mut self, document: &str, path: &str) -> Result<Vec<Key>, String> {
            self.0.keys(document, path)
        }
        fn documents(&mut self, kind: &str) -> Result<Vec<Listed>, String> {
            self.0.documents(kind)
        }
        fn begin_step(&mut self, label: &str) -> Result<(), String> {
            self.0.begin_step(label)
        }
        fn end_step(&mut self) -> Result<(), String> {
            self.0.end_step()
        }
        fn cancel_step(&mut self) {
            self.0.cancel_step();
        }
    }

    /// A panic inside a step goes past the script's `pcall`, so its save never runs, and the host's drop takes
    /// the step back: no gesture left open, nothing unsaved, the file as it was.
    #[test]
    fn a_panic_in_a_step_leaves_no_gesture_open_and_saves_nothing() {
        let copy = Copy::new("panic");
        let before = copy.text();
        let mut editor = copy.editor();
        let script = format!(
            "local ok = pcall(editor.step, \"rename\", function()\n    editor.run({RENAME:?})\n    \
             editor.run(\"Panic\")\nend)\neditor.run(\"SaveAll\")\n"
        );
        let vm = EditorVm::new(Limits::default()).expect("a VM");
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut host = ScriptHost::new(&mut editor, copy.dir.clone());
            vm.run("panic.edit.luau", &script, &mut Panicking(&mut host))
        }));
        assert!(panicked.is_err(), "the panic went past the pcall: {panicked:?}");
        assert!(!editor.documents.in_gesture(), "the step was taken back");
        assert!(editor.documents().dirty().is_empty(), "nothing unsaved");
        assert_eq!(copy.text(), before, "nothing saved");
    }
}
