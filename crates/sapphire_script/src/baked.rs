//! The Luau this build runs, compiled before the build was: the prelude, every script and every dialogue's
//! conditions, as the pinned compiler made them (`content/baked/`).
//!
//! `SAPPHIRE_BAKE_SCRIPTS=1 cargo test -p sapphire_pipeline --test scripts_baked` makes all of them again, and
//! that test, without the variable, compiles every source and holds each file here to the bytes it gets, on
//! every platform CI has. It also holds the list: no source without its baked copy, and no copy without its
//! source.
//!
//! **What runs.** A shipping build has these and no compiler. A build with the `compile` feature, a
//! development one, takes the same bytes unless there's an edit, so both run one thing: an edit is text a tool
//! or hot reload brought, a source changed since the last bake, or a dialogue whose conditions aren't one of
//! [`CONDITIONS`], and those it compiles.
//!
//! **A dialogue's conditions** are found by the digest of their source, which the cooked dialogue carries
//! (`DialoguePresentation::source`). That source lists the flags it reads and then every condition in order, so
//! one digest covers all of them, and the bind holds what the chunk makes to the graph's count. So a patch may
//! change a dialogue's lines, graph and voices as long as its conditions stay the same, in the same order. A
//! shipping build refuses any others by the dialogue's name, and the release tool refuses to make that patch
//! (`sapphire_pipeline::release`). That's a stopgap: typed conditions, which are data (M7's `.sdialogue`
//! version 5), take no compiler and lift it.

use mlua::ffi;
use sapphire_bytecode::{CookError, CookedScript, SCAN_VERSION};
use sapphire_dialogue::DialoguePresentation;

use crate::vm::VmError;

/// The list, which the bake writes. It's content like what it lists, and names the game's bosses, which no
/// engine source does.
mod index {
    use super::{Baked, BakedConditions};

    include!("../../../content/baked/index.inc");
}

/// One source and what it compiled to.
struct Baked {
    /// The source's path from the repository's root.
    path: &'static str,
    /// The BLAKE3 of the text it was compiled from, in hex.
    #[cfg(feature = "compile")]
    source: &'static str,
    chunk: &'static [u8],
    /// The source as it stands, for a build that can compile one changed since.
    #[cfg(feature = "compile")]
    text: &'static str,
}

/// A dialogue's conditions.
pub(crate) struct BakedConditions {
    /// The BLAKE3 of the source its cook writes ([`DialoguePresentation::source`]), in hex.
    source: &'static str,
    chunk: &'static [u8],
}

/// Every dialogue's conditions this build has.
pub(crate) const CONDITIONS: &[BakedConditions] = index::CONDITIONS;

// Bytes of one Luau are only safe in the same one, and only as good as the scan that passed them.
const _: () = {
    let Some(linked) = ffi::luau_version() else { panic!("mlua-sys says no Luau version") };
    assert!(
        same(index::LUAU, linked),
        "another Luau compiled content/baked/: SAPPHIRE_BAKE_SCRIPTS=1 cargo test -p sapphire_pipeline --test scripts_baked"
    );
    assert!(
        index::SCAN == SCAN_VERSION,
        "another scan passed content/baked/: SAPPHIRE_BAKE_SCRIPTS=1 cargo test -p sapphire_pipeline --test scripts_baked"
    );
};

const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut at = 0;
    while at < a.len() && at < b.len() && a[at] == b[at] {
        at += 1;
    }
    at == a.len() && at == b.len()
}

/// Whether `text` is what a baked copy was compiled from.
fn is_source(text: &str, digest: &str) -> bool {
    blake3::hash(text.as_bytes()).to_hex().as_str() == digest
}

/// The one way a script or a dialogue's conditions that nothing compiled in this process reach a VM, which
/// scans them as it loads them. Private, and called on `index`'s tables alone (a test's made-up row is made of
/// them). Two more chunks are part of the executable and load with no scan: [`prelude`]'s, and the one `mlua`
/// runs as it makes a VM (third_party/mlua-sys/SOURCE.md).
fn trusted(chunk: &'static [u8]) -> CookedScript {
    // SAFETY: `chunk` is one of `index`'s, part of this executable, so whoever could change it could change
    // the code that reads it. The pinned compiler made it, of the Luau linked here (the assertion above), and
    // `scripts_baked` compiles each source again and compares every byte, so what's committed is that
    // compiler's whole, unedited output.
    unsafe { CookedScript::from_trusted_bytes(chunk.to_vec()) }
}

/// The prelude's bytecode. It writes the globals the sandbox then closes, which the scan refuses in a script,
/// so it isn't a [`CookedScript`].
pub(crate) fn prelude() -> Result<&'static [u8], CookError> {
    #[cfg(feature = "compile")]
    {
        use std::sync::LazyLock;

        use sapphire_bytecode::compile::{SHIPPING_LEVEL, compile_unchecked};

        /// The prelude compiled, if it's changed since the last bake: once, for every VM.
        static EDITED: LazyLock<Option<Result<Vec<u8>, CookError>>> = LazyLock::new(|| {
            let changed = !is_source(index::PRELUDE.text, index::PRELUDE.source);
            changed.then(|| compile_unchecked(index::PRELUDE.text, SHIPPING_LEVEL))
        });
        if let Some(edited) = &*EDITED {
            return edited.as_deref().map_err(Clone::clone);
        }
    }
    Ok(index::PRELUDE.chunk)
}

/// The script at `path`, from the repository's root.
///
/// # Errors
///
/// If this build has none by that path: never an unscripted fight in its place.
pub(crate) fn script(path: &str) -> Result<CookedScript, VmError> {
    let baked = index::SCRIPTS
        .iter()
        .find(|script| script.path == path)
        .ok_or_else(|| VmError::NotBaked { path: path.to_owned() })?;
    #[cfg(feature = "compile")]
    if !is_source(baked.text, baked.source) {
        return Ok(sapphire_bytecode::cook(baked.text)?);
    }
    Ok(trusted(baked.chunk))
}

/// The conditions `dialogue`, called `name`, asks, out of `held`: [`CONDITIONS`], but in a test.
///
/// # Errors
///
/// If this build holds none of that source, naming the dialogue. With `compile` a source it doesn't hold is
/// compiled, and refused if that fails.
pub(crate) fn conditions(
    held: &[BakedConditions],
    dialogue: &DialoguePresentation,
    #[cfg_attr(feature = "compile", expect(unused_variables, reason = "only a build that refuses says it"))]
    name: &str,
) -> Result<CookedScript, VmError> {
    if let Some(baked) = held.iter().find(|baked| is_source(&dialogue.source, baked.source)) {
        return Ok(trusted(baked.chunk));
    }
    #[cfg(feature = "compile")]
    return Ok(sapphire_bytecode::cook(&dialogue.source)?);
    #[cfg(not(feature = "compile"))]
    Err(VmError::ConditionsNotBaked { name: name.to_owned() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenarios::ward_guide;
    use crate::{Limits, ScriptHost};

    #[test]
    fn a_dialogue_binds_only_the_chunk_baked_for_it() {
        let host = ScriptHost::new(Limits::default()).expect("a VM");
        let guide = ward_guide();
        assert_eq!(host.bind_conditions(&guide, "=the guide").expect("binds").len(), 2);

        // A graph that asks another number than its source makes.
        let mut short = guide.clone();
        short.presentation.conditions = 3;
        let refused = host.bind_conditions(&short, "=the guide").err().expect("a count apart").to_string();
        assert!(
            refused.contains("`the guide`'s chunk makes 2 conditions where its graph asks 3"),
            "{refused}"
        );
        // Another source's chunk under this one's digest: a script's, which makes no conditions.
        let row = index::CONDITIONS.iter().find(|row| is_source(&guide.presentation.source, row.source));
        let source = row.expect("the guide's conditions are baked").source;
        let crossed = [BakedConditions { source, chunk: index::SCRIPTS[0].chunk }];
        assert!(host.bind_conditions_among(&crossed, &guide, "=the guide").is_err(), "a script's chunk");
    }

    /// Conditions no row holds are an edit to a build with a compiler. One without refuses them, which
    /// `game_combat`'s `shipping_scripts` test holds, since this crate's own tests need the compiler.
    #[cfg(feature = "compile")]
    #[test]
    fn conditions_this_build_wasnt_made_with_are_an_edit() {
        let made = conditions(&[], &ward_guide().presentation, "the guide").expect("compiles");
        assert_eq!(made.as_ref(), index::CONDITIONS[0].chunk, "the bytes the bake kept");
    }

    #[test]
    fn a_script_this_build_wasnt_made_with_is_an_error() {
        let missing = script("content/combat/nobody.luau").expect_err("nothing to run");
        assert!(missing.to_string().contains("content/combat/nobody.luau"), "{missing}");
    }
}
