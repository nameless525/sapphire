//! A throwaway Git repository, for the tests of what xtask reads from Git.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

/// A repository of a test's own, removed afterwards.
pub struct Repo(pub PathBuf);

impl Repo {
    pub fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "xtask-repo-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let repo = Self(dir);
        repo.git(&["init", "-q", "-b", "main"]);
        repo
    }

    pub fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.0)
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    pub fn commit(&self, name: &str) {
        fs::write(self.0.join(name), name).unwrap();
        self.git(&["add", name]);
        self.git(&["commit", "-q", "--no-verify", "-m", name]);
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
