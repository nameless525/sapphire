//! The editor's Luau (M6 T20, spec §5.28): scripts for bulk edits and checks, `<name>.edit.luau`, which
//! `sapphire_editor --run` runs with no window.
//!
//! Owns:
//!
//! - [`EditorVm`]: the VM. Luau with `string`, `table`, `math`, `utf8`, `bit32`, `buffer` and `debug.traceback`
//!   and nothing that reaches outside it (no `os`, `io`, `require`, `loadstring`, `getfenv`, `setfenv` or
//!   coroutines), Luau's sandbox on (the globals read-only, each script a fresh environment of its own), a memory
//!   limit, and a budget of calls and loops counted in interrupts, never by a clock (R2), whose end is an error
//!   naming the script's line. The VM stays usable after any error.
//! - [`Host`]: what the editor implements for a script, and the `editor` table a script sees of it:
//!   `editor.run(command)`, the editor's own command as a script of commands spells it; `editor.get(document,
//!   path)` and `editor.keys(document, path)`, a value or a list's or struct's keys at a property path, the paths
//!   `SetProperty` takes; `editor.documents(kind)`; and `editor.step(label, fn)`, which makes what `fn` does one
//!   step of undo, or nothing at all if it raises. `print` writes to the log.
//!
//! Doesn't own: the commands, the documents and their history, which are the editor's and `sapphire_document`'s;
//! the simulation's VM (`sapphire_script`), with which it shares nothing but `mlua`, since a script here never
//! runs in a game, a replay or a shipped build; or cooking a script, which is `sapphire_bytecode`'s for the
//! simulation's scripts only (the cook passes a `.edit.luau` over). It links no simulation, renderer or egui.

mod host;
mod vm;

pub use host::{Host, Key, Listed, Read};
pub use vm::{EditorVm, Limits, ScriptError};

/// What an editor script's file name ends with: `.luau`, but not a gameplay script, so the cook passes it over
/// (`sapphire_pipeline::script::is_source` holds the same suffix).
pub const SUFFIX: &str = ".edit.luau";
