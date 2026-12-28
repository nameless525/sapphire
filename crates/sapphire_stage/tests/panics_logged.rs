//! A panic in an app without crash capture reaches its log (M7 ED13). Logging and the panic hook are the whole
//! process's, so this test starts its own executable again, as the app, and reads what that says.

use std::process::Command;

use sapphire_stage::AppStartup;

/// Set in the process that panics: whether it has a crash guard.
const CAPTURES: &str = "SAPPHIRE_TEST_CAPTURES";

#[test]
fn a_panic_is_logged_once_and_only_without_crash_capture() {
    if let Ok(captures) = std::env::var(CAPTURES) {
        let startup = AppStartup::new();
        startup.start(|| (captures == "yes").then_some(()), || {});
        let doomed = std::thread::Builder::new().name("doomed".into());
        let ended = doomed.spawn(|| panic!("the floor fell {}", "in")).expect("a thread").join();
        assert!(ended.is_err());
        return;
    }
    for (captures, lines) in [("no", 1), ("yes", 0)] {
        let output = Command::new(std::env::current_exe().expect("this test"))
            .args(["--exact", "a_panic_is_logged_once_and_only_without_crash_capture", "--nocapture"])
            .env(CAPTURES, captures)
            .env_remove("SAPPHIRE_LOG")
            .env_remove("RUST_LOG")
            .output()
            .expect("started");
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "the panic was its thread's alone: {said}");
        let logged: Vec<_> = said.lines().filter(|line| line.contains("panic: the floor fell in")).collect();
        assert_eq!(logged.len(), lines, "{said}");
        for line in logged {
            assert!(line.contains("ERROR") && line.contains("panics_logged.rs:"), "{line}");
            assert!(line.contains("thread=\"doomed\""), "{line}");
        }
        // The hook that was there still has its say.
        assert!(said.contains("thread 'doomed'") && said.contains("the floor fell in"), "{said}");
    }
}
