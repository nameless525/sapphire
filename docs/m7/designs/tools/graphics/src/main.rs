mod film;
mod shader;

fn run_cli(args: &[String]) -> Result<(), String> {
    match args {
        [flag, dir] if flag == "--validate-wgsl-dir" => {
            let validated = shader::try_validate_wgsl_dir(std::path::Path::new(dir))?;
            for (name, eps, globals) in validated {
                println!("Naga 30.0.2 validated {name}: entry_points={eps} globals={globals}");
            }
            Ok(())
        }
        [seed] => {
            let parsed = seed
                .parse::<usize>()
                .map_err(|e| format!("invalid seed {seed:?}: {e}"))?;
            film::write_fixture(parsed);
            Ok(())
        }
        [] => {
            shader::run();
            film::run();
            Ok(())
        }
        _ => Err("usage: graphics [<seed> | --validate-wgsl-dir <dir>]".to_string()),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(err) = run_cli(&args) {
        panic!("{err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "m7_graphics_{tag}_{}_{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn cli_validate_wgsl_dir_accepts_transfer_shaders_and_rejects_bad_wgsl() {
        let dir = make_temp_dir("wgsl_ok");
        let glyphs_tmpl = include_str!("../../transfer/src/bin/glyphs.wgsl");
        let glyphs_xy = glyphs_tmpl
            .replace("ATLAS_TYPE", "texture_2d")
            .replace("ATLAS_TEXEL", "xy")
            .replace("ATLAS_UV", "uv");
        std::fs::write(dir.join("fog.wgsl"), include_str!("../../transfer/src/bin/fog.wgsl")).unwrap();
        std::fs::write(dir.join("hud.wgsl"), include_str!("../../transfer/src/bin/hud.wgsl")).unwrap();
        std::fs::write(dir.join("glyphs_xy.wgsl"), glyphs_xy).unwrap();

        let res = run_cli(&[
            "--validate-wgsl-dir".to_string(),
            dir.to_string_lossy().into_owned(),
        ]);
        assert!(res.is_ok(), "validate-wgsl-dir failed: {res:?}");

        std::fs::write(dir.join("broken.wgsl"), "fn bad() -> u32 { return 1.0; }").unwrap();
        let bad_res = shader::try_validate_wgsl_dir(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(bad_res.is_err(), "broken WGSL must fail directory validation");
    }

    #[test]
    fn cli_dispatch_handles_fixture_seed_and_rejects_invalid_args() {
        let err_usage = run_cli(&["--unknown".to_string(), "a".to_string(), "b".to_string()]);
        assert!(err_usage.is_err());
        let err_seed = run_cli(&["not_a_seed".to_string()]);
        assert!(err_seed.is_err());

        let empty_dir = make_temp_dir("wgsl_empty");
        let err_empty = run_cli(&[
            "--validate-wgsl-dir".to_string(),
            empty_dir.to_string_lossy().into_owned(),
        ]);
        let _ = std::fs::remove_dir_all(&empty_dir);
        assert!(err_empty.is_err());

        let bytes = film::build_fixture_bytes(0);
        assert!(film::canonical_exr(&bytes).is_some());
    }
}
