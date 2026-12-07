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
//! which, so that one's step is taken back first ([`browse::where_used`]). It's refused too while the file or the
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

use super::{Editor, Notice};
use crate::browse;

/// A document `New` made this session.
#[derive(Debug)]
pub(super) struct Made {
    id: AssetId,
    /// What it held as it was made.
    bytes: Vec<u8>,
    /// The folder made for it, if one was.
    folder: Option<PathBuf>,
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
        // Only the first folder down that wasn't there is kept: undo removes each empty folder from the file's up
        // to it.
        let folder = parent.ancestors().take_while(|folder| !folder.exists()).last().map(Path::to_owned);
        if let Err(error) = fs::create_dir_all(parent) {
            self.refuse(format!("{}: {error}", parent.display()));
            return;
        }
        self.add_roots_around(&path, true);
        let made = kind.create(&mut self.documents, &path, id);
        let made = match made {
            Ok(made) => made,
            Err(error) => {
                if let Some(folder) = &folder {
                    let _ = fs::remove_dir_all(folder);
                }
                self.refuse(error.to_string());
                return;
            }
        };
        if id.is_none() {
            self.drawn_asset = Some(made);
        }
        let bytes = self.documents.file(made).map(|file| file.bytes().to_vec()).unwrap_or_default();
        self.made.push(Made { id: made, bytes, folder });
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
        let users = browse::where_used(id, &self.documents, None);
        if let Some(user) = users.iter().find(|user| user.names) {
            let named = user.path.file_name().unwrap_or(user.path.as_os_str()).to_string_lossy();
            self.refuse(format!("{named} names {name}: take that back first"));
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
                if let Some(folder) = made.folder {
                    remove_empty_folders(&path, &folder);
                }
                self.close(id);
                self.refresh_problems();
                self.say(Notice { text: format!("took back making {name}: it's deleted"), trouble: false });
            }
            Err(error) => self.refuse(error.to_string()),
        }
    }

    /// Forgets that `New` made `id`, as it closes.
    pub(super) fn forget_made(&mut self, id: AssetId) {
        self.made.retain(|made| made.id != id);
    }
}

/// Removes each folder from `path`'s up to `top`, while it's empty: the chain `New` made, as far as nothing else
/// came to be in it.
fn remove_empty_folders(path: &Path, top: &Path) {
    for folder in path.ancestors().skip(1) {
        if !folder.starts_with(top) || fs::remove_dir(folder).is_err() {
            return;
        }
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
