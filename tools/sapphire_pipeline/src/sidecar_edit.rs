//! Changing one field of a source's sidecar at a person's request, every other byte left as it was:
//! `sapphire_pipeline set-foliage` (M6 G9), which the Blender add-on's foliage panel runs after each export,
//! so the only code that writes a sidecar's RON is the code that reads it.
//!
//! A sidecar may be hand-written, with comments and fields in an order of its own (the look-dev plants'
//! are), so it isn't written out again from its value: the field's text is replaced where it stands, or
//! added after the mesh settings' last field, in the text [`meta`]'s writer gives it, indented as its
//! neighbours are. The result is then read back and must be the sidecar it was with that field alone
//! changed, or nothing is written. The splice keeps comments (one that ends the last field's line stays on
//! that line), the commas as written and the file's line endings (CRLF stays CRLF); a comment alone inside
//! empty mesh settings (`Gltf(( /* … */ ))`) ends up after the new field. A source with no sidecar yet gets
//! a new one, as a cook would make it ([`preset::for_cook`]), with the field set; if a cook writes one first
//! (a watching cook sees the new file), that one is spliced into instead.
//!
//! The settings are checked as the cook checks them, by cooking the source with them to memory, even when
//! the sidecar already holds them: a clump count, a blend or a slot the bake refuses is refused here in the
//! bake's own words, before the sidecar changes.

use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use sapphire_assets::AssetId;
use sapphire_serialize::{from_ron, to_ron};

use crate::bake::foliage::FoliageSettings;
use crate::cook::{self, Cook, CookError};
use crate::meta::{self, AssetMeta, IdSource, ImportSettings, MetaError};
use crate::optimize::LodSettings;
use crate::preset;
use crate::text_tokens::{comment_end, raw_string_end, string_end, trivia};

/// What [`set_foliage`] did to the sidecar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edited {
    /// It already held these settings: nothing was written.
    Unchanged,
    /// Its `foliage` was replaced or added.
    Changed,
    /// There was none: a new one was written, with this ID.
    Created(AssetId),
}

/// Why [`set_foliage`] changed nothing.
#[derive(Debug, thiserror::Error)]
pub enum SidecarEditError {
    /// The settings themselves, in the bake's words ([`FoliageSettings::validate`]).
    #[error("{0}")]
    Invalid(&'static str),
    #[error("{}: only a glTF's or an FBX's sidecar takes foliage settings", path.display())]
    NotAMesh { path: PathBuf },
    /// The source doesn't cook with the settings: the cook's error, a slot the bake can't find included.
    #[error("{} doesn't cook with these foliage settings", path.display())]
    Cook {
        path: PathBuf,
        #[source]
        source: Box<CookError>,
    },
    #[error(transparent)]
    Meta(#[from] MetaError),
    /// The sidecar's text isn't laid out so the field can be found, or placing it there would change
    /// something else.
    #[error("{}: {why}; set its foliage by hand", path.display())]
    Unplaced { path: PathBuf, why: &'static str },
    #[error("{} appeared while its settings were being set, and was gone again when read; run it again", path.display())]
    Raced { path: PathBuf },
}

/// Sets the foliage bake of the glTF or FBX source at `source` to `foliage` in its sidecar, leaving every
/// other byte as it was (see the [module docs](self)); a source with no sidecar gets one, its ID from `ids`.
/// When the foliage builds levels and the sidecar's `lods` is the default chain a cook writes, its `lods` is
/// set to none too (M6 G2c), since a tree's levels are its bake's: a new sidecar, one a cook made and one an
/// earlier export wrote alike. A `lods` written otherwise by hand is kept, and the bake refuses the two
/// chains. A tree's levels and canopy proxy (M6 G3) and its cards' hang (M6 G10) that `foliage` leaves unset
/// (no levels, no proxy, no hang) stay as the sidecar has them: the add-on's panel sets the volume normals,
/// not those. So this can add levels or a
/// proxy, or replace the levels, but never drop them or turn a proxy off: `proxy: false` and empty `levels`
/// read as unset, and only an edit of the sidecar by hand removes them.
pub fn set_foliage(
    source: &Path,
    foliage: &FoliageSettings,
    ids: &mut IdSource,
) -> Result<Edited, SidecarEditError> {
    set_foliage_racing(source, foliage, ids, |_| ())
}

/// Where [`set_foliage_racing`] lets a test step in: just before a new sidecar is written, and, when another
/// process wrote one first, just before that one is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Race {
    Create,
    Read,
}

/// [`set_foliage`], calling `race` at each [`Race`] point (a test makes a cook win there). A sidecar that
/// appears before a new one is written, as a watching cook's does for a new file, is read and spliced into;
/// if it is gone again by then, that second race is refused.
fn set_foliage_racing(
    source: &Path,
    foliage: &FoliageSettings,
    ids: &mut IdSource,
    mut race: impl FnMut(Race),
) -> Result<Edited, SidecarEditError> {
    foliage.validate().map_err(SidecarEditError::Invalid)?;
    let path = meta::sidecar_path(source);
    if !path.exists() {
        let id = ids.next_id()?;
        let mut meta = preset::for_cook(source, id)
            .ok_or_else(|| SidecarEditError::NotAMesh { path: source.to_owned() })?;
        check(source, &mut meta, foliage)?;
        race(Race::Create);
        if meta::create(&path, &meta)? {
            return Ok(Edited::Created(id));
        }
        race(Race::Read);
        if !path.exists() {
            return Err(SidecarEditError::Raced { path });
        }
    }
    let text =
        fs::read_to_string(&path).map_err(|error| MetaError::Read { path: path.clone(), source: error })?;
    let mut meta: AssetMeta =
        from_ron(&text).map_err(|error| MetaError::Parse { path: path.clone(), source: Box::new(error) })?;
    let (had, foliage, lods_dropped) = check(source, &mut meta, foliage)?;
    if had.as_ref() == Some(&foliage) && !lods_dropped {
        return Ok(Edited::Unchanged);
    }
    let unplaced = |why| SidecarEditError::Unplaced { path: path.clone(), why };
    let mut edited = with_field(&text, &meta, "foliage").map_err(unplaced)?;
    if lods_dropped {
        edited = with_field(&edited, &meta, "lods").map_err(unplaced)?;
    }
    if from_ron::<AssetMeta>(&edited).ok().as_ref() != Some(&meta) {
        return Err(unplaced(
            "its text with the new foliage doesn't read back as the sidecar with only that changed",
        ));
    }
    meta::replace_file(&path, edited.as_bytes()).map_err(|error| MetaError::Write { path, source: error })?;
    Ok(Edited::Changed)
}

/// Sets `foliage` in `meta`, a glTF's or an FBX's sidecar, and cooks `source` with it to memory, as the cook
/// would: what the bake refuses is refused here, whether or not the sidecar already held these settings (a
/// renamed slot is caught at the export, not at the next cook). The levels, proxy and hang `meta` held stay
/// when `foliage` leaves them unset (empty `levels`, `proxy: false`, no `hang`), so they are never dropped
/// here. A foliage with levels drops a default `lods` ([`set_foliage`]). Returns the foliage `meta` held
/// before, the foliage it holds now, and whether its `lods` was dropped.
fn check(
    source: &Path,
    meta: &mut AssetMeta,
    foliage: &FoliageSettings,
) -> Result<(Option<FoliageSettings>, FoliageSettings, bool), SidecarEditError> {
    let settings = match &mut meta.importer {
        ImportSettings::Gltf(settings) | ImportSettings::Fbx(settings) => settings,
        _ => return Err(SidecarEditError::NotAMesh { path: source.to_owned() }),
    };
    let mut foliage = foliage.clone();
    if let Some(had) = &settings.foliage {
        if foliage.levels.is_empty() {
            foliage.levels.clone_from(&had.levels);
        }
        foliage.proxy |= had.proxy;
        if foliage.hang.is_none() {
            foliage.hang = had.hang;
        }
        foliage.validate().map_err(SidecarEditError::Invalid)?;
    }
    let lods_dropped = !foliage.levels.is_empty() && settings.lods == LodSettings::default();
    if lods_dropped {
        settings.lods = LodSettings::none();
    }
    let had = settings.foliage.replace(foliage.clone());
    cook::cook_mesh(source, settings, Cook::Desktop)
        .map_err(|error| SidecarEditError::Cook { path: source.to_owned(), source: Box::new(error) })?;
    Ok((had, foliage, lods_dropped))
}

/// Apply the additions made by material extraction, retaining the author's surrounding text.
pub(crate) fn with_extraction(text: &str, meta: &AssetMeta) -> Result<String, &'static str> {
    let name = match meta.importer {
        ImportSettings::Texture(_) => "class",
        ImportSettings::Vrm(_) if settings(text, "materials").is_none() => "mesh",
        _ => "materials",
    };
    let edited = with_field(text, meta, name)?;
    if from_ron::<AssetMeta>(&edited).ok().as_ref() != Some(meta) {
        return Err("the edited sidecar does not read back with just the requested changes");
    }
    Ok(edited)
}

/// The sidecar `text` with its importer settings' field `name` replaced by, or joined by,
/// `meta`'s, as `meta`'s own sidecar text writes it, in `text`'s line endings.
fn with_field(text: &str, meta: &AssetMeta, name: &str) -> Result<String, &'static str> {
    // A file whose every line ends in CRLF is edited as LF and given its CRLF back.
    if text.contains("\r\n") && text.matches('\n').count() == text.matches("\r\n").count() {
        let edited = with_field(&text.replace("\r\n", "\n"), meta, name);
        return edited.map(|edited| edited.replace('\n', "\r\n"));
    }
    let canonical = to_ron(meta).expect("an AssetMeta always serializes");
    let written = settings(&canonical, name).ok_or("the pipeline's own sidecar text has no settings")?;
    let field = written.fields.iter().find(|field| &canonical[field.name.clone()] == name);
    let field = field.ok_or("the pipeline's own sidecar text lacks the field")?;
    let value = &canonical[field.value.clone()];
    let from = indentation(&canonical, field.name.start);

    let found = settings(text, name).ok_or("its text has no settings where a sidecar holds them")?;
    let mut edited = String::with_capacity(text.len() + value.len() + 16);
    if let Some(old) = found.fields.iter().find(|field| &text[field.name.clone()] == name) {
        let to = indentation(text, old.name.start);
        edited.push_str(&text[..old.value.start]);
        let previous = &text[old.value.clone()];
        if name == "materials" && (previous.contains("//") || previous.contains("/*")) {
            // Extraction only adds bindings. Insert those entries without disturbing annotated ones.
            let before = from_ron::<AssetMeta>(text).map_err(|_| "cannot read the old bindings")?;
            let old_bindings = &before.importer.mesh().ok_or("missing mesh settings")?.materials;
            edited.push('{');
            for (slot, id) in &meta.importer.mesh().ok_or("missing mesh settings")?.materials {
                if !old_bindings.contains_key(slot) {
                    edited.push_str(&format!("\n{to}    {slot:?}: \"{id}\","));
                }
            }
            edited.push_str(previous.strip_prefix('{').ok_or("expected a material map")?);
        } else {
            edited.push_str(&indented(value, from, to));
        }
        edited.push_str(&text[old.value.end..]);
    } else if let Some(last) = found.fields.last() {
        // After the last field's comma (past any space or comment before it), or after a comma given it; then
        // past the comments that end its line, so they stay on the field they belong to. A line that ends
        // in CRLF in a file whose lines don't all ends at its `\r`, and the new field's lines take CRLF too.
        let to = indentation(text, last.name.start);
        let next = trivia(text, last.value.end);
        let (after, comma) = match text[next..].starts_with(',') {
            true => (next + 1, ""),
            false => (last.value.end, ","),
        };
        let at = rest_of_line(text, after).unwrap_or(after);
        let line_end = text[at..].find('\n').map_or(text.len(), |newline| at + newline);
        let newline = if text[..line_end].ends_with('\r') { "\r\n" } else { "\n" };
        edited.push_str(&text[..last.value.end]);
        edited.push_str(comma);
        edited.push_str(&text[last.value.end..at]);
        let field = indented(value, from, to).replace('\n', newline);
        edited.push_str(&format!("{newline}{to}{name}: {field},"));
        edited.push_str(&text[at..]);
    } else {
        // No fields yet (`Gltf(())`): the field on its own line, one step in from the line that opens them,
        // and a comment alone inside kept after it.
        let outer = indentation(text, found.interior.start);
        let to = format!("{outer}    ");
        let inside = &text[found.interior.clone()];
        edited.push_str(&text[..found.interior.start]);
        edited.push_str(&format!("\n{to}{name}: {},", indented(value, from, &to)));
        match inside.trim().is_empty() {
            true => edited.push_str(&format!("\n{outer}")),
            false => edited.push_str(inside),
        }
        edited.push_str(&text[found.interior.end..]);
    }
    Ok(edited)
}

/// The leading spaces and tabs of the line `at` is on.
fn indentation(text: &str, at: usize) -> &str {
    let start = text[..at].rfind('\n').map_or(0, |newline| newline + 1);
    let line = &text[start..];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// The end of the line `at` is on, before its `\n` or `\r\n`, if only spaces and comments come before it: the line a
/// block comment ends on, if one runs past its own.
fn rest_of_line(text: &str, mut at: usize) -> Option<usize> {
    loop {
        at = text.len() - text[at..].trim_start_matches([' ', '\t']).len();
        let Some(end) = comment_end(text, at) else { break };
        at = end;
    }
    // A `//` comment runs to the `\n`, over a `\r` before it.
    if text[at..].starts_with('\n') && text[..at].ends_with('\r') {
        at -= 1;
    }
    let rest = &text[at..];
    (rest.is_empty() || rest.starts_with('\n') || rest.starts_with("\r\n")).then_some(at)
}

/// `value`'s lines after its first moved from indentation `from` to `to`.
fn indented(value: &str, from: &str, to: &str) -> String {
    let mut lines = value.split('\n');
    let mut out = lines.next().unwrap_or_default().to_owned();
    for line in lines {
        out.push('\n');
        out.push_str(to);
        out.push_str(line.strip_prefix(from).unwrap_or(line.trim_start()));
    }
    out
}

/// A struct's fields in a RON text.
struct Struct {
    /// Between its parentheses.
    interior: Range<usize>,
    fields: Vec<Field>,
}

/// A field of a struct in a RON text: its name's and its value's bytes, the space and comments after the value left
/// out.
struct Field {
    name: Range<usize>,
    value: Range<usize>,
}

/// The settings that contain `name`, nested one level deeper for a VRM's material bindings.
fn settings(text: &str, name: &str) -> Option<Struct> {
    let document = structure(text, trivia(text, 0))?;
    let data = document.fields.iter().find(|field| &text[field.name.clone()] == "data")?;
    let data = structure(text, data.value.start)?;
    let importer = data.fields.iter().find(|field| &text[field.name.clone()] == "importer")?;
    let variant = identifier(text, importer.value.start);
    let open = trivia(text, variant);
    (text.as_bytes().get(open) == Some(&b'(')).then_some(())?;
    // A struct may carry its name before its parentheses; the pipeline writes none.
    let settings = structure(text, identifier(text, trivia(text, open + 1)))?;
    if name == "materials" && &text[importer.value.start..variant] == "Vrm" {
        let mesh = settings.fields.iter().find(|field| &text[field.name.clone()] == "mesh")?;
        return structure(text, identifier(text, mesh.value.start));
    }
    Some(settings)
}

/// The struct whose `(` is at or after `at`, past trivia: its fields at its own depth.
fn structure(text: &str, at: usize) -> Option<Struct> {
    let open = trivia(text, at);
    (text.as_bytes().get(open) == Some(&b'(')).then_some(())?;
    let (close, _) = scan(text, open + 1, Stop::Close)?;
    (text.as_bytes().get(close) == Some(&b')')).then_some(())?;
    let mut fields = Vec::new();
    let mut at = trivia(text, open + 1);
    while at < close {
        let name = at..identifier(text, at);
        if name.is_empty() {
            return None;
        }
        let colon = trivia(text, name.end);
        (text.as_bytes().get(colon) == Some(&b':')).then_some(())?;
        let start = trivia(text, colon + 1);
        let (end, value_end) = scan(text, start, Stop::Comma)?;
        let value = start..value_end;
        at = trivia(text, if text.as_bytes()[end] == b',' { end + 1 } else { end });
        fields.push(Field { name, value });
    }
    Some(Struct { interior: open + 1..close, fields })
}

/// The end of the identifier starting at `at` (`at` itself if there's none).
fn identifier(text: &str, at: usize) -> usize {
    at + text[at..].bytes().take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_').count()
}

/// Where [`scan`] stops.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// At the first `,` or closing bracket outside the brackets opened since: a value's end.
    Comma,
    /// At the first closing bracket outside them: the end of the brackets `at` is inside.
    Close,
}

/// Where the text from `at` stops (see [`Stop`]), skipping strings and comments, and where the last of it that is
/// neither space nor a comment ends; `None` if the text ends first or a bracket closes the wrong kind.
fn scan(text: &str, mut at: usize, stop: Stop) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut open = Vec::new();
    let mut last = at;
    while at < bytes.len() {
        let next = trivia(text, at);
        if next > at {
            at = next;
            continue;
        }
        match bytes[at] {
            b'"' => at = string_end(text, at)?,
            b'r' if matches!(bytes.get(at + 1), Some(b'"' | b'#')) && !is_identifier_byte(bytes, at) => {
                at = raw_string_end(text, at)?
            }
            byte @ (b'(' | b'[' | b'{') => {
                open.push(byte);
                at += 1;
            }
            byte @ (b')' | b']' | b'}') => {
                let Some(opened) = open.pop() else { return Some((at, last)) };
                if (opened, byte) != (b'(', b')')
                    && (opened, byte) != (b'[', b']')
                    && (opened, byte) != (b'{', b'}')
                {
                    return None;
                }
                at += 1;
            }
            b',' if open.is_empty() && stop == Stop::Comma => return Some((at, last)),
            _ => at += 1,
        }
        last = at;
    }
    None
}

/// Whether the byte before `at` continues an identifier, so an `r` there isn't a raw string's.
fn is_identifier_byte(bytes: &[u8], at: usize) -> bool {
    at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bake::foliage::{FoliageLevel, NormalTransfer};
    use crate::samples::foliage::tree_glb;
    use crate::test_util::TempDir;

    fn clumps(count: u32) -> FoliageSettings {
        FoliageSettings {
            normals: NormalTransfer::Clumps { count },
            slots: vec!["Leaves".to_owned()],
            ..FoliageSettings::default()
        }
    }

    /// The sample tree at `dir/tree.glb`, with `sidecar` as its sidecar's text if given.
    fn tree(dir: &TempDir, sidecar: Option<&str>) -> PathBuf {
        let source = dir.path().join("tree.glb");
        fs::write(&source, tree_glb()).unwrap();
        if let Some(text) = sidecar {
            fs::write(meta::sidecar_path(&source), text).unwrap();
        }
        source
    }

    const HAND_WRITTEN: &str = "\
// A hand-written sidecar: its comments and its order are its author's.
(
    type: \"sapphire::assets::AssetMeta\",
    version: 1,
    data: (
        id: \"b25d6067-c5cb-48c1-bf33-a7bc047e4f57\",
        importer: Gltf((
            lods: (levels: []), // no levels: they'd merge cards
            materials: {
                \"Leaves\": \"7eb3c29d-1c8c-4985-89ce-4a169b97ce3a\",
            },
            /* the old bake */ foliage: (
                normals: Hull(count: 6),
                slots: [\"Leaves\"],
                blend: 0.8,
            ),
        )),
        budget: (role: Tree),
    ),
)
";

    #[test]
    fn a_hand_written_sidecar_changes_only_its_foliage() {
        let dir = TempDir::new("sidecar-edit-hand");
        let source = tree(&dir, Some(HAND_WRITTEN));
        assert_eq!(set_foliage(&source, &clumps(5), &mut IdSource::seeded(1)).unwrap(), Edited::Changed);
        let text = fs::read_to_string(meta::sidecar_path(&source)).unwrap();
        let (before, after) = HAND_WRITTEN.split_once("/* the old bake */ foliage: ").unwrap();
        assert!(text.starts_with(&format!("{before}/* the old bake */ foliage: ")), "{text}");
        assert!(text.ends_with(&after[after.find("\n        )),").unwrap()..]), "{text}");
        let meta = meta::read(&meta::sidecar_path(&source)).unwrap();
        assert_eq!(meta.importer.mesh().unwrap().foliage, Some(clumps(5)));

        // The same settings again write nothing; others replace the field just set.
        assert_eq!(set_foliage(&source, &clumps(5), &mut IdSource::seeded(1)).unwrap(), Edited::Unchanged);
        let sphere = FoliageSettings { blend: 0.5, canopy_from: 0.25, ..FoliageSettings::default() };
        assert_eq!(set_foliage(&source, &sphere, &mut IdSource::seeded(1)).unwrap(), Edited::Changed);
        let again = fs::read_to_string(meta::sidecar_path(&source)).unwrap();
        assert!(again.starts_with(&format!("{before}/* the old bake */ foliage: ")), "{again}");
        assert_eq!(
            meta::read(&meta::sidecar_path(&source)).unwrap().importer.mesh().unwrap().foliage,
            Some(sphere)
        );
    }

    /// M6 G3: the add-on's panel sets the volume normals; a tree's levels and canopy proxy stay as the sidecar
    /// has them unless the settings name levels of their own, and a proxy is never turned off.
    #[test]
    fn a_tree_s_levels_and_proxy_stay_unless_named() {
        let dir = TempDir::new("sidecar-edit-levels");
        let levelled = HAND_WRITTEN.replace(
            "                blend: 0.8,\n            ),",
            "                blend: 0.8,\n                levels: [(cards: 0.5, wood: 0.5)],\n                proxy: true,\n            ),",
        );
        let source = tree(&dir, Some(&levelled));
        assert_eq!(set_foliage(&source, &clumps(5), &mut IdSource::seeded(1)).unwrap(), Edited::Changed);
        let read =
            || meta::read(&meta::sidecar_path(&source)).unwrap().importer.mesh().unwrap().foliage.clone();
        let kept = FoliageSettings {
            levels: vec![FoliageLevel { cards: 0.5, wood: 0.5 }],
            proxy: true,
            ..clumps(5)
        };
        assert_eq!(read(), Some(kept.clone()));
        assert_eq!(set_foliage(&source, &clumps(5), &mut IdSource::seeded(1)).unwrap(), Edited::Unchanged);
        let named = FoliageSettings { levels: vec![FoliageLevel { cards: 0.25, wood: 0.5 }], ..kept };
        assert_eq!(set_foliage(&source, &named, &mut IdSource::seeded(1)).unwrap(), Edited::Changed);
        assert_eq!(read(), Some(named));
    }

    #[test]
    fn a_sidecar_without_foliage_gains_it_after_its_last_field() {
        let dir = TempDir::new("sidecar-edit-add");
        let without = HAND_WRITTEN.replace(
            "            /* the old bake */ foliage: (\n                normals: Hull(count: 6),\n                slots: [\"Leaves\"],\n                blend: 0.8,\n            ),\n",
            "",
        );
        let source = tree(&dir, Some(&without));
        assert_eq!(set_foliage(&source, &clumps(3), &mut IdSource::seeded(1)).unwrap(), Edited::Changed);
        let text = fs::read_to_string(meta::sidecar_path(&source)).unwrap();
        let (head, tail) = without.split_once("            },\n").unwrap();
        assert!(text.starts_with(&format!("{head}            }},\n            foliage: ")), "{text}");
        assert!(text.ends_with(&format!("\n{tail}")), "{text}");
        assert_eq!(
            meta::read(&meta::sidecar_path(&source)).unwrap().importer.mesh().unwrap().foliage,
            Some(clumps(3))
        );

        // Empty mesh settings take the field on a line of its own.
        let empty = without.replace(
            &without[without.find("Gltf((").unwrap()..without.find("        )),").unwrap() + 11],
            "Gltf(()),",
        );
        fs::write(meta::sidecar_path(&source), &empty).unwrap();
        assert_eq!(set_foliage(&source, &clumps(3), &mut IdSource::seeded(1)).unwrap(), Edited::Changed);
        let meta = meta::read(&meta::sidecar_path(&source)).unwrap();
        assert_eq!(meta.importer.mesh().unwrap().foliage, Some(clumps(3)));
        assert_eq!(meta.budget, from_ron::<AssetMeta>(&empty).unwrap().budget);
    }

    #[test]
    fn the_splice_keeps_comments_commas_and_line_endings() {
        let dir = TempDir::new("sidecar-edit-splice");
        let sidecar = |mesh: &str| {
            format!(
                "(\n    type: \"sapphire::assets::AssetMeta\",\n    version: 1,\n    data: (\n        id: \"b25d6067-c5cb-48c1-bf33-a7bc047e4f57\",\n        importer: Gltf(({mesh})),\n        budget: (role: Tree),\n    ),\n)\n"
            )
        };
        let spliced = |text: &str| {
            let source = tree(&dir, Some(text));
            assert_eq!(set_foliage(&source, &clumps(3), &mut IdSource::seeded(1)).unwrap(), Edited::Changed);
            let edited = fs::read_to_string(meta::sidecar_path(&source)).unwrap();
            let meta = meta::read(&meta::sidecar_path(&source)).unwrap();
            assert_eq!(meta.importer.mesh().unwrap().foliage, Some(clumps(3)), "{edited}");
            edited
        };

        // A comment that ends the last field's line stays on that field's line.
        let commented = sidecar("\n            lods: (levels: []), // bound by the kit\n        ");
        let text = spliced(&commented);
        let (head, tail) = commented.split_once(" // bound by the kit\n").unwrap();
        assert!(text.starts_with(&format!("{head} // bound by the kit\n            foliage: ")), "{text}");
        assert!(text.ends_with(&format!(",\n{tail}")), "{text}");

        // So does one after a last field with no comma, which is given one before it; and a comment between a
        // field and its comma stays there.
        let bare = spliced(&sidecar("\n            lods: (levels: []) // bound by the kit\n        "));
        assert_eq!(bare, text);
        let block = spliced(&sidecar("\n            lods: (levels: []) /* bound by the kit */\n        "));
        assert!(block.contains("(levels: []), /* bound by the kit */\n            foliage: "), "{block}");
        let between = spliced(&sidecar("\n            lods: (levels: []) /* bound by the kit */,\n        "));
        assert!(between.contains("(levels: []) /* bound by the kit */,\n            foliage: "), "{between}");

        // A comment after the replaced value stays too.
        let old = "foliage: (normals: Hull(count: 6), slots: [\"Leaves\"])";
        for after in [" // baked by hand\n        ", " /* baked by hand */,\n        "] {
            let levels = "\n            lods: (levels: []),\n            ";
            let replaced = spliced(&sidecar(&format!("{levels}{old}{after}")));
            assert!(replaced.contains(&format!("){after}")), "{replaced}");
        }

        // A space before the comma doesn't get a second comma, and a field with none is given one.
        let spaced = spliced(&sidecar("\n            lods: (levels: []) ,\n        "));
        assert!(spaced.contains("(levels: []) ,\n            foliage: "), "{spaced}");
        let bare = spliced(&sidecar("\n            lods: (levels: [])\n        "));
        assert!(bare.contains("(levels: []),\n            foliage: "), "{bare}");

        // CRLF stays CRLF: the same splice as LF's, line for line.
        let crlf = spliced(&commented.replace('\n', "\r\n"));
        assert_eq!(crlf, text.replace('\n', "\r\n"));

        // A CRLF line in a file whose lines don't all end so ends at its `\r`, its comment kept on it, and the
        // new field's lines are CRLF too.
        let mixed = spliced(&sidecar("\n            lods: (levels: []), // bound by the kit\r\n        "));
        let (head, tail) = text.split_once("\n            foliage: ").unwrap();
        let (field, tail) = tail.split_once(",\n        )),").unwrap();
        let field = field.replace('\n', "\r\n");
        assert_eq!(mixed, format!("{head}\r\n            foliage: {field},\r\n        )),{tail}"));
        let bare = spliced(&sidecar("\n            lods: (levels: []),\r\n        "));
        assert!(bare.contains("(levels: []),\r\n            foliage: Some((\r\n"), "{bare}");
        assert!(!bare.contains("\r\r"), "{bare}");

        // A comment alone inside empty settings is kept, after the field.
        let empty = spliced(&sidecar(" /* none yet */ "));
        assert!(empty.contains("Gltf((\n            foliage: "), "{empty}");
        assert!(empty.contains(", /* none yet */ )),"), "{empty}");
    }

    #[test]
    fn a_sidecar_a_cook_writes_first_is_spliced_into() {
        let dir = TempDir::new("sidecar-edit-race");
        let source = tree(&dir, None);
        let sidecar = meta::sidecar_path(&source);
        let cook_wins = |at: Race| {
            if at == Race::Create {
                fs::write(&sidecar, HAND_WRITTEN).unwrap();
            }
        };
        let edited = set_foliage_racing(&source, &clumps(2), &mut IdSource::seeded(1), cook_wins).unwrap();
        assert_eq!(edited, Edited::Changed, "the cook's sidecar, spliced into");
        let text = fs::read_to_string(&sidecar).unwrap();
        assert!(text.starts_with("// A hand-written sidecar"), "{text}");
        let meta = meta::read(&sidecar).unwrap();
        assert_eq!(meta.id, from_ron::<AssetMeta>(HAND_WRITTEN).unwrap().id);
        assert_eq!(meta.importer.mesh().unwrap().foliage, Some(clumps(2)));

        // Won, then gone again before it is read: a second race, refused.
        fs::remove_file(&sidecar).unwrap();
        let won_and_gone = |at: Race| match at {
            Race::Create => fs::write(&sidecar, HAND_WRITTEN).unwrap(),
            Race::Read => fs::remove_file(&sidecar).unwrap(),
        };
        let result = set_foliage_racing(&source, &clumps(2), &mut IdSource::seeded(1), won_and_gone);
        assert!(matches!(result, Err(SidecarEditError::Raced { .. })), "{result:?}");
        assert!(!sidecar.exists());
    }

    #[test]
    fn levels_drop_a_default_lods_in_a_sidecar_a_cook_or_an_export_wrote_but_not_one_set_by_hand() {
        let levelled = FoliageSettings {
            levels: vec![FoliageLevel { cards: 0.5, wood: 0.5 }],
            proxy: true,
            ..clumps(4)
        };
        // A sidecar as a cook writes it, with the volume normals an earlier export set (add-on 0.4.0).
        let dir = TempDir::new("sidecar-edit-cooks-lods");
        let source = tree(&dir, None);
        let mut cooks = preset::for_cook(&source, IdSource::seeded(3).next_id().unwrap()).unwrap();
        let ImportSettings::Gltf(settings) = &mut cooks.importer else { panic!("a glTF's sidecar") };
        settings.foliage = Some(clumps(4));
        assert_eq!(settings.lods, LodSettings::default(), "a cook's sidecar names the default chain");
        let text = to_ron(&cooks).unwrap();
        let sidecar = meta::sidecar_path(&source);
        fs::write(&sidecar, &text).unwrap();
        assert_eq!(set_foliage(&source, &levelled, &mut IdSource::seeded(4)).unwrap(), Edited::Changed);
        let meta = meta::read(&sidecar).unwrap();
        let ImportSettings::Gltf(settings) = &meta.importer else { panic!("a glTF's sidecar") };
        assert_eq!((&settings.lods, &settings.foliage), (&LodSettings::none(), &Some(levelled.clone())));
        let mut expected = cooks.clone();
        let ImportSettings::Gltf(want) = &mut expected.importer else { panic!("a glTF's sidecar") };
        (want.lods, want.foliage) = (LodSettings::none(), Some(levelled.clone()));
        assert_eq!(meta, expected, "only `lods` and `foliage` changed");
        // Again: nothing to change.
        assert_eq!(set_foliage(&source, &levelled, &mut IdSource::seeded(4)).unwrap(), Edited::Unchanged);

        // A hand-written sidecar with no `lods` (the default) gets the field added after its last.
        let bare = TempDir::new("sidecar-edit-bare-lods");
        let unset =
            HAND_WRITTEN.replace("            lods: (levels: []), // no levels: they'd merge cards\n", "");
        let source = tree(&bare, Some(&unset));
        assert_eq!(set_foliage(&source, &levelled, &mut IdSource::seeded(4)).unwrap(), Edited::Changed);
        let meta = meta::read(&meta::sidecar_path(&source)).unwrap();
        assert_eq!(meta.importer.mesh().unwrap().lods, LodSettings::none());

        // Raced: the sidecar a cook writes first is given the same.
        let raced = TempDir::new("sidecar-edit-race-lods");
        let source = tree(&raced, None);
        let sidecar = meta::sidecar_path(&source);
        let cook_wins = |at: Race| {
            if at == Race::Create {
                fs::write(&sidecar, &text).unwrap();
            }
        };
        let edited = set_foliage_racing(&source, &levelled, &mut IdSource::seeded(1), cook_wins).unwrap();
        assert_eq!(edited, Edited::Changed);
        assert_eq!(meta::read(&sidecar).unwrap().importer.mesh().unwrap().lods, LodSettings::none());

        // A chain set by hand stays, and the bake refuses the two chains, the sidecar left alone.
        let chained = TempDir::new("sidecar-edit-hand-lods");
        let hand = HAND_WRITTEN.replace("lods: (levels: [])", "lods: (lock_border: true)");
        let source = tree(&chained, Some(&hand));
        let refused = set_foliage(&source, &levelled, &mut IdSource::seeded(4)).unwrap_err();
        assert!(refused.to_string().contains("doesn't cook"), "{refused}");
        assert_eq!(fs::read_to_string(meta::sidecar_path(&source)).unwrap(), hand);
    }

    #[test]
    fn a_new_sidecar_is_the_cooks_with_the_foliage() {
        let dir = TempDir::new("sidecar-edit-new");
        let source = tree(&dir, None);
        let mut ids = IdSource::seeded(7);
        let id = IdSource::seeded(7).next_id().unwrap();
        assert_eq!(set_foliage(&source, &clumps(4), &mut ids).unwrap(), Edited::Created(id));
        let meta = meta::read(&meta::sidecar_path(&source)).unwrap();
        let mut expected = preset::for_cook(&source, id).unwrap();
        let ImportSettings::Gltf(settings) = &mut expected.importer else { panic!("a glTF's sidecar") };
        settings.foliage = Some(clumps(4));
        assert_eq!(meta, expected);

        // A tree's levels are its bake's (M6 G2c): a new sidecar given levels drops the preset's default
        // `lods`, which would otherwise be refused.
        let other = TempDir::new("sidecar-edit-new-levelled");
        let source = tree(&other, None);
        let levelled = FoliageSettings {
            levels: vec![FoliageLevel { cards: 0.5, wood: 0.5 }],
            proxy: true,
            ..clumps(4)
        };
        assert!(matches!(set_foliage(&source, &levelled, &mut ids), Ok(Edited::Created(_))));
        let meta = meta::read(&meta::sidecar_path(&source)).unwrap();
        let ImportSettings::Gltf(settings) = &meta.importer else { panic!("a glTF's sidecar") };
        assert_eq!((&settings.lods, &settings.foliage), (&LodSettings::none(), &Some(levelled)));
    }

    #[test]
    fn what_the_bake_refuses_changes_nothing_and_says_why_in_its_words() {
        let dir = TempDir::new("sidecar-edit-refused");
        let source = tree(&dir, Some(HAND_WRITTEN));
        let refused = |settings: FoliageSettings| {
            let error = set_foliage(&source, &settings, &mut IdSource::seeded(1)).unwrap_err();
            assert_eq!(fs::read_to_string(meta::sidecar_path(&source)).unwrap(), HAND_WRITTEN);
            let mut words = error.to_string();
            let mut cause: Option<&dyn std::error::Error> = std::error::Error::source(&error);
            while let Some(next) = cause {
                words.push_str(&format!(": {next}"));
                cause = next.source();
            }
            words
        };
        assert_eq!(refused(clumps(65)), "foliage clump counts must be within 1..=64");
        assert_eq!(
            refused(FoliageSettings { blend: 1.5, ..clumps(2) }),
            "foliage blend must be within 0..=1"
        );
        let words = refused(FoliageSettings { slots: vec!["Petals".to_owned()], ..clumps(2) });
        assert!(
            words.contains("the foliage settings name material slot \"Petals\", but the source's slots are"),
            "{words}"
        );

        // Settings the sidecar already holds are checked too: a slot renamed in the source is caught.
        let petals = HAND_WRITTEN.replace("slots: [\"Leaves\"]", "slots: [\"Petals\"]");
        fs::write(meta::sidecar_path(&source), &petals).unwrap();
        let held = FoliageSettings {
            normals: NormalTransfer::Hull { count: 6 },
            slots: vec!["Petals".to_owned()],
            ..FoliageSettings::default()
        };
        let error = set_foliage(&source, &held, &mut IdSource::seeded(1)).unwrap_err();
        assert!(matches!(error, SidecarEditError::Cook { .. }), "{error:?}");
        assert_eq!(fs::read_to_string(meta::sidecar_path(&source)).unwrap(), petals);

        // Not a mesh's source.
        let ramp = dir.path().join("ramp.png");
        fs::write(&ramp, b"").unwrap();
        assert!(matches!(
            set_foliage(&ramp, &clumps(2), &mut IdSource::seeded(1)),
            Err(SidecarEditError::NotAMesh { .. })
        ));
    }

    #[test]
    fn the_scanner_skips_strings_and_comments() {
        let text = "( a: \"),\\\"\", b: r#\"(\"#, /* ) /* nested ) */ */ c: [1, (2, 3)], // ),\n d: {\"k\": (x: 1)} )";
        let found = structure(text, 0).unwrap();
        let names: Vec<&str> = found.fields.iter().map(|field| &text[field.name.clone()]).collect();
        assert_eq!(names, ["a", "b", "c", "d"]);
        let values: Vec<&str> = found.fields.iter().map(|field| &text[field.value.clone()]).collect();
        assert_eq!(values, ["\"),\\\"\"", "r#\"(\"#", "[1, (2, 3)]", "{\"k\": (x: 1)}"]);
        assert!(structure("( a: (b: 1] )", 0).is_none(), "a bracket that closes the wrong kind");
        assert!(structure("( a: (b: 1 )", 0).is_none(), "a text that ends first");
    }
}
