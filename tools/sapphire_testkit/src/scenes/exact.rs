//! M6 exit tests 6 and 14. Keep the ordinary FLIP gate and add a separate verdict for the bytes
//! of this run's PNGs. Each shard renders both members of any pair it touches, so no result can
//! depend on a stale image, another machine or an earlier build.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::time::Duration;

use super::{Adapter, Image, Mode, Needs, Paths, Scene, Selected, Selection, Thresholds};
use crate::golden;

const COURTYARD: (&str, &str) = ("shadows-courtyard", "shadows-courtyard-classified");
const PAIRS: [(&str, &str); 4] = [
    ("vfx-stateless-sixty", "vfx-stateless-thirty"),
    ("ambient-fireflies-sixty", "ambient-fireflies-thirty"),
    ("weather-blizzard-walk-sixty", "weather-blizzard-walk-thirty"),
    COURTYARD,
];

/// An exception needs a reviewed package row and its own stated FLIP bounds. None inferred from
/// an ordinary FLIP pass. A changed alpha channel or a different encoding alone isn't a look change.
struct Approval {
    scene: &'static str,
    family: &'static str,
    package: &'static str,
    bounds: Thresholds,
}

const APPROVED: &[Approval] = &[];

/// The extra captures matter here too. In particular the classified courtyard needs a dev sandbox.
pub fn needs(goldens: &Path, selection: Selection<'_>) -> Result<Needs, String> {
    let scenes = super::scenes(goldens)?;
    let selected = select(&scenes, selection, Adapter::of_this_run())?;
    Ok(super::requirements(&selected))
}

/// Run both gates and write the exact verdicts to `exact.txt` beside the fresh PNGs.
pub fn run(paths: &Paths, selection: Selection<'_>, timeout: Duration) -> Result<Vec<String>, String> {
    let scenes = super::scenes(&paths.goldens)?;
    let selected = select(&scenes, selection, Adapter::of_this_run())?;
    let mut failures = super::capture_selected(paths, Mode::Compare, &selected, timeout)?;
    failures.extend(check(paths, &selected, APPROVED)?);
    Ok(failures)
}

fn select<'s>(
    scenes: &'s [Scene],
    selection: Selection<'_>,
    adapter: Adapter,
) -> Result<Selected<'s>, String> {
    let mut selected = super::select(scenes, selection, adapter)?;
    for (a, b) in PAIRS {
        if !selected.drawn.iter().any(|scene| scene.name == a || scene.name == b) {
            continue;
        }
        for name in [a, b] {
            if !selected.drawn.iter().any(|scene| scene.name == name) {
                let other = super::select(scenes, Selection::Scene(name), adapter)
                    .map_err(|e| format!("exact pair {a} and {b}: {e}"))?;
                selected.drawn.extend(other.drawn);
            }
        }
    }
    Ok(selected)
}

fn digest(path: &Path) -> Result<blake3::Hash, String> {
    fs::read(path).map(|bytes| blake3::hash(&bytes)).map_err(|e| super::io_error("failed to read", path, e))
}

/// Compare to the stored reference separately from the live pair. A missing reference also fails
/// locally. Keep reporting the rest, including both live digests when their references disagree.
fn check(paths: &Paths, selected: &Selected<'_>, approved: &[Approval]) -> Result<Vec<String>, String> {
    let mut failures = Vec::new();
    let mut report = String::new();
    let mut live = BTreeMap::new();
    for scene in &selected.drawn {
        let name = scene.name.as_str();
        let actual = paths.out.join(format!("{name}.png"));
        let mut line = name.to_owned();
        let mut compare = || -> Result<(), String> {
            let hash = digest(&actual)?;
            let _ = write!(line, " blake3={hash}");
            let family = super::backend_family(&actual)?;
            let _ = write!(line, " [{family}]");
            live.insert(name, (family.clone(), hash));
            let reference = paths.goldens.join(format!("{name}.{family}.png"));
            let stored = digest(&reference)?;
            let _ = write!(line, " reference={stored}");
            if hash == stored {
                line.push_str(" identical");
                return Ok(());
            }
            let read = |path: &Path| Image::read_png(path).map_err(|e| e.to_string());
            let approval = approved.iter().find(|row| row.scene == name && row.family == family);
            let (detail, accepted) = difference(&read(&reference)?, &read(&actual)?, approval)?;
            if !accepted {
                return Err(detail);
            }
            let _ = write!(line, " approved {detail}");
            Ok(())
        };
        match compare() {
            Ok(()) => {
                let _ = writeln!(report, "ok {line}");
            }
            Err(error) => {
                let _ = writeln!(report, "failed {line}: {error}");
                failures.push(format!("exact {name}: {error}"));
            }
        }
    }
    for (a, b) in PAIRS {
        if !selected.drawn.iter().any(|scene| scene.name == a || scene.name == b) {
            continue;
        }
        let pair = format!("live pair {a} and {b}");
        let verdict = match (live.get(a), live.get(b)) {
            (Some(left), Some(right)) if left == right => "identical",
            // S3 explicitly leaves the classified receiver off on every tier and reports
            // differences off Metal without claiming equivalence there.
            (Some((family, _)), Some((other, _)))
                if (a, b) == COURTYARD && family == other && family != "metal" =>
            {
                "different (diagnostic only off Metal)"
            }
            _ => {
                failures.push(format!("{pair}: missing capture, different family or unequal PNGs"));
                "failed"
            }
        };
        let _ = writeln!(report, "{pair}: {verdict}");
    }
    let path = paths.out.join("exact.txt");
    fs::write(&path, report).map_err(|e| super::io_error("failed to write", &path, e))?;
    eprintln!("{} exact failure(s), see {}", failures.len(), path.display());
    Ok(failures)
}

/// Called only for unequal PNGs.
fn difference(golden: &Image, image: &Image, approval: Option<&Approval>) -> Result<(String, bool), String> {
    if (golden.width, golden.height) != (image.width, image.height) {
        return Err("different dimensions".to_owned());
    }
    let (mut rgb, mut alpha) = (0_usize, 0_usize);
    for (a, b) in golden.rgba.as_chunks::<4>().0.iter().zip(image.rgba.as_chunks::<4>().0) {
        rgb += usize::from(a[..3] != b[..3]);
        alpha += usize::from(a[3] != b[3]);
    }
    if (rgb, alpha) == (0, 0) {
        return Ok(("encoding only".to_owned(), false));
    }
    let mut detail = format!("rgb_pixels={rgb} alpha_pixels={alpha}");
    let mut accepted = false;
    if let Some(row) = approval {
        let flip = golden::compare(golden, image, &row.bounds).map_err(|e| e.to_string())?;
        accepted = alpha == 0 && flip.passes(&row.bounds);
        let _ = write!(
            detail,
            " {} {:?} mean={} percentile={} tile={}",
            row.package, row.bounds, flip.mean, flip.percentile_value, flip.worst_tile
        );
    }
    Ok((detail, accepted))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{fake, fake_image, scene};
    use super::super::{DEFAULT_SCENE_TIMEOUT, Shard, run_scenes};
    use super::*;

    #[test]
    fn each_shard_checks_its_live_pair_even_if_both_pass_flip() {
        let root = std::env::temp_dir().join(format!("sapphire_exact_{}", std::process::id()));
        let paths = Paths {
            sandbox: "unused".into(),
            dev_sandbox: None,
            content: "unused".into(),
            mobile: None,
            goldens: root.join("goldens"),
            out: root.join("out"),
        };
        fs::create_dir_all(&paths.goldens).unwrap();
        let (a, b) = PAIRS[0];
        let adapter = Adapter::new(None, "macos");
        let scenes = [scene(a, &[]), scene(b, &[])];
        assert!(select(&scenes[..1], Selection::All, adapter).unwrap_err().contains(b));
        for row in &scenes {
            let reference = paths.goldens.join(format!("{}.vulkan-lavapipe.png", row.name));
            fake_image(row.dimensions.0).write_png(&reference).unwrap();
        }
        let capture = |row: &Scene| fake(if row.name == a { "chatty" } else { "one-code" });
        for index in [1, 2] {
            let shard = Selection::Shard(Shard { index, count: 2 });
            let selected = select(&scenes, shard, adapter).unwrap();
            assert_eq!(selected.drawn.len(), 2);
            let flip = run_scenes(&selected, &paths, Mode::Compare, DEFAULT_SCENE_TIMEOUT, &capture).unwrap();
            assert!(flip.is_empty(), "{flip:?}");
            let failed = check(&paths, &selected, &[]).unwrap();
            assert_eq!(failed.len(), 2, "{failed:?}");
            assert!(failed.iter().any(|why| why.contains(a) && why.contains(b)));
            let report = fs::read_to_string(paths.out.join("exact.txt")).unwrap();
            assert!(report.contains("rgb_pixels=1 alpha_pixels=0"));
            assert_eq!(report.matches("blake3=").count(), 2);
            // A review can except a change to one reference, never the live pair.
            let approval = Approval {
                scene: b,
                family: "vulkan-lavapipe",
                package: "fixture",
                bounds: Thresholds::default(),
            };
            let failed = check(&paths, &selected, &[approval]).unwrap();
            assert_eq!(failed.len(), 1);
            assert!(failed[0].contains("live pair"));
            fs::copy(paths.out.join(format!("{a}.png")), paths.out.join(format!("{b}.png"))).unwrap();
            assert!(check(&paths, &selected, &[]).unwrap().is_empty());
            fs::remove_file(paths.out.join(format!("{b}.png"))).unwrap();
            assert!(check(&paths, &selected, &[]).unwrap().iter().any(|why| why.contains("live pair")));
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_review_is_bounded_and_covers_rgb_alone() {
        let golden = fake_image(32);
        let mut image = golden.clone();
        let mut row =
            Approval { scene: "fixture", family: "metal", package: "test", bounds: Thresholds::default() };
        let accepted = |actual: &Image, row: &Approval| difference(&golden, actual, Some(row)).unwrap().1;
        assert!(!accepted(&image, &row), "encoding alone");
        image.rgba[0] += 1;
        assert!(accepted(&image, &row));
        image.rgba[3] -= 1;
        assert!(!accepted(&image, &row));
        image.rgba[3] += 1;
        row.bounds.mean = 0.0;
        assert!(!accepted(&image, &row));
    }
}
