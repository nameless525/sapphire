//! Windows panic text can accompany other reports, even one that cannot be read.
use std::fs;
use std::process::Command;

#[test]
fn a_bad_report_does_not_hide_a_later_frame_or_a_windows_panic() {
    let dir = std::env::temp_dir().join(format!("sapphire-symbols-reports-{}", std::process::id()));
    let id = "0A6B168B11223344556677889900AABB0";
    let symbols = dir.join("store/game").join(id);
    fs::create_dir_all(&symbols).unwrap();
    fs::write(
        symbols.join("game.sym"),
        format!("MODULE Linux x86_64 {id} game\nFILE 0 game.rs\nFUNC 10 20 0 caller\n10 20 19 0\n"),
    )
    .unwrap();
    let module = serde_json::json!({"format":"elf","arch":"x86_64","debug_file":"game","debug_id":id,
        "code_id":"", "symbols":"game"});
    fs::write(dir.join("package.json"), serde_json::json!({"modules":[module]}).to_string()).unwrap();
    let report = "Sapphire panic report v2\napp: game\nrelease: 1\nrun: test\npid: 10\nthread: worker\n\
                  location: game.rs:19:1\nunix_time_ms: 1700000000000\nuptime_ms: 80\n\n\nmodules:\n\n\n\
                  frames:\n\n\nmessage:\nwindows panic\n\nbacktrace:\n";
    fs::write(dir.join("windows.txt"), report.replace('\n', "\r\n")).unwrap();
    fs::write(dir.join("bad.txt"), report.replace("pid: 10", "pid: wrong")).unwrap();
    fs::write(dir.join("missing.txt"), report.replace("backtrace:", "other:")).unwrap();
    fs::write(
        dir.join("native.txt"),
        report
            .replace("modules:\n", &format!("modules:\n0x1000 {id} game\n"))
            .replace("frames:\n", "frames:\n0x1011\n")
            .replace("windows panic", "native panic"),
    )
    .unwrap();
    fs::write(
        dir.join("--signal.txt"),
        "Sapphire native crash record v2\r\nsignal: 11\r\npc: 0x1010\r\nmodule: 0x1000 - /My Game/game.so\r\n\
         maps:\r\n1000-2000 r-xp 00001000 00:00 1 /My Game/game.so\r\n",
    )
    .unwrap();
    for bad in [false, true] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sapphire_symbols"));
        command.current_dir(&dir).args(["symbolicate", "--store", "store", "--package", ".", "windows.txt"]);
        if bad {
            command.args(["bad.txt", "missing.txt"]);
        }
        let output = command.args(["--", "--signal.txt", "native.txt", "windows.txt"]).output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        let errors = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.success(), !bad, "{errors}");
        assert_eq!(text.matches("game.rs:19:1: windows panic").count(), 2, "{text}");
        assert!(text.contains("game.so + 0x10"), "{text}");
        assert_eq!(text.matches("minidump").count(), 2, "{text}");
        assert!(text.contains("thread worker") && text.contains("caller"), "{text}");
        if bad {
            assert!(errors.contains("bad.txt") && errors.contains("missing.txt"), "{errors}");
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn help_is_an_answer_not_an_error() {
    for asked in [&["--help"][..], &["-h"], &["check", "--help"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_sapphire_symbols")).args(asked).output().unwrap();
        assert!(output.status.success() && output.stderr.is_empty(), "{asked:?}: {output:?}");
        assert!(output.stdout.starts_with(b"Usage:"), "{asked:?}: {output:?}");
    }
}
