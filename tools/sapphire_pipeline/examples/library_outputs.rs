//! Report unnamed standalone library meshes and sounds with no pack dependency or explicit ID
//! in the supplied game, tool and test roots. Run once per cook, for example
//!
//! ```text
//! cargo run -p sapphire_pipeline --example library_outputs -- target/content/desktop content/third_party content game apps tools crates
//! ```
//!
//! Review candidates manually. A computed ID can escape a text search, and an assembly can
//! still need a source by filename even when the standalone output is unused.

#![allow(clippy::print_stdout)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use sapphire_assets::pack::PackReader;
use sapphire_assets::{AssetId, AssetKind};
use sapphire_pipeline::meta;

fn visit(root: &Path, action: &mut impl FnMut(&Path) -> Result<()>) -> Result<()> {
    for entry in fs::read_dir(root).with_context(|| root.display().to_string())? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            visit(&entry.path(), action)?;
        } else if kind.is_file() {
            action(&entry.path())?;
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [packs, library, roots @ ..] = args.as_slice() else {
        bail!("library_outputs <cook directory> <library directory> <source roots...>");
    };
    anyhow::ensure!(!roots.is_empty(), "supply the game, document, tool and test roots");
    let mut claimed = BTreeSet::<AssetId>::new();
    let mut outputs = BTreeMap::new();
    for entry in fs::read_dir(packs)? {
        let path = entry?.path();
        if path.extension().is_none_or(|ext| ext != "spack") {
            continue;
        }
        let bytes = fs::read(&path)?;
        let pack = PackReader::new(&bytes).with_context(|| path.display().to_string())?;
        let toc = pack.toc();
        claimed.extend(toc.named().map(|(entry, _)| entry.id));
        for entry in toc.entries() {
            claimed.extend(toc.dependencies(entry));
            if matches!(entry.kind, AssetKind::Mesh | AssetKind::Sound) {
                let stored: u64 = toc.blocks(entry).iter().map(|block| u64::from(block.stored_len)).sum();
                outputs.insert(entry.id, (path.clone(), stored));
            }
        }
    }
    for root in roots {
        visit(root, &mut |path| {
            if matches!(path.extension().and_then(|s| s.to_str()), Some("rs" | "ron" | "py" | "toml")) {
                let text = fs::read_to_string(path).with_context(|| path.display().to_string())?;
                let tokens = text.split(|c: char| !c.is_ascii_hexdigit() && c != '-');
                claimed.extend(tokens.filter(|s| s.len() == 36).filter_map(|s| s.parse::<AssetId>().ok()));
            }
            Ok(())
        })?;
    }
    let mut candidates = BTreeMap::new();
    visit(library, &mut |path| {
        if path.extension().is_some_and(|ext| ext == "meta") {
            let id = meta::read(path)?.id;
            if let Some((pack, bytes)) = outputs.get(&id)
                && !claimed.contains(&id)
            {
                candidates.insert(path.to_owned(), (id, pack, bytes));
            }
        }
        Ok(())
    })?;
    println!("sidecar\tid\tpack\tstored_bytes");
    for (path, (id, pack, bytes)) in candidates {
        println!("{}\t{id}\t{}\t{bytes}", path.display(), pack.display());
    }
    Ok(())
}
