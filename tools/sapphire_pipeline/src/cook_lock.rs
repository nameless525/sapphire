//! The locks a cook holds while it runs, so two cooks into one folder take turns (M6 Z3).
//!
//! - **The packs' lock** is `<packs>.lock`, beside the folder. `cargo xtask content`, its benches and the editor take
//!   it for longer than the cook they run, and pass `--lock-held` so the cook doesn't wait for them.
//! - **The output's lock** is [`OUTPUT_LOCK`], inside the folder the cook writes its files to: wherever a cook can
//!   write those it can write this, also for `--out .` or a folder whose parent is read-only. Only a cook takes it, and
//!   every cook does, so `--lock-held` is no word on it. It's hidden and no asset's kind, so no scan, index, packer or
//!   clean-up of the folder's stale files takes it for a product.
//!
//! **A cook never waits for itself:** a lock is known by the file it opens, with links and `.` or `..` followed, and
//! one the cook or its caller holds isn't taken again. The packs' is taken first and the output's last, by every cook,
//! so no two wait for each other.
//!
//! **A lock that can't be made stops no cook** (a packs folder beside which nothing may be written, a file system with
//! no locks): the cook says so and goes on, as it did before there were locks.

use std::fs::File;
use std::path::{Path, PathBuf};

use crate::generators::take_lock;

/// The output's lock, in the folder of a cook's cooked files.
pub const OUTPUT_LOCK: &str = ".cook.lock";

/// The locks of the folders a cook writes, held until dropped.
#[derive(Debug)]
pub struct CookLocks {
    files: Vec<File>,
}

impl CookLocks {
    /// Takes the locks of a cook into `out` and `packs`, waiting for any other cook that holds one. With
    /// `packs_held`, the caller holds the packs' lock.
    #[must_use]
    pub fn take(out: &Path, packs: Option<&Path>, packs_held: bool) -> Self {
        let mut locks = Self { files: Vec::new() };
        // The files whose locks are held, by what they are.
        let mut held = Vec::new();
        if let Some(packs) = packs {
            // As it's named, which is how xtask and the editor lock it, and as it is, for a cook that names it
            // otherwise.
            let named = std::path::absolute(packs).ok().and_then(|packs| beside(&packs));
            let found = packs.canonicalize().ok().and_then(|packs| beside(&packs));
            if packs_held {
                held.extend(named.as_ref().and_then(|lock| lock.canonicalize().ok()));
            } else if let Some(named) = named {
                locks.add(&named, &mut held);
            }
            if let Some(found) = found {
                locks.add(&found, &mut held);
            }
        }
        locks.add(&out.join(OUTPUT_LOCK), &mut held);
        locks
    }

    /// Takes the lock at `path`, unless it's one of `held`.
    fn add(&mut self, path: &Path, held: &mut Vec<PathBuf>) {
        if path.canonicalize().is_ok_and(|path| held.contains(&path)) {
            return;
        }
        let waiting = format!("waiting for another cook to finish ({})...", path.display());
        match take_lock(path, &waiting) {
            Ok(file) => {
                held.extend(path.canonicalize());
                self.files.push(file);
            }
            Err(error) => {
                eprintln!(
                    "warning: {} can't be locked ({error}): run no other cook meanwhile",
                    path.display()
                );
            }
        }
    }
}

/// The lock beside `folder`, as xtask and the editor name it: none for one whose path ends in no name.
fn beside(folder: &Path) -> Option<PathBuf> {
    folder.file_name().map(|_| folder.with_added_extension("lock"))
}
