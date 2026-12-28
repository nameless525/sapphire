//! Replay and testkit outputs must stay disjoint from their inputs. Sharing this source
//! keeps the headless runner independent of the testkit and its image comparison libraries.

use std::path::Path;

use sapphire_core::path::resolve_existing_prefix;

/// Require output and inputs to have disjoint trees. No filesystem writes happen here.
pub(crate) fn disjoint(out: &Path, inputs: &[&Path]) -> Result<(), String> {
    let output =
        resolve_existing_prefix(out).map_err(|error| format!("resolving {}: {error}", out.display()))?;
    for input in inputs {
        let source = resolve_existing_prefix(input)
            .map_err(|error| format!("resolving {}: {error}", input.display()))?;
        if output.starts_with(&source) || source.starts_with(&output) {
            return Err(format!(
                "output {} overlaps input {}; choose disjoint directories",
                out.display(),
                input.display()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_equal_ancestor_descendant_and_lexical_aliases_without_writing() {
        let root = std::env::temp_dir().join(format!("sapphire_output_paths_{}", std::process::id()));
        let input = root.join("source");
        let output = root.join("output");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&input).unwrap();
        std::fs::create_dir(&output).unwrap();
        let marker = output.join("unrelated");
        std::fs::write(&marker, b"held").unwrap();
        for output in [input.clone(), root.clone(), input.join("nested"), root.join("new/../source")] {
            assert!(disjoint(&output, &[&input]).is_err(), "{}", output.display());
        }
        assert!(disjoint(&output, &[&input]).is_ok());
        assert!(disjoint(&output.join("new"), &[&input]).is_ok());
        assert!(disjoint(&root.join("source-backup"), &[&input]).is_ok());
        assert!(disjoint(&output, &[&input, &output.join("other")]).is_err());
        assert_eq!(std::fs::read(marker).unwrap(), b"held");
        assert!(!input.join("nested").exists() && !output.join("new").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
