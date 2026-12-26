//! Scratch files belong to a single sandbox child, even on spawn failure or assertion unwinding.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::{fs, path::PathBuf};

pub struct LinkFiles {
    root: PathBuf,
    pub said: PathBuf,
    pub log: PathBuf,
}

impl LinkFiles {
    pub fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!("sapphire_link_{}_{id}", std::process::id()));
            match fs::create_dir(&root) {
                Ok(()) => return Self { log: root.join("sandbox.log"), said: root.join("address"), root },
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("cannot create {}: {error}", root.display()),
            }
        }
    }
}

impl Drop for LinkFiles {
    fn drop(&mut self) {
        if std::thread::panicking()
            && let Ok(text) = fs::read_to_string(&self.log)
        {
            eprintln!("sandbox output:\n{text}");
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn failed_children_leave_no_files() {
    let files = LinkFiles::new();
    let root = files.root.clone();
    fs::write(&files.said, "sandbox").unwrap();
    fs::write(&files.log, "log").unwrap();
    assert!(
        std::panic::catch_unwind(move || {
            let _files = files;
            panic!("test failure");
        })
        .is_err()
    );
    assert!(!root.exists());
}
