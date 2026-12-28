//! The VM: Luau with an allowlist of globals, read-only, on a count rather than a clock.

use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use mlua::chunk::ChunkMode;
use mlua::{Error, Lua, LuaOptions, StdLib, Table, Value, Variadic, VmState};

use crate::host::{Host, Key, Listed, Read};

/// Globals a script may reach. Anything else, now or in a later Luau or `mlua` (which adds `require` and
/// `loadstring` of its own), is gone before the sandbox closes.
const GLOBALS: &[&str] = &[
    "assert",
    "bit32",
    "buffer",
    "debug",
    "error",
    "getmetatable",
    "ipairs",
    "math",
    "next",
    "pairs",
    "pcall",
    "print",
    "rawequal",
    "rawget",
    "rawlen",
    "rawset",
    "select",
    "setmetatable",
    "string",
    "table",
    "tonumber",
    "tostring",
    "type",
    "typeof",
    "unpack",
    "utf8",
    "xpcall",
];

/// What stays of `debug`: a traceback, for a script's own error messages. The rest reads and writes other
/// functions' locals and upvalues, which the sandbox is there to keep apart.
const DEBUG: &[&str] = &["traceback"];

/// The log's target for `print`.
const LOG: &str = "sapphire::editor_script";

/// The `editor` table a script sees: each function calls the host's raw one and raises what it refuses at the
/// script's line (level 3: past `check` and the function), as a string a `pcall` can read, rather than the
/// userdata a Rust error is to Luau. Frozen, so a script can't put its own in.
const EDITOR: &str = r#"
local raw = ...
local function check(ok, value, located)
    if not ok then
        error(value, if located then 0 else 3)
    end
    return value
end
return table.freeze({
    run = function(command)
        check(raw.run(command))
    end,
    get = function(document, path)
        return check(raw.get(document, path))
    end,
    keys = function(document, path)
        return check(raw.keys(document, path))
    end,
    documents = function(kind)
        return check(raw.documents(kind))
    end,
    step = function(label, body)
        check(raw.step(label, body))
    end,
})
"#;

/// [`EDITOR`]'s chunk name, which [`place`] passes over.
const EDITOR_NAME: &str = "=editor";

/// How much one script may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Bytes the VM may hold.
    pub memory: usize,
    /// Calls and loop back-edges one script may make, counted by Luau's interrupt, before it's ended. A count, so
    /// a budget ends a script at the same place on every run and under any load.
    pub interrupts: u64,
}

impl Default for Limits {
    /// 256 MiB, far past what a script's own tables come to (the documents stay the editor's, read a value at a
    /// time), and 50 million interrupts: a loop spinning on nothing reaches it in a few seconds on a Mac, and a
    /// pass over every placement of the benchmark's district, a few calls each, spends under a million.
    fn default() -> Self {
        Self { memory: 256 << 20, interrupts: 50_000_000 }
    }
}

/// Why a script stopped. Each message names the script's file and line where the VM knows them.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ScriptError {
    /// The source isn't Luau.
    #[error("{0}")]
    Syntax(String),
    /// The script raised, or a call to the editor did: a refused command, a path that leads nowhere.
    #[error("{0}")]
    Raised(String),
    /// It made more calls and loops than [`Limits::interrupts`].
    #[error("{0}")]
    OverBudget(String),
    /// It asked for more than [`Limits::memory`].
    #[error("{name}: the script asked for more than its {limit} bytes of memory")]
    OutOfMemory { name: String, limit: usize },
    /// The VM couldn't be made: a bug here.
    #[error("the editor's Luau didn't start: {0}")]
    Vm(String),
}

/// What's counted of the script running: shared with the interrupt, which `mlua` holds to `Send`.
#[derive(Debug, Default)]
struct Budget {
    spent: AtomicU64,
    over: AtomicBool,
}

/// The editor's VM. One runs any number of scripts, one at a time, each in an environment of its own, and stays
/// usable after any of them fails.
pub struct EditorVm {
    lua: Lua,
    budget: Arc<Budget>,
    limits: Limits,
}

impl std::fmt::Debug for EditorVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditorVm").field("limits", &self.limits).finish_non_exhaustive()
    }
}

impl EditorVm {
    /// A sandboxed VM with nothing loaded: the allowlist applied, `print` sent to the log, the globals frozen, the
    /// budget's interrupt set and the memory limit on.
    pub fn new(limits: Limits) -> Result<Self, ScriptError> {
        Self::make(limits).map_err(|error| ScriptError::Vm(error.to_string()))
    }

    fn make(limits: Limits) -> Result<Self, Error> {
        let libraries = StdLib::STRING
            | StdLib::TABLE
            | StdLib::MATH
            | StdLib::UTF8
            | StdLib::BIT
            | StdLib::BUFFER
            | StdLib::DEBUG;
        // A Rust panic in a call to the editor goes on unwinding, past a script's `pcall` too: a script never runs
        // on past an editor that panicked half way through a command, and the host's `Drop` takes back its step.
        let lua = Lua::new_with(libraries, LuaOptions::new().catch_rust_panics(false))?;
        let globals = lua.globals();
        globals.raw_set("print", lua.create_function(print)?)?;
        keep_only(&globals, GLOBALS)?;
        keep_only(&globals.raw_get::<Table>("debug")?, DEBUG)?;
        lua.sandbox(true)?;
        let budget = Arc::new(Budget::default());
        let counted = Arc::clone(&budget);
        let most = limits.interrupts;
        lua.set_interrupt(move |lua| {
            // Once over, every interrupt raises: a `pcall` that caught the first ends at the next loop.
            if counted.spent.fetch_add(1, Ordering::Relaxed) < most && !counted.over.load(Ordering::Relaxed) {
                return Ok(VmState::Continue);
            }
            counted.over.store(true, Ordering::Relaxed);
            Err(Error::runtime(format!(
                "{}the script made more than its {most} calls and loops",
                place(lua, 0).unwrap_or_default()
            )))
        });
        lua.set_memory_limit(limits.memory)?;
        Ok(Self { lua, budget, limits })
    }

    /// How much one script may do.
    #[must_use]
    pub const fn limits(&self) -> Limits {
        self.limits
    }

    /// Runs a script's source, called `name` in its errors (its file's path), against the editor `host`. The
    /// script sees a fresh environment over the frozen globals, with `editor` in it; whatever it leaves there is
    /// gone when it ends.
    pub fn run(&self, name: &str, source: &str, host: &mut dyn Host) -> Result<(), ScriptError> {
        self.budget.spent.store(0, Ordering::Relaxed);
        self.budget.over.store(false, Ordering::Relaxed);
        let host = RefCell::new(host);
        let stepping = Cell::new(false);
        let ran = self.lua.scope(|scope| {
            let raw = self.lua.create_table()?;
            raw.raw_set(
                "run",
                scope.create_function(|lua, command: Value| {
                    let ran = text(&command, "editor.run takes a command's text").and_then(|command| {
                        host.borrow_mut().run(&command).map_err(|why| format!("`{command}`: {why}"))
                    });
                    answer(lua, ran.map(|()| Value::Nil))
                })?,
            )?;
            raw.raw_set(
                "get",
                scope.create_function(|lua, (document, path): (Value, Value)| {
                    let read = document_and_path(&document, &path, "editor.get")
                        .and_then(|(document, path)| host.borrow_mut().get(&document, &path))
                        .and_then(|read| {
                            Ok(match read {
                                Read::Nil => Value::Nil,
                                Read::Bool(on) => Value::Boolean(on),
                                Read::Number(number) => Value::Number(number),
                                Read::Text(text) => Value::String(lua.create_string(text).map_err(vm)?),
                            })
                        });
                    answer(lua, read)
                })?,
            )?;
            raw.raw_set(
                "keys",
                scope.create_function(|lua, (document, path): (Value, Value)| {
                    let keys = document_and_path(&document, &path, "editor.keys")
                        .and_then(|(document, path)| host.borrow_mut().keys(&document, &path))
                        .and_then(|keys| list_of_keys(lua, keys).map_err(vm));
                    answer(lua, keys)
                })?,
            )?;
            raw.raw_set(
                "documents",
                scope.create_function(|lua, kind: Value| {
                    let listed = text(&kind, "editor.documents takes a kind's name")
                        .and_then(|kind| host.borrow_mut().documents(&kind))
                        .and_then(|listed| list_of_documents(lua, listed).map_err(vm));
                    answer(lua, listed)
                })?,
            )?;
            raw.raw_set(
                "step",
                scope.create_function(|lua, (label, body): (Value, Value)| {
                    let why = "editor.step takes a label and a function";
                    let (label, Value::Function(body)) = (text(&label, why), body) else {
                        return answer(lua, Err(why.to_owned()));
                    };
                    let label = match label {
                        Ok(label) => label,
                        Err(why) => return answer(lua, Err(why)),
                    };
                    if stepping.get() {
                        return answer(lua, Err("a step is under way: steps don't nest".to_owned()));
                    }
                    if let Err(why) = host.borrow_mut().begin_step(&label) {
                        return answer(lua, Err(why));
                    }
                    stepping.set(true);
                    // Not borrowed across the call: what `body` calls borrows it.
                    let done = body.call::<()>(());
                    stepping.set(false);
                    match done {
                        Ok(()) => answer(lua, host.borrow_mut().end_step().map(|()| Value::Nil)),
                        Err(error) => {
                            host.borrow_mut().cancel_step();
                            // The budget and the memory limit end the script as they would have without the step.
                            // Anything else is what the function raised, raised again from the step as it was.
                            if self.budget.over.load(Ordering::Relaxed) || memory(&error) {
                                return Err(error);
                            }
                            let raised = Value::String(lua.create_string(message(&error))?);
                            Ok((false, raised, true))
                        }
                    }
                })?,
            )?;
            let editor: Table = self.lua.load(EDITOR).set_name(EDITOR_NAME).call(raw)?;
            let environment = self.lua.create_table()?;
            environment.raw_set("editor", editor)?;
            let inherit = self.lua.create_table()?;
            inherit.raw_set("__index", self.lua.globals())?;
            environment.set_metatable(Some(inherit))?;
            // Text alone: left to tell, `mlua` runs a file that starts as bytecode does, which Luau doesn't check.
            self.lua
                .load(source)
                .set_name(format!("={name}"))
                .set_mode(ChunkMode::Text)
                .set_environment(environment)
                .exec()
        });
        let ended = ran.map_err(|error| match &error {
            _ if self.budget.over.load(Ordering::Relaxed) => ScriptError::OverBudget(message(&error)),
            Error::SyntaxError { message, .. } => ScriptError::Syntax(message.clone()),
            _ if memory(&error) => {
                ScriptError::OutOfMemory { name: name.to_owned(), limit: self.limits.memory }
            }
            _ => ScriptError::Raised(message(&error)),
        });
        // What the script made is garbage now, and a later script shouldn't pay for it against the limit.
        self.lua.gc_collect().map_err(|error| ScriptError::Vm(error.to_string()))?;
        ended
    }
}

/// What a raw function of [`EDITOR`]'s gives it: whether it went, what it gave or why not, and whether that error
/// already names the script's line.
type Answer = (bool, Value, bool);

/// A host's answer, for [`EDITOR`]'s wrapper to return or raise at the script's line.
fn answer(lua: &Lua, answer: Result<Value, String>) -> Result<Answer, Error> {
    Ok(match answer {
        Ok(value) => (true, value, false),
        Err(why) => (false, Value::String(lua.create_string(why)?), false),
    })
}

/// A string argument, or why it isn't one.
fn text(value: &Value, why: &str) -> Result<String, String> {
    match value {
        Value::String(text) => text.to_str().map(|text| text.to_owned()).map_err(vm),
        _ => Err(why.to_owned()),
    }
}

/// A read's two string arguments.
fn document_and_path(document: &Value, path: &Value, function: &str) -> Result<(String, String), String> {
    let why = format!("{function} takes a document's path or ID, and a property path");
    Ok((text(document, &why)?, text(path, &why)?))
}

/// An `mlua` error making a value, as a host's refusal: a script can't do anything about either.
fn vm(error: Error) -> String {
    message(&error)
}

fn list_of_keys(lua: &Lua, keys: Vec<Key>) -> Result<Value, Error> {
    let list = lua.create_table_with_capacity(keys.len(), 0)?;
    for key in keys {
        list.raw_push(match key {
            Key::Name(name) => Value::String(lua.create_string(name)?),
            // Luau's one kind of number: an index counts as any other number does.
            Key::Index(at) => Value::Number(at as f64),
        })?;
    }
    Ok(Value::Table(list))
}

fn list_of_documents(lua: &Lua, listed: Vec<Listed>) -> Result<Value, Error> {
    let list = lua.create_table_with_capacity(listed.len(), 0)?;
    for document in listed {
        let entry = lua.create_table_with_capacity(0, 2)?;
        entry.raw_set("path", document.path)?;
        entry.raw_set("id", document.id)?;
        entry.set_readonly(true);
        list.raw_push(entry)?;
    }
    Ok(Value::Table(list))
}

/// Removes every key of `table` not in `keep`.
fn keep_only(table: &Table, keep: &[&str]) -> Result<(), Error> {
    let mut gone = Vec::new();
    for pair in table.pairs::<Value, Value>() {
        let (key, _) = pair?;
        let kept =
            matches!(&key, Value::String(name) if name.to_str().is_ok_and(|name| keep.contains(&&*name)));
        if !kept {
            gone.push(key);
        }
    }
    for key in gone {
        table.raw_set(key, Value::Nil)?;
    }
    Ok(())
}

/// `print`: its arguments, as `tostring` spells them and tab-separated, to the log, at the script's line.
fn print(lua: &Lua, values: Variadic<Value>) -> Result<(), Error> {
    let mut line = String::new();
    for (at, value) in values.iter().enumerate() {
        if at > 0 {
            line.push('\t');
        }
        line.push_str(&value.to_string()?);
    }
    tracing::info!(target: LOG, "{}{line}", place(lua, 1).unwrap_or_default());
    Ok(())
}

/// Where the script is, `file:line: `, looking up the stack from `level` for the first frame of the script's own:
/// past the editor's functions, the host's (which have no line) and [`EDITOR`]'s wrapper's (which have lines of
/// their own, in no file of the script's).
fn place(lua: &Lua, level: usize) -> Option<String> {
    (level..level + 16).find_map(|level| {
        lua.inspect_stack(level, |frame| {
            let line = frame.current_line()?;
            let source = frame.source();
            if source.source.as_deref() == Some(EDITOR_NAME) {
                return None;
            }
            Some(format!("{}:{line}: ", source.short_src?))
        })?
    })
}

/// What a script's error says, past the layers a call through the editor wraps it in.
fn message(error: &Error) -> String {
    match error {
        Error::CallbackError { cause, .. } | Error::WithContext { cause, .. } => message(cause),
        Error::RuntimeError(text) | Error::SyntaxError { message: text, .. } => bare(text).to_owned(),
        other => other.to_string(),
    }
}

/// An error's text without the traceback `mlua` puts after it: the line it names is the one a person needs.
fn bare(text: &str) -> &str {
    text.split_once("\nstack traceback:").map_or(text, |(bare, _)| bare)
}

/// Whether it ran out of memory, however deep in calls.
fn memory(error: &Error) -> bool {
    match error {
        Error::MemoryError(_) => true,
        Error::CallbackError { cause, .. } | Error::WithContext { cause, .. } => memory(cause),
        _ => false,
    }
}

#[cfg(test)]
mod tests;
