//! What a script reaches of the editor: the [`Host`] the editor implements, and the values that cross.

/// A value a script reads at a property path: a document's leaf as Luau has it.
#[derive(Clone, Debug, PartialEq)]
pub enum Read {
    /// An `Option` holding nothing.
    Nil,
    Bool(bool),
    /// Any number a document holds, as Luau's one kind of number.
    Number(f64),
    /// A string, a name, an ID, or the name of an enum's variant that holds nothing.
    Text(String),
}

/// One of the keys under a path: what a path's next step names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    /// A struct's field, or a list's entry by its ID or name: a string to Luau, spelled after the path as
    /// `.field` or `["name"]`.
    Name(String),
    /// A list's entry by its place, from 0 as a path counts: a number to Luau, spelled `[n]`.
    Index(usize),
}

/// A document a listing names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub path: String,
    /// Its asset ID, if it has a sidecar.
    pub id: Option<String>,
}

/// What the editor does for a script. Each `Err` is why, which the VM raises at the script's line. A document is
/// named by its path, from the script's folder if relative, or by its asset ID; an open one is read as it is now,
/// with its edits.
pub trait Host {
    /// Runs a command, as a script of commands spells it: `Open("a.zone.ron")`, `Undo`.
    fn run(&mut self, command: &str) -> Result<(), String>;
    /// The value at `path` in a document.
    fn get(&mut self, document: &str, path: &str) -> Result<Read, String>;
    /// The keys of what's at `path` in a document: a list's entries, a struct's fields.
    fn keys(&mut self, document: &str, path: &str) -> Result<Vec<Key>, String>;
    /// The documents of a kind, open or under the editor's roots, by path.
    fn documents(&mut self, kind: &str) -> Result<Vec<Listed>, String>;
    /// Starts a step: what follows until [`Self::end_step`] is one step of undo, across every document it edits.
    fn begin_step(&mut self, label: &str) -> Result<(), String>;
    /// Ends the step under way.
    fn end_step(&mut self) -> Result<(), String>;
    /// Takes back the step under way, every document to where it was when the step began.
    fn cancel_step(&mut self);
}
