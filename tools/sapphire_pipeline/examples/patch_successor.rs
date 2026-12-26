//! Makes a patch's two releases out of one cook, for rehearsing what a small patch costs a player (exit test 8,
//! `docs/m6-exit-run.md`; `tools/patch_rehearsal/prepare.py` drives it):
//!
//! ```text
//! cargo run --profile tools -p sapphire_pipeline --example patch_successor -- cut <cook> <pack> [<cap>]
//! cargo run --profile tools -p sapphire_pipeline --example patch_successor -- edit <cook> <pack> [<cap>]
//! ```
//!
//! - `cut` reads the pack named `<pack>` out of the cook's directory, in however many parts it has, and writes it
//!   again cut at `<cap>` bytes (the packer's [`PART_CAP`] by default), every stored block kept. A cook is cut at
//!   the packer's cap already, so this is for trying another: a small district at a small cap comes out in parts.
//! - `edit` makes the successor: one byte flipped in each block of one texture and of each of its levels, encoded
//!   again as the packer encodes them, the pack cut again at `<cap>`, and one shipped document given another
//!   comment. The texture is drawn by a fixed seed from those with the most levels, so one cook always gives one
//!   patch. Only the parts whose bytes change are written, each as a new file, so a successor cloned from its
//!   release never writes through to it.
//!
//! Both modes preserve the target when rewriting the unsigned manifest for `sapphire_pipeline release`
//! to sign. Each prints one line per part with its name, assets, bytes and whether this run wrote it.

#![allow(clippy::print_stdout)]

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use anyhow::{Context as _, bail, ensure};
use sapphire_assets::manifest::{self, Manifest};
use sapphire_assets::pack::{self, BLOCK_SIZE, PackAsset, PackReader, StoredBlock, write_part};
use sapphire_assets::texture_level::{MAX_LEVELS, TextureLevel};
use sapphire_assets::{AssetId, AssetKind};
use sapphire_pipeline::cook::Cook;
use sapphire_pipeline::pack::{Cut, PART_CAP, ZSTD_LEVEL, cut};
use sapphire_pipeline::release::write_manifest;

/// A shipped document a patch may change, which nothing in the simulation reads.
pub const DOCUMENT: &str = "documents/ui/menus.ron";

/// What draws the edited texture: the same cook gives the same patch on every run.
const SEED: u64 = 0x5151;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    run(&args)
}

/// Runs the example on its arguments.
pub fn run(args: &[&str]) -> anyhow::Result<()> {
    let (mode, dir, name, cap) = match *args {
        [mode, dir, name] => (mode, Path::new(dir), name, PART_CAP),
        [mode, dir, name, cap] => (mode, Path::new(dir), name, cap.parse().context("the cap, in bytes")?),
        _ => bail!("patch_successor takes `cut|edit <cook directory> <pack> [<cap in bytes>]`"),
    };
    let path = dir.join(manifest::FILE_NAME);
    let bytes = fs::read(&path).with_context(|| path.display().to_string())?;
    let cook = Manifest::read(&bytes)?.cook.parse::<Cook>()?;
    let mut assets = read_pack(dir, name)?;
    match mode {
        "cut" => {}
        "edit" => {
            edit_one_texture(&mut assets)?;
            edit_document(&dir.join(DOCUMENT))?;
        }
        other => bail!("patch_successor has no mode `{other}`: `cut` or `edit`"),
    }
    write_cut(dir, name, assets, cap)?;
    write_manifest(dir, cook)?;
    Ok(())
}

/// Every asset of the pack `name` in `dir`, from each of its parts, in ID order, its blocks as stored.
fn read_pack(dir: &Path, name: &str) -> anyhow::Result<Vec<PackAsset>> {
    let mut assets = Vec::new();
    let (mut part, mut parts) = (0, 1);
    while part < parts {
        let path = dir.join(pack::file_name(&pack::part_name(name, part)));
        let bytes = fs::read(&path).with_context(|| path.display().to_string())?;
        let reader = PackReader::new(&bytes).with_context(|| path.display().to_string())?;
        let toc = reader.toc();
        parts = toc.header().parts;
        let names: HashMap<AssetId, &str> = toc.named().map(|(entry, name)| (entry.id, name)).collect();
        assets.extend(toc.entries().iter().map(|entry| {
            PackAsset {
                id: entry.id,
                kind: entry.kind,
                codec: entry.codec,
                dependencies: toc.dependencies(entry).to_vec(),
                size: entry.size,
                hash: entry.hash,
                blocks: toc
                    .blocks(entry)
                    .iter()
                    .map(|block| {
                        let range = block.range();
                        StoredBlock {
                            codec: block.codec,
                            hash: block.hash,
                            bytes: bytes[range.start as usize..range.end as usize].to_vec(),
                        }
                    })
                    .collect(),
                pipeline_keys: toc.pipeline_keys_of(entry).to_vec(),
                name: names.get(&entry.id).map(|&name| name.to_owned()),
            }
        }));
        part += 1;
    }
    assets.sort_unstable_by_key(|asset| asset.id);
    Ok(assets)
}

/// Flips a byte in each block of one texture with the most levels and of each of its levels.
fn edit_one_texture(assets: &mut [PackAsset]) -> anyhow::Result<()> {
    let places: HashMap<AssetId, usize> =
        assets.iter().enumerate().map(|(index, asset)| (asset.id, index)).collect();
    let with_levels: Vec<Vec<usize>> = assets
        .iter()
        .enumerate()
        .filter(|(_, asset)| asset.kind == AssetKind::Texture)
        .map(|(index, asset)| {
            let levels = (0..MAX_LEVELS).map_while(|level| places.get(&TextureLevel::id(asset.id, level)));
            std::iter::once(index).chain(levels.copied()).collect()
        })
        .collect();
    let most = with_levels.iter().map(Vec::len).max().context("the pack holds no texture to edit")?;
    let candidates: Vec<&Vec<usize>> = with_levels.iter().filter(|chosen| chosen.len() == most).collect();
    let chosen = candidates[(draw(SEED) % candidates.len() as u64) as usize];
    let mut stored = 0;
    for &index in chosen {
        let edited = edited(&assets[index])?;
        stored += edited.stored_len();
        assets[index] = edited;
    }
    println!(
        "edited texture {} and {} levels: {stored} bytes stored",
        assets[chosen[0]].id,
        chosen.len() - 1
    );
    Ok(())
}

/// The first number xorshift64* gives from `state`.
fn draw(mut state: u64) -> u64 {
    state ^= state >> 12;
    state ^= state << 25;
    state ^= state >> 27;
    state.wrapping_mul(0x2545_f491_4f6c_dd1d)
}

/// `asset` with a byte of each block flipped, encoded as the packer encodes it.
fn edited(asset: &PackAsset) -> anyhow::Result<PackAsset> {
    let whole = pack::write_pack(vec![asset.clone()])?;
    let mut bytes = PackReader::new(&whole)?.read(asset.id)?.to_vec();
    for (block, chunk) in bytes.chunks_mut(BLOCK_SIZE).enumerate() {
        let at = (block * 7919 + 13) % chunk.len();
        chunk[at] ^= 0x5b;
    }
    let mut edited =
        PackAsset::encode(asset.id, asset.kind, asset.codec, &bytes, asset.dependencies.clone(), ZSTD_LEVEL)?;
    edited.pipeline_keys.clone_from(&asset.pipeline_keys);
    edited.name.clone_from(&asset.name);
    Ok(edited)
}

/// Adds a comment to the document at `path`, as a new file.
fn edit_document(path: &Path) -> anyhow::Result<()> {
    let mut text = fs::read_to_string(path).with_context(|| path.display().to_string())?;
    text.push_str("\n// A patch rehearsal's edit.\n");
    fs::remove_file(path)?;
    fs::write(path, text)?;
    Ok(())
}

/// Cuts `assets` into parts of at most `cap` bytes and writes each part whose bytes changed, removing the files of
/// parts the pack no longer has.
fn write_cut(dir: &Path, name: &str, assets: Vec<PackAsset>, cap: u64) -> anyhow::Result<()> {
    let Cut { parts, stamp } = cut(assets.iter(), cap)?;
    let count = u32::try_from(parts.len())?;
    let mut slots: Vec<Option<PackAsset>> = assets.into_iter().map(Some).collect();
    let mut written = 0;
    for (part, members) in (0..count).zip(parts) {
        let part_name = pack::part_name(name, part);
        let path = dir.join(pack::file_name(&part_name));
        let members: Vec<PackAsset> = members.iter().filter_map(|&index| slots[index].take()).collect();
        let held = members.len();
        let bytes = write_part(members, part, count, stamp)?;
        let kept = fs::read(&path).is_ok_and(|current| current == bytes);
        if !kept {
            if path.exists() {
                fs::remove_file(&path)?;
            }
            fs::write(&path, &bytes)?;
            written += bytes.len();
        }
        println!("{part_name} {held} assets {} bytes {}", bytes.len(), if kept { "kept" } else { "written" });
    }
    ensure!(slots.iter().all(Option::is_none), "the cut left an asset in no part");
    for part in count.. {
        let path = dir.join(pack::file_name(&pack::part_name(name, part)));
        if !path.exists() {
            break;
        }
        fs::remove_file(&path)?;
    }
    println!("{name}: {count} parts, {written} bytes written");
    Ok(())
}
