//! The files an OS leaves in a folder someone opens. The cook's release check and the packaging share this source,
//! since `xtask` doesn't build the pipeline: what one passes over, the other mustn't ship.

use std::path::Path;

/// Finder's view of a folder, and Explorer's thumbnails and view.
const NAMES: [&str; 3] = [".DS_Store", "Thumbs.db", "desktop.ini"];

/// Whether `path` is a file of exactly one of those names.
pub(crate) fn is_os_litter(path: &Path) -> bool {
    path.file_name().is_some_and(|name| NAMES.iter().any(|litter| name == *litter)) && path.is_file()
}
