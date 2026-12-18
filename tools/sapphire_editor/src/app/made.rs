//! Making a new document (M6 T21): [`Command::New`] writes a blank document of a kind ([`Kind::blank`]) and its
//! sidecar, through a temporary, and opens it, so a session or a script can start a zone, its colliders, its
//! encounter and the scenario it plays in from nothing. It's refused for a path anything's at (a file, or a sidecar
//! waiting for one), a name that isn't the kind's and a kind whose blank its own reading refuses. A folder that
//! isn't there is made.
//!
//! **Undo.** The making is the document's first step: an undo with nothing left in its history closes it and
//! deletes its file and its sidecar, and the folders `New` made for it if they're empty now. History is each
//! document's own, so another document can still name its ID when its own history is spent (a zone its
//! colliders): the undo is refused while any document under the roots, open or on disk, names the ID, saying
//! which, so the unlink can be saved first. It's refused too while the file or the
//! document holds anything but what `New` wrote (a save of edits since, or an edit taken from disk): saved back
//! to the blank, the next undo deletes it.
//! A redo doesn't make it again. A document closed stops being one `New` made, so opening it again never offers
//! its deletion.
//!
//! A session records a `New` as [`Command::NewAs`] with the ID it drew, so its replay makes the same sidecar,
//! and a script names its documents' IDs, so a zone can name its colliders before they're there.
//!
//! [`Command::New`]: crate::commands::Command::New
//! [`Command::NewAs`]: crate::commands::Command::NewAs

use std::fs;
use std::path::{Path, PathBuf};

use sapphire_assets::AssetId;
use sapphire_document::Kind;
use sapphire_document::identity::Sidecars;

use super::{Editor, Notice};

/// A document `New` made this session.
#[derive(Debug)]
pub(super) struct Made {
    id: AssetId,
    /// What it held as it was made.
    bytes: Vec<u8>,
    /// Each ancestor made by a creation in this session, deepest first.
    folders: Vec<PathBuf>,
}

impl Editor {
    /// Makes a new document of `kind` at `path`, blank, with its sidecar's ID `id` or a fresh one, and goes to it:
    /// what [`Command::New`](crate::commands::Command::New) and `NewAs` do (see the [module docs](self)).
    pub(super) fn new_document(&mut self, kind: Kind, path: &Path, id: Option<AssetId>) {
        if !self.take_typed() {
            self.refuse("nothing's made until what's being typed is fixed or dropped");
            return;
        }
        let path = tidy(&std::path::absolute(path).unwrap_or_else(|_| path.to_owned()));
        let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) else {
            self.refuse(format!("{} isn't a file's path", path.display()));
            return;
        };
        let mut folders = Vec::new();
        let missing: Vec<_> = parent.ancestors().take_while(|folder| !folder.exists()).collect();
        for folder in missing.into_iter().rev() {
            match fs::create_dir(folder) {
                Ok(()) => folders.push(folder.to_owned()),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && folder.is_dir() => {}
                Err(error) => {
                    remove_empty_folders(folders.iter().rev());
                    self.refuse(format!("{}: {error}", folder.display()));
                    return;
                }
            }
        }
        folders.reverse();
        let roots = self.documents.roots().to_owned();
        self.add_roots_around(&path, true);
        let made = kind.create(&mut self.documents, &path, id);
        let made = match made {
            Ok(made) => made,
            Err(error) => {
                remove_empty_folders(&folders);
                if self.documents.roots() != roots {
                    self.documents.set_roots(roots);
                    if let Err(why) = self.documents.rescan() {
                        self.refuse(format!("{error}, and the previous roots couldn't be rescanned: {why}"));
                        return;
                    }
                }
                self.refuse(error.to_string());
                return;
            }
        };
        if id.is_none() {
            self.drawn_asset = Some(made);
        }
        let bytes = self.documents.file(made).map(|file| file.bytes().to_vec()).unwrap_or_default();
        // Another creation may be undone first. Share only the folders we actually created.
        folders.extend(
            parent
                .ancestors()
                .filter(|&folder| self.made.iter().any(|made| made.folders.iter().any(|ours| ours == folder)))
                .map(Path::to_owned),
        );
        self.made.push(Made { id: made, bytes, folders });
        self.opened(made, &path, kind);
        let name = path.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        self.say(Notice { text: format!("made {name}"), trouble: false });
    }

    /// Whether `New` made the document `id` this session, and it hasn't been closed since.
    pub(super) fn was_made(&self, id: AssetId) -> bool {
        self.made.iter().any(|made| made.id == id)
    }

    /// Takes back the making of `id`: closes it and deletes its file, its sidecar and the folder made for it, if
    /// they hold only what `New` wrote (see the [module docs](self)).
    pub(super) fn unmake(&mut self, id: AssetId) {
        let Some(at) = self.made.iter().position(|made| made.id == id) else { return };
        let (Some(file), Some(path)) = (self.documents.file(id), self.documents.path(id).map(Path::to_owned))
        else {
            return;
        };
        let name = path.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        if let Err(why) = self.check_unused(id, &path) {
            self.refuse(why);
            return;
        }
        let wrote = &self.made[at].bytes;
        if file.bytes() != wrote.as_slice() {
            self.refuse(format!("{name} isn't as it was made, with nothing left to undo: it stays"));
            return;
        }
        if fs::read(&path).ok().as_deref() != Some(wrote.as_slice()) {
            self.refuse(format!(
                "{name} is saved with edits: save it as it was made to take its making back"
            ));
            return;
        }
        match self.documents.delete(id) {
            Ok(()) => {
                let made = self.made.remove(at);
                remove_empty_folders(&made.folders);
                self.close(id);
                self.refresh_problems();
                self.say(Notice { text: format!("took back making {name}: it's deleted"), trouble: false });
            }
            Err(error) => self.refuse(error.to_string()),
        }
    }

    /// Unlike the browser, destructive undo must check both versions of an open file. A fresh scan
    /// sees dependencies added since the last poll without refreshing away any open document.
    fn check_unused(&self, id: AssetId, target: &Path) -> Result<(), String> {
        let inventory = Sidecars::scan(self.documents.roots()).map_err(|error| error.to_string())?;
        let spelled = id.to_string();
        let layer = Kind::of(target) == Some(Kind::ZoneLayer);
        let name = target.file_name().unwrap_or_default().to_string_lossy();
        let mut uses = std::collections::BTreeSet::new();
        let mut check = |path: &Path, kind: Option<Kind>, text: &str| -> Result<(), String> {
            let named = text.to_ascii_lowercase().contains(&spelled)
                || crate::browse::escaped_id(text, &spelled)
                    .map_err(|why| format!("{}: {why}", path.display()))?
                || names_path(path, kind, text, target, layer)
                    .map_err(|why| format!("{}: {why}", path.display()))?;
            if named {
                uses.insert(format!("{} names {name}", path.display()));
            }
            Ok(())
        };
        for open in self.documents.ids().filter(|open| *open != id) {
            if let (Some(path), Some(file)) = (self.documents.path(open), self.documents.any(open)) {
                check(path, Kind::of(path), file.text())?;
            }
        }
        for (path, kind) in inventory.documents().filter(|(path, _)| *path != target) {
            let text = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
            check(path, Some(kind), &text)?;
        }
        if uses.is_empty() {
            Ok(())
        } else {
            let why = uses.into_iter().collect::<Vec<_>>().join(", ");
            Err(format!("{why}: remove the references and save first"))
        }
    }

    /// Forgets that `New` made `id`, as it closes.
    pub(super) fn forget_made(&mut self, id: AssetId) {
        self.made.retain(|made| made.id != id);
    }
}

/// Some references are paths, relative to the zone for layers and to the repository for scenarios.
fn names_path(
    path: &Path,
    kind: Option<Kind>,
    text: &str,
    target: &Path,
    layer: bool,
) -> Result<bool, String> {
    let same = |at: PathBuf| {
        tidy(&at) == target || matches!((at.canonicalize(), target.canonicalize()), (Ok(a), Ok(b)) if a == b)
    };
    match kind {
        Some(Kind::Zone) if layer => {
            let zone = sapphire_zone::ZoneDocument::from_ron(text).map_err(|error| error.to_string())?;
            let folder = path.parent().unwrap_or(Path::new(""));
            Ok(zone.layers.iter().any(|named| same(folder.join(named))))
        }
        Some(Kind::Scenario) => {
            let Some(root) = super::repository_around(path) else { return Ok(false) };
            let scenario: sapphire_gameplay::replay::document::ScenarioDocument =
                sapphire_serialize::from_ron(text).map_err(|error| error.to_string())?;
            Ok(scenario
                .zone
                .iter()
                .chain([&scenario.colliders])
                .chain(&scenario.encounters)
                .chain(&scenario.moves)
                .chain(&scenario.shelf)
                .chain(&scenario.timelines)
                .chain(&scenario.dialogues)
                .any(|name| same(root.join(name))))
        }
        _ => Ok(false),
    }
}

/// A folder is only removed if still empty. A sibling file, including one made externally, stays.
fn remove_empty_folders<'a>(folders: impl IntoIterator<Item = &'a PathBuf>) {
    for folder in folders {
        let _ = fs::remove_dir(folder);
    }
}

/// `path` with each `.` dropped and each `..` taking off the name before it, as a script's paths from its own
/// folder have them (`../../../content/…`): the document set knows a file by one path.
fn tidy(path: &Path) -> PathBuf {
    let mut tidied = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir if tidied.file_name().is_some() => {
                tidied.pop();
            }
            other => tidied.push(other),
        }
    }
    tidied
}
