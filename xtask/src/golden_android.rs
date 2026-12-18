//! A physical phone's Vulkan/ASTC check. Neither software Vulkan nor Metal is a reference for it.
//! The phone's two scenes come from the golden manifest. Keep the captures even on a failed comparison.

use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, ensure};

use crate::bench;
use crate::content::{self, Cook};
use crate::platforms::{self, App, Options, Platform, SANDBOX};
use crate::workspace::{self, BuildProfile, CargoBuild};

const SCENES: [&str; 2] = ["cook-face-mobile-low", "cook-pit-mobile-low"];

pub fn run(serial: &str, references: &Path, out: &Path) -> anyhow::Result<()> {
    let (phone, _) = platforms::session_device(Platform::Android, serial)
        .context("missing coverage: could not identify the Android device")?;
    ensure!(phone, "missing coverage: needs a physical Android phone");
    ensure!(references.is_dir(), "need a separate reference directory {}", references.display());
    fs::create_dir(out).with_context(|| format!("need a new output folder {}", out.display()))?;
    let app = App::load(SANDBOX)?;
    let testkit = workspace::build_binary(
        &CargoBuild {
            package: "sapphire_testkit",
            target: None,
            profile: BuildProfile::Dev,
            features: &[],
            env: &platforms::host_build_env()?,
        },
        "sapphire_testkit",
    )?;
    let mobile = bench::with_content(content::cook(Cook::Mobile)?)?;
    let options =
        Options { features: vec!["dev".to_owned()], content: Some(mobile.dir.clone()), ..Options::default() };
    let apk = platforms::bundle(Platform::Android, &app, &options)?;
    drop(mobile);
    let program = platforms::adb()?;
    let adb = || {
        let mut adb = Command::new(&program);
        adb.args(["-s", serial]);
        adb
    };
    // Keep any existing app data. The new cache directory prevents reuse of old captures.
    workspace::run(adb().args(["install", "-r"]).arg(&apk.path))?;
    drop(apk);
    let model = workspace::output(adb().args(["shell", "getprop", "ro.product.model"]))?;
    ensure!(!model.trim().is_empty(), "missing phone model");
    let folder = workspace::output(adb().args([
        "shell",
        "run-as",
        &app.bundle_id,
        "mktemp",
        "-d",
        "cache/golden.XXXXXXXX",
    ]))?;
    let folder = folder.trim().strip_prefix("cache/").context("expected an app cache folder")?;
    ensure!(
        folder
            .strip_prefix("golden.")
            .is_some_and(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric())),
        "unexpected phone output path"
    );
    let mut report = format!("device={} cook=mobile preset=ci build=dev\n", model.trim());
    let mut passed = true;
    for scene in SCENES {
        let plan = workspace::output(
            Command::new(&testkit)
                .arg("golden-mobile-args")
                .arg(workspace::root().join("tests/golden"))
                .arg(scene),
        )?;
        let mut args = vec![
            "--capture".to_owned(),
            format!("{folder}/{scene}.png"),
            "--no-hot-reload".to_owned(),
            "--live-link".to_owned(),
            "off".to_owned(),
        ];
        args.extend(plan.lines().map(str::to_owned));
        platforms::launch_on(Platform::Android, serial, &app, &args)
            .with_context(|| format!("missing coverage: {scene} did not capture on {}", model.trim()))?;
        for extension in ["adapter.txt", "png"] {
            let file = format!("{scene}.{extension}");
            let captured = adb()
                .args(["exec-out", "run-as", &app.bundle_id, "cat"])
                .arg(format!("cache/{folder}/{file}"))
                .output()?;
            ensure!(captured.status.success() && !captured.stdout.is_empty(), "missing {file}");
            fs::write(out.join(file), captured.stdout)?;
        }
        let note = fs::read_to_string(out.join(format!("{scene}.adapter.txt")))?;
        report.push_str(&note);
        let result = compare(&testkit, references, out, scene, &note);
        let line = match result {
            Ok(summary) => format!("{scene}: {summary}\n"),
            Err(error) => {
                passed = false;
                format!("{scene}: failed: {error:#}\n")
            }
        };
        eprint!("{line}");
        report.push_str(&line);
        fs::write(out.join("report.txt"), &report)?;
    }
    ensure!(passed, "incomplete or failed Android goldens, see {}", out.display());
    Ok(())
}

fn compare(
    testkit: &Path,
    references: &Path,
    out: &Path,
    scene: &str,
    actual: &str,
) -> anyhow::Result<String> {
    let note = format!("{scene}.adapter.txt");
    ensure!(has_astc(actual), "missing coverage: needs Vulkan and ASTC on a physical GPU, got {actual}");
    let approved =
        fs::read_to_string(references.join(&note)).with_context(|| format!("missing reviewed {note}"))?;
    ensure!(actual == approved, "capture and reference need the same Vulkan device and driver");
    let name = format!("{scene}.png");
    let reference = references.join(&name);
    let capture = out.join(&name);
    ensure!(
        reference.canonicalize().with_context(|| format!("missing reviewed {name}"))?
            != capture.canonicalize()?,
        "a capture cannot be its own reference"
    );
    let summary = workspace::output(Command::new(testkit).arg("compare").arg(reference).arg(capture))?;
    ensure!(gates_passed(&summary), "{}", summary.trim());
    Ok(summary.trim().to_owned())
}

/// `sapphire_testkit compare` exits successfully whenever it could compare the images, including misses.
fn gates_passed(summary: &str) -> bool {
    summary.lines().count() == 1 && summary.trim().ends_with(" gates=pass")
}

fn has_astc(note: &str) -> bool {
    let field = |key: &str| {
        let mut values = note.lines().filter_map(|line| line.strip_prefix(key));
        let value = values.next()?;
        values.next().is_none().then_some(value)
    };
    field("backend=") == Some("vulkan")
        && field("astc=") == Some("true")
        && matches!(field("device_type="), Some("IntegratedGpu" | "DiscreteGpu"))
        && field("adapter=").is_some_and(|name| !name.trim().is_empty())
        && field("driver=").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_two_images_is_not_a_pass() {
        let success = "flip_mean=0.0000 flip_p99=0.0000 worst_tile=0.0000 max=0.0000 gates=pass\n";
        assert!(gates_passed(success));
        assert!(!gates_passed(&success.replace("pass", "fail")));
        assert!(!gates_passed(""));
        assert!(!gates_passed(&format!("gates=fail\n{success}")));
    }

    #[test]
    fn android_needs_an_astc_device_even_if_the_images_match() {
        let gpu = "backend=vulkan\nadapter=mobile\ndevice_type=IntegratedGpu\ndriver=example\nastc=true\n";
        assert!(has_astc(gpu));
        for invalid in [
            gpu.replace("vulkan", "metal"),
            gpu.replace("true", "false"),
            gpu.replace("IntegratedGpu", "Cpu"),
            gpu.replace("astc=true", ""),
            gpu.replace("mobile", ""),
            format!("{gpu}astc=false"),
        ] {
            assert!(!has_astc(&invalid), "{invalid}");
        }
    }
}
