//! A stand-in program, for the tests of what xtask runs.

use std::path::Path;
use std::process::Command;

/// Writes `text` to `path` as a program that can be run at once.
///
/// A shell writes it. If this process did, a child that another test starts meanwhile would hold the file open
/// for writing until it runs its own program, and Linux doesn't run a file that's open for writing (`ETXTBSY`,
/// "Text file busy").
pub fn write_program(path: &Path, text: &str) {
    let status = Command::new("/bin/sh")
        .args(["-c", r#"printf %s "$1" > "$0" && chmod 700 "$0""#])
        .arg(path)
        .arg(text)
        .status()
        .unwrap();
    assert!(status.success(), "couldn't write {}", path.display());
}

/// Programs run right after they're written while other threads write and start theirs, as tests do.
#[test]
fn a_program_runs_at_once_while_others_start() {
    let dir = std::env::temp_dir().join(format!("xtask-program-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::thread::scope(|scope| {
        for thread in 0..4 {
            let program = dir.join(format!("program-{thread}"));
            scope.spawn(move || {
                for turn in 0..40 {
                    write_program(&program, &format!("#!/bin/sh\necho '{turn}%' \"$1\"\n"));
                    let output = Command::new(&program).arg("it's here").output().unwrap();
                    assert_eq!(String::from_utf8_lossy(&output.stdout), format!("{turn}% it's here\n"));
                }
            });
        }
    });
    std::fs::remove_dir_all(&dir).unwrap();
}
