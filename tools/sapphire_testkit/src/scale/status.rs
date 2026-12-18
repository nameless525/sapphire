//! What the runner wrote of a unit when it ended (M5 Z1): `<unit>.status`, beside its log, one `key=value` a
//! line. A unit is complete when its status says it exited 0; the runner skips a complete unit, so a batch
//! cut short goes on where it stopped.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;

/// A unit's end, as the runner wrote it.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    /// The sandbox's exit code, or `None` if it was stopped at its deadline or killed by a signal.
    pub exit: Option<i32>,
    /// Whether it ran out of time.
    pub timed_out: bool,
    /// Wall seconds it took.
    pub seconds: f64,
    /// The machine's one-minute load as it started and as it ended, where the OS says.
    pub load: Option<f64>,
    pub load_end: Option<f64>,
    /// Whether it was the first unit its runner ran, the one `slot --load 8` let start (M6 Z3): its start is held
    /// to the manifest's bound, a later unit's to its kind's limit (`super::limits`). A status written before this
    /// was recorded reads as one that opened, held to the bound.
    pub opened: bool,
    /// Its command line, for the record.
    pub command: String,
}

impl Status {
    /// Whether the unit ran to its end and exited 0.
    pub fn complete(&self) -> bool {
        self.exit == Some(0) && !self.timed_out
    }

    /// What went wrong, for a unit that isn't complete.
    pub fn describe(&self) -> String {
        match (self.timed_out, self.exit) {
            (true, _) => format!("stopped at its deadline after {:.0} s", self.seconds),
            (false, Some(code)) => format!("exited {code}"),
            (false, None) => "killed by a signal".to_owned(),
        }
    }

    /// `<folder>/<unit>.status`, or `None` if there's none or it can't be read.
    pub fn read(folder: &Path, unit: &str) -> Option<Self> {
        Self::parse(&fs::read_to_string(path(folder, unit)).ok()?)
    }

    pub fn write(&self, folder: &Path, unit: &str) -> io::Result<()> {
        fs::write(path(folder, unit), self.format())
    }

    /// Seal the successful process's log in the status. Checking a partial
    /// rerun against the previous status must not skip a truncated log.
    pub(super) fn write_result(&self, folder: &Path, unit: &str) -> io::Result<()> {
        if !self.complete() {
            return self.write(folder, unit);
        }
        let log = fs::read(folder.join(format!("{unit}.log")))?;
        let mut status = self.format();
        let _ = writeln!(status, "log_digest={}", blake3::hash(&log));
        fs::write(path(folder, unit), status)
    }

    /// Before log digests the only available check is that the log reads.
    pub(super) fn checked_log(folder: &Path, unit: &str) -> io::Result<String> {
        let log = fs::read_to_string(folder.join(format!("{unit}.log")))?;
        let status = fs::read_to_string(path(folder, unit))?;
        match status.lines().find_map(|line| line.strip_prefix("log_digest=")) {
            Some(saved) if saved != blake3::hash(log.as_bytes()).to_hex().as_str() => {
                return Err(io::Error::other("log changed after the unit completed"));
            }
            None if status.lines().any(|line| line.starts_with("command=preparation=")) => {
                return Err(io::Error::other("missing log digest in the completed status"));
            }
            _ => {}
        }
        Ok(log)
    }

    fn format(&self) -> String {
        let mut text = String::new();
        let number =
            |value: Option<f64>| value.map_or_else(|| "none".to_owned(), |value| format!("{value:.2}"));
        let _ =
            writeln!(text, "exit={}", self.exit.map_or_else(|| "none".to_owned(), |code| code.to_string()));
        let _ = writeln!(text, "timed_out={}", self.timed_out);
        let _ = writeln!(text, "seconds={:.1}", self.seconds);
        let _ = writeln!(text, "load={}", number(self.load));
        let _ = writeln!(text, "load_end={}", number(self.load_end));
        let _ = writeln!(text, "opened={}", self.opened);
        let _ = writeln!(text, "command={}", self.command);
        text
    }

    fn parse(text: &str) -> Option<Self> {
        let mut fields = std::collections::BTreeMap::new();
        for line in text.lines() {
            let (key, value) = line.split_once('=')?;
            if fields.insert(key, value).is_some() {
                return None;
            }
        }
        let number = |value: &str| value.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.0);
        let load = |key: &str| match fields.get(key).copied() {
            None | Some("none") => Some(None),
            Some(value) => Some(Some(number(value).filter(|&n| n <= f64::from(f32::MAX))?)),
        };
        Some(Self {
            exit: match *fields.get("exit")? {
                "none" => None,
                value => Some(value.parse().ok()?),
            },
            timed_out: fields.get("timed_out")?.parse().ok()?,
            seconds: number(fields.get("seconds")?)?,
            load: load("load")?,
            load_end: load("load_end")?,
            opened: fields.get("opened").copied().unwrap_or("true").parse().ok()?,
            command: fields.get("command").copied().unwrap_or_default().to_owned(),
        })
    }
}

fn path(folder: &Path, unit: &str) -> std::path::PathBuf {
    folder.join(format!("{unit}.status"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_reads_back_what_was_written_and_only_exit_0_is_complete() {
        let status = Status {
            exit: Some(0),
            timed_out: false,
            seconds: 12.5,
            load: Some(3.25),
            load_end: None,
            opened: false,
            command: "sandbox --bench 200".to_owned(),
        };
        assert_eq!(Status::parse(&status.format()), Some(status.clone()));
        for (key, bad) in [
            ("seconds=12.5", "seconds=NaN"),
            ("timed_out=false", "timed_out=oops"),
            ("opened=false", "opened=bad"),
            ("load=3.25", "load=-1"),
            ("load_end=none", "load_end=inf"),
            ("exit=0", "exit=0\nexit=1"),
        ] {
            assert!(Status::parse(&status.format().replace(key, bad)).is_none(), "{bad}");
        }
        assert!(status.complete());
        let failed = Status { exit: Some(1), ..status.clone() };
        assert!(!failed.complete());
        assert_eq!(failed.describe(), "exited 1");
        let late = Status { exit: None, timed_out: true, ..status };
        assert!(!late.complete() && late.describe().starts_with("stopped at its deadline"));
        assert_eq!(Status::parse("exit=0\n"), None, "a status cut short isn't one");
        let older = Status::parse("exit=0\ntimed_out=false\nseconds=1.0\n").unwrap();
        assert!(older.opened, "a status from before `opened` is held to the start's bound");
    }
}
