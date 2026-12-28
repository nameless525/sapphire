//! Crash capture (spec §5.2, D41): only the `crash-capture` feature builds this, which `dev` turns on and a named
//! QA build asks for (`cargo xtask playtest --crash-capture`). A store build has none of it: no monitor, no
//! hook, no forced crash and no reports of its own. The operating system's own crash reporting is left as it is
//! in every build.

use sapphire_crash::{CrashConfig, CrashGuard, ForcedCrash, NativeCapture};
use sapphire_platform::App as _;

use crate::{GameApp, LOG_TARGET, build_info};

/// Serves minidump requests and never returns if this process was launched as the crash monitor. The first
/// thing `main` does.
pub fn run_monitor_if_requested() {
    sapphire_crash::run_monitor_if_requested();
}

/// Installs crash capture into the app's cache directory, which is never backed up. Failure leaves the app
/// running without it.
pub(crate) fn install() -> Option<CrashGuard> {
    let metadata = GameApp::METADATA;
    let dir = match sapphire_platform::cache_dir(&metadata) {
        Ok(dir) => dir.join("crashes"),
        Err(error) => {
            tracing::warn!(target: LOG_TARGET, %error, "no cache directory; crash capture off");
            return None;
        }
    };
    match sapphire_crash::install(CrashConfig::new(metadata.name, build_info::BUILD_ID, dir)) {
        Ok(guard) => Some(guard),
        Err(error) => {
            tracing::warn!(target: LOG_TARGET, %error, "crash capture unavailable");
            None
        }
    }
}

/// Crashes if this run was asked to: by `--crash`, or by Android's `debug.sapphire.crash`, since a build there
/// that isn't debuggable takes no launch arguments. After [`install`], or nothing records it.
pub(crate) fn crash_if_asked() {
    #[cfg(target_os = "android")]
    let request = ForcedCrash::requested();
    #[cfg(not(target_os = "android"))]
    let request = requested(&crate::process_args());
    match request {
        Ok(Some(crash)) => crash.now(),
        Ok(None) => {}
        Err(error) => tracing::warn!(target: LOG_TARGET, %error, "no crash forced"),
    }
}

/// The crash `args` ask for, the program's name first, split as every other option is.
#[cfg(not(target_os = "android"))]
fn requested(args: &[String]) -> Result<Option<ForcedCrash>, String> {
    let mut crash = None;
    for (flag, value) in crate::options::arguments(args) {
        if flag == sapphire_crash::CRASH_FLAG {
            let name = value.ok_or_else(|| format!("{flag} needs a value"))?;
            crash = Some(ForcedCrash::from_name(name)?);
        }
    }
    Ok(crash)
}

/// The native capture running now, as a playtest's session names it. `None` is an installation that failed.
#[cfg_attr(not(feature = "playtest"), expect(dead_code, reason = "a playtest's session says it"))]
pub(crate) fn status(guard: Option<NativeCapture>) -> &'static str {
    match guard {
        Some(NativeCapture::Minidump) => "minidump",
        Some(NativeCapture::SignalRecord) => "signal record",
        Some(NativeCapture::None) => "panics only",
        None => "off",
    }
}

#[cfg(test)]
mod tests {
    #[cfg(not(target_os = "android"))]
    #[test]
    fn a_crash_is_asked_for_by_its_own_option_alone() {
        use sapphire_crash::ForcedCrash;

        let requested = |list: &[&str]| {
            let args: Vec<String> = ["game_app"].iter().chain(list).map(ToString::to_string).collect();
            super::requested(&args)
        };
        assert_eq!(requested(&["--crash", "fault"]), Ok(Some(ForcedCrash::Fault)));
        assert_eq!(requested(&["--record", "--crash", "panic"]), Ok(None), "the record's directory");
        assert!(requested(&["--crash"]).is_err());
    }
}
