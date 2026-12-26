//! Cooks started as commands take turns in a folder, and none waits for itself (`sapphire_pipeline::cook_lock`).

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

use sapphire_pipeline::cook_lock::OUTPUT_LOCK;

/// How long a cook of one material may take before it's taken to be waiting for ever.
const LONG: Duration = Duration::from_secs(60);

/// A scratch folder with a content tree of one material.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("sapphire_cook_lock-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("content")).unwrap();
        let material = sapphire_assets::material::EnvironmentMaterial::default();
        let text = sapphire_serialize::to_ron(&material).unwrap();
        fs::write(dir.join("content/stone.material.ron"), text).unwrap();
        Self(dir)
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.0.join(relative)
    }

    /// A cook of the tree run from the scratch folder, with `arguments` for its folders.
    fn cook(&self, arguments: &[&str]) -> Child {
        self.cook_in(&self.0, arguments)
    }

    fn cook_in(&self, folder: &Path, arguments: &[&str]) -> Child {
        Command::new(env!("CARGO_BIN_EXE_sapphire_pipeline"))
            .current_dir(folder)
            .args(["cook", "--cook", "desktop", "--source"])
            .arg(self.path("content"))
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the pipeline runs")
    }

    /// Holds the lock at `relative`, as another process would.
    fn hold(&self, relative: &str) -> File {
        let path = self.path(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = File::options().create(true).truncate(false).write(true).open(path).unwrap();
        file.try_lock().expect("nothing holds it yet");
        file
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Whether `cook` ends within `time`.
fn ends(cook: &mut Child, time: Duration) -> bool {
    let step = Duration::from_millis(20);
    for _ in 0..time.as_millis() / step.as_millis() {
        if cook.try_wait().unwrap().is_some() {
            return true;
        }
        std::thread::sleep(step);
    }
    false
}

/// `cook`'s output, once it ended by itself and well.
fn cooked(cook: Child) -> String {
    finish(cook, None)
}

fn finish(mut cook: Child, log: Option<std::thread::JoinHandle<String>>) -> String {
    let ended = ends(&mut cook, LONG);
    if !ended {
        cook.kill().unwrap();
    }
    let Output { status, stdout, stderr } = cook.wait_with_output().unwrap();
    let mut said = format!("{}{}", String::from_utf8_lossy(&stdout), String::from_utf8_lossy(&stderr));
    if let Some(log) = log {
        said.push_str(&log.join().unwrap());
    }
    assert!(ended && status.success(), "{status}, ended by itself: {ended}\n{said}");
    said
}

/// Holds that a cook with `arguments` waits for the lock at `lock` and cooks once it's let go.
fn waits(scratch: &Scratch, lock: &str, arguments: &[&str]) {
    let ["--out", out, ..] = arguments else { unreachable!("expected an output folder") };
    let material = scratch.path(out).join("stone.smat");
    let held = scratch.hold(lock);
    let mut cook = scratch.cook(arguments);
    // Start the observation window when the cook actually reaches the lock. A slow process
    // launch must neither count as waiting nor let us release the lock before it tries.
    let stderr = cook.stderr.take().unwrap();
    let (send, signal) = std::sync::mpsc::channel();
    let log = std::thread::spawn(move || {
        let mut log = String::new();
        let mut reader = BufReader::new(stderr);
        while reader.read_line(&mut log).unwrap() != 0 {
            if log.contains("waiting for another cook to finish") {
                let _ = send.send(());
                break;
            }
        }
        reader.read_to_string(&mut log).unwrap();
        log
    });
    let waiting = signal.recv_timeout(LONG).is_ok();
    let escaped = ends(&mut cook, Duration::from_millis(1500)) || material.exists();
    drop(held);
    let said = finish(cook, Some(log));
    assert!(waiting && !escaped, "{arguments:?} did not wait for {lock}: {said}");
    assert!(material.exists());
    fs::remove_file(material).unwrap();
}

#[test]
fn dotted_sibling_folders_have_separate_locks() {
    let scratch = Scratch::new("dotted");
    let first = ["--out", "out", "--packs", "packs.v1"];
    waits(&scratch, "packs.v1.lock", &first);
    let held = scratch.hold("packs.v1.lock");
    let said = cooked(scratch.cook(&["--out", "out", "--packs", "packs.v2"]));
    assert!(!said.contains("waiting"), "{said}");
    drop(held);
}

#[test]
fn a_cook_waits_for_another_into_either_of_its_folders() {
    let scratch = Scratch::new("waits");
    let output = format!("out/{OUTPUT_LOCK}");
    let both = ["--out", "out", "--packs", "packs"];
    let held = ["--out", "out", "--packs", "packs", "--lock-held"];
    let packs = Scratch::new("packs");
    for folder in [&packs, &scratch] {
        cooked(folder.cook(&both));
        fs::remove_file(folder.path("out/stone.smat")).unwrap();
    }
    // Each contender keeps its full observation window. Separate trees keep the locks independent.
    std::thread::scope(|scope| {
        scope.spawn(|| waits(&Scratch::new("loose"), &output, &["--out", "out"]));
        scope.spawn(|| waits(&Scratch::new("loose-both"), &output, &both));
        scope.spawn(|| waits(&packs, "packs.lock", &both));
        // The caller's word is on the packs' lock alone: nobody holds the output's for the cook.
        waits(&scratch, &output, &held);
    });
    let packs = scratch.hold("packs.lock");
    let said = cooked(scratch.cook(&held));
    assert!(!said.contains("waiting"), "{said}");
    drop(packs);
}

/// Every way to name the folders that cooked before there were locks cooks, and again with what it left there.
#[test]
fn a_cook_never_waits_for_itself_however_its_folders_are_named() {
    let scratch = Scratch::new("itself");
    let absolute = |relative: &str| scratch.path(relative).to_str().unwrap().to_owned();
    let named = [
        // One stem for both, once by its whole path.
        (absolute("t/desktop.loose"), "t/desktop.packs".to_owned()),
        ("t/desktop.loose".to_owned(), absolute("t/desktop.packs")),
        ("t/./one".to_owned(), "t/two/../one.packs".to_owned()),
        // That folder in capitals, the same one where the file system ignores case.
        ("t/one".to_owned(), "T/ONE.packs".to_owned()),
        // The packs' lock is the output's own, however unlikely the name.
        ("t/three".to_owned(), "t/three/.cook".to_owned()),
    ];
    fs::create_dir_all(scratch.path("t/two")).unwrap();
    for (out, packs) in &named {
        for _ in 0..2 {
            let said = cooked(scratch.cook(&["--out", out, "--packs", packs]));
            assert!(!said.contains("waiting") && !said.contains("warning"), "{out}, {packs}: {said}");
        }
    }

    // The folder it runs in, for either, which has no name to put a lock's beside.
    for folder in ["here", "there"] {
        fs::create_dir_all(scratch.path(folder)).unwrap();
    }
    for _ in 0..2 {
        let said = cooked(scratch.cook_in(&scratch.path("here"), &["--out", "."]));
        assert!(!said.contains("warning"), "{said}");
        cooked(scratch.cook_in(&scratch.path("there"), &["--out", "../here", "--packs", "."]));
    }
    assert!(scratch.path("there.lock").exists(), "the lock a cook that names the folder takes");
}

#[cfg(unix)]
#[test]
fn a_folder_behind_a_link_or_in_a_read_only_one_still_cooks() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    // Lock each real path against a cook by its link. Give each cook its own pair of links.
    let check = |name: &str, lock: &str| {
        let scratch = Scratch::new(name);
        for folder in ["out", "packs"] {
            let real = format!("real/{folder}");
            fs::create_dir_all(scratch.path(&real)).unwrap();
            symlink(real, scratch.path(&format!("{folder}-link"))).unwrap();
        }
        let linked = ["--out", "out-link", "--packs", "packs-link"];
        let said = cooked(scratch.cook(&linked));
        assert!(!said.contains("waiting") && !said.contains("warning"), "{said}");
        fs::remove_file(scratch.path("real/out/stone.smat")).unwrap();
        waits(&scratch, lock, &linked);
    };
    std::thread::scope(|scope| {
        scope.spawn(|| check("linked-packs", "real/packs.lock"));
        check("linked-out", &format!("real/out/{OUTPUT_LOCK}"));
    });

    let scratch = Scratch::new("shut");
    for folder in ["shut/out", "shut/packs"] {
        fs::create_dir_all(scratch.path(folder)).unwrap();
    }
    // Nothing may be written beside these two. The output's lock is inside, and the packs' is gone without.
    let shut = scratch.path("shut");
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o555)).unwrap();
    let alone = cooked(scratch.cook(&["--out", "shut/out"]));
    let both = cooked(scratch.cook(&["--out", "shut/out", "--packs", "shut/packs"]));
    // Who may write anywhere (root) isn't kept out.
    let kept_out = File::create(shut.join("tried")).is_err();
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!alone.contains("warning"), "{alone}");
    assert_eq!(both.contains("packs.lock can't be locked"), kept_out, "{both}");
    assert!(scratch.path("shut/out").join(OUTPUT_LOCK).exists());
}

/// What reads or tidies the folders leaves the output's lock alone, and doesn't list it.
#[test]
fn the_outputs_lock_is_no_product() {
    let scratch = Scratch::new("product");
    let arguments = ["--out", "out", "--packs", "packs"];
    cooked(scratch.cook(&arguments));
    fs::write(scratch.path("out/stale.smat"), "a cooked file no source makes").unwrap();
    let said = cooked(scratch.cook(&arguments));
    assert!(said.contains("stale.smat") && !said.contains(OUTPUT_LOCK), "{said}");
    assert!(scratch.path("out").join(OUTPUT_LOCK).exists() && !scratch.path("out/stale.smat").exists());
    let listed = fs::read_to_string(scratch.path("out/index.json")).unwrap();
    assert!(listed.contains("stone.smat") && !listed.contains(".lock"), "{listed}");
    let shipped: Vec<String> = fs::read_dir(scratch.path("packs"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_str().unwrap().to_owned())
        .collect();
    assert!(shipped.iter().any(|name| name == "shared.spack"), "{shipped:?}");
    assert!(!shipped.iter().any(|name| name.contains("lock")), "{shipped:?}");
    // A tree cooked into itself: the next cook's scan passes the hidden file by.
    cooked(scratch.cook(&["--out", "content"]));
    cooked(scratch.cook(&["--out", "content"]));
    assert!(!scratch.path("content").join(format!("{OUTPUT_LOCK}.meta")).exists());
}

/// Packs in the source tree are refused before anything is written: the cook clears the `documents/` beside its
/// packs, which could be the tree's own.
#[test]
fn packs_in_the_source_tree_are_refused() {
    let scratch = Scratch::new("packs-in-source");
    fs::create_dir_all(scratch.path("content/documents")).unwrap();
    fs::write(scratch.path("content/documents/notes.txt"), "mine").unwrap();
    for packs in ["content", "content/packs", "content/new/packs", "content/../content"] {
        let refused = scratch.cook(&["--out", "out", "--packs", packs]).wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&refused.stderr);
        assert!(!refused.status.success() && said.contains("is in the source tree"), "{packs}: {said}");
    }
    assert_eq!(fs::read_to_string(scratch.path("content/documents/notes.txt")).unwrap(), "mine");
    assert!(!scratch.path("out").exists() && !scratch.path("content.lock").exists());
    // A folder beside the tree whose name starts as the tree's does.
    cooked(scratch.cook(&["--out", "out", "--packs", "content-packs"]));
}
