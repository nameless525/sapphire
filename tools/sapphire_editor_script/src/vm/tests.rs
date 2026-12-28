use super::*;
use crate::host::Listed;

/// An editor that keeps what it was asked, refuses a command called `Refuse`, and holds one document of two
/// values and a list.
#[derive(Debug, Default)]
struct Fake {
    ran: Vec<String>,
    steps: Vec<String>,
    /// The document's `name`, which a command `Rename(...)` sets.
    name: String,
}

impl Host for Fake {
    fn run(&mut self, command: &str) -> Result<(), String> {
        assert_ne!(command, "Panic", "a binding made to panic, as asked");
        if command == "Refuse" {
            return Err("refused, as asked".to_owned());
        }
        if let Some(name) = command.strip_prefix("Rename(").and_then(|rest| rest.strip_suffix(')')) {
            name.clone_into(&mut self.name);
        }
        self.ran.push(command.to_owned());
        Ok(())
    }

    fn get(&mut self, document: &str, path: &str) -> Result<Read, String> {
        if document != "a.zone.ron" {
            return Err(format!("{document}: no such document"));
        }
        match path {
            "name" => Ok(Read::Text(self.name.clone())),
            "on" => Ok(Read::Bool(true)),
            "size" => Ok(Read::Number(2.5)),
            "nothing" => Ok(Read::Nil),
            _ => Err(format!("nothing at `{path}`")),
        }
    }

    fn keys(&mut self, _: &str, path: &str) -> Result<Vec<Key>, String> {
        match path {
            "spawners" => Ok(vec![Key::Name("north".to_owned()), Key::Name("south".to_owned())]),
            "waves" => Ok(vec![Key::Index(0), Key::Index(1)]),
            _ => Err(format!("`{path}` has no keys")),
        }
    }

    fn documents(&mut self, kind: &str) -> Result<Vec<Listed>, String> {
        match kind {
            "Zone" => Ok(vec![Listed { path: "a.zone.ron".to_owned(), id: Some("an-id".to_owned()) }]),
            _ => Err(format!("no kind `{kind}`")),
        }
    }

    fn begin_step(&mut self, label: &str) -> Result<(), String> {
        self.steps.push(format!("begin {label}"));
        Ok(())
    }

    fn end_step(&mut self) -> Result<(), String> {
        self.steps.push("end".to_owned());
        Ok(())
    }

    fn cancel_step(&mut self) {
        self.steps.push("cancel".to_owned());
    }
}

fn vm() -> EditorVm {
    EditorVm::new(Limits::default()).expect("a VM")
}

fn run(vm: &EditorVm, source: &str) -> Result<Fake, ScriptError> {
    let mut fake = Fake::default();
    vm.run("test.edit.luau", source, &mut fake).map(|()| fake)
}

#[test]
fn the_sandbox_has_only_its_allowlist_and_refuses_each_missing_library_by_name() {
    let vm = vm();
    for gone in [
        "os",
        "io",
        "require",
        "loadstring",
        "load",
        "dofile",
        "getfenv",
        "setfenv",
        "coroutine",
        "collectgarbage",
        "newproxy",
        "gcinfo",
        "_G",
        "debug.getinfo",
        "debug.info",
        "debug.setlocal",
    ] {
        let source = format!("assert({gone} == nil, \"{gone} is there\")");
        run(&vm, &source).unwrap_or_else(|error| panic!("{gone}: {error}"));
        // And a script that leans on one is refused at its line, by what it reached for.
        let error = run(&vm, &format!("\nlocal _ = {gone}()")).expect_err(gone).to_string();
        assert!(error.contains("test.edit.luau:2:"), "{gone}: {error}");
    }
    for kept in [
        "string.format",
        "string.gsub",
        "table.sort",
        "math.floor",
        "utf8.char",
        "bit32.band",
        "buffer.create",
        "debug.traceback",
    ] {
        run(&vm, &format!("assert({kept} ~= nil, \"{kept}\")"))
            .unwrap_or_else(|error| panic!("{kept}: {error}"));
    }
    // The sandbox's globals are a thread's empty table over the frozen ones.
    let frozen: Table =
        vm.lua.globals().metatable().expect("the sandbox's").raw_get("__index").expect("frozen");
    assert!(frozen.is_readonly());
    let mut globals: Vec<String> =
        frozen.pairs::<String, Value>().map(|pair| pair.expect("a global").0).collect();
    globals.sort();
    let mut allowed: Vec<String> = GLOBALS.iter().map(|name| (*name).to_owned()).collect();
    allowed.sort();
    assert_eq!(globals, allowed, "exactly the allowlist: `editor` is each script's own");
}

#[test]
fn the_globals_are_read_only_and_each_script_starts_afresh() {
    let vm = vm();
    for write in ["string.len = nil", "math.pi = 3", "editor.run = print", "rawset(string, \"x\", 1)"] {
        let error = run(&vm, write).expect_err(write).to_string();
        assert!(error.contains("readonly"), "{write}: {error}");
    }
    run(&vm, "left_behind = 1").expect("a script's own global");
    run(&vm, "assert(left_behind == nil, \"a global another script left\")").expect("gone");
}

#[test]
fn a_runaway_loop_ends_at_its_line_and_the_vm_runs_the_next_script() {
    let vm = EditorVm::new(Limits { interrupts: 100_000, ..Limits::default() }).expect("a VM");
    let error = run(&vm, "local n = 0\nwhile true do n += 1 end").expect_err("over");
    assert!(matches!(error, ScriptError::OverBudget(_)), "{error:?}");
    assert!(error.to_string().starts_with("test.edit.luau:2: "), "{error}");
    // A `pcall` can't keep it going: the next interrupt raises again.
    let error = run(&vm, "pcall(function() while true do end end)\nwhile true do end").expect_err("over");
    assert!(error.to_string().starts_with("test.edit.luau:2: "), "{error}");
    run(&vm, "local n = 0\nfor i = 1, 1000 do n += i end\nassert(n == 500500)").expect("usable again");
}

#[test]
fn a_memory_bomb_is_refused_and_the_vm_runs_the_next_script() {
    let vm = EditorVm::new(Limits { memory: 16 << 20, ..Limits::default() }).expect("a VM");
    let error = run(&vm, "local s = string.rep(\"x\", 64 * 1024 * 1024)").expect_err("too much");
    assert_eq!(error, ScriptError::OutOfMemory { name: "test.edit.luau".to_owned(), limit: 16 << 20 });
    let error = run(&vm, "local t = {}\nfor i = 1, 1e8 do t[i] = i end").expect_err("too much");
    assert!(matches!(error, ScriptError::OutOfMemory { .. }), "{error:?}");
    run(&vm, "local t = {}\nfor i = 1, 1000 do t[i] = i end").expect("usable again");
}

#[test]
fn a_call_the_editor_refuses_raises_at_the_scripts_line() {
    let vm = vm();
    let error = run(&vm, "editor.run(\"Open\")\n\neditor.run(\"Refuse\")").expect_err("refused");
    assert_eq!(error, ScriptError::Raised("test.edit.luau:3: `Refuse`: refused, as asked".to_owned()));
    let error = run(&vm, "local function f()\n  return editor.get(\"a.zone.ron\", \"nowhere\")\nend\nf()")
        .expect_err("no path");
    assert_eq!(error.to_string(), "test.edit.luau:2: nothing at `nowhere`");
    // A refusal is an error like any other, which a script may catch.
    run(&vm, "local ok, why = pcall(editor.run, \"Refuse\")\nassert(not ok and why:find(\"refused\"))")
        .expect("caught");
}

#[test]
fn an_argument_of_the_wrong_type_is_refused_at_its_line() {
    let vm = vm();
    let error = run(&vm, "\neditor.run({})").expect_err("not a string");
    assert!(error.to_string().starts_with("test.edit.luau:2: "), "{error}");
}

#[test]
fn reads_are_luau_values() {
    let vm = vm();
    let fake = run(
        &vm,
        r#"
        assert(editor.get("a.zone.ron", "on") == true)
        assert(editor.get("a.zone.ron", "size") == 2.5)
        assert(editor.get("a.zone.ron", "nothing") == nil)
        editor.run("Rename(gate)")
        assert(editor.get("a.zone.ron", "name") == "gate")
        local spawners = editor.keys("a.zone.ron", "spawners")
        assert(#spawners == 2 and spawners[1] == "north" and spawners[2] == "south")
        local waves = editor.keys("a.zone.ron", "waves")
        assert(waves[1] == 0 and waves[2] == 1)
        assert(string.format("waves[%d].spawners[%q]", waves[2], spawners[1]) == 'waves[1].spawners["north"]')
        local zones = editor.documents("Zone")
        assert(#zones == 1 and zones[1].path == "a.zone.ron" and zones[1].id == "an-id")
        "#,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(fake.ran, ["Rename(gate)"]);
}

#[test]
fn a_step_ends_when_its_function_returns_and_is_cancelled_when_it_raises() {
    let vm = vm();
    let fake = run(&vm, "editor.step(\"rename\", function() editor.run(\"Rename(a)\") end)").expect("a step");
    assert_eq!(fake.steps, ["begin rename", "end"]);

    let mut fake = Fake::default();
    let error = vm
        .run(
            "test.edit.luau",
            "editor.step(\"rename\", function()\n  editor.run(\"Rename(a)\")\n  error(\"halfway\")\nend)",
            &mut fake,
        )
        .expect_err("raised");
    assert_eq!(error, ScriptError::Raised("test.edit.luau:3: halfway".to_owned()));
    assert_eq!(fake.steps, ["begin rename", "cancel"]);

    // A refusal inside the step is cancelled too, and a script that catches it goes on.
    let fake = run(
        &vm,
        "local ok = pcall(editor.step, \"x\", function() editor.run(\"Refuse\") end)\nassert(not ok)\n\
         editor.step(\"y\", function() end)",
    )
    .expect("caught");
    assert_eq!(fake.steps, ["begin x", "cancel", "begin y", "end"]);

    let error = run(&vm, "editor.step(\"a\", function()\n  editor.step(\"b\", function() end)\nend)")
        .expect_err("nested");
    assert_eq!(error.to_string(), "test.edit.luau:2: a step is under way: steps don't nest");
}

#[test]
fn a_step_over_budget_is_cancelled() {
    let vm = EditorVm::new(Limits { interrupts: 10_000, ..Limits::default() }).expect("a VM");
    let mut fake = Fake::default();
    let error = vm
        .run("test.edit.luau", "editor.step(\"spin\", function() while true do end end)", &mut fake)
        .expect_err("over");
    assert!(matches!(error, ScriptError::OverBudget(_)), "{error:?}");
    assert_eq!(fake.steps, ["begin spin", "cancel"]);
}

/// Over budget in a loop of calls to the editor, most of whose interrupts fall in the `editor` table's own Luau,
/// the error still names the script's line, not the wrapper's.
#[test]
fn over_budget_in_calls_to_the_editor_names_the_scripts_line() {
    // A run of budgets, so that between them the last interrupt falls at each place of a call's few.
    for interrupts in 10_000..10_008 {
        let vm = EditorVm::new(Limits { interrupts, ..Limits::default() }).expect("a VM");
        let error =
            run(&vm, "local n = 0\nwhile true do\n  local _ = editor.get(\"a.zone.ron\", \"on\")\nend")
                .expect_err("over");
        assert!(matches!(error, ScriptError::OverBudget(_)), "{error:?}");
        let error = error.to_string();
        assert!(
            error.starts_with("test.edit.luau:2: ") || error.starts_with("test.edit.luau:3: "),
            "{error}"
        );
    }
}

/// A panic in a call to the editor isn't a script's error: a `pcall` doesn't catch it, so nothing after it runs
/// (no save of what the editor was half way through), and the step isn't ended. The VM runs the next script.
#[test]
fn a_panic_in_the_editor_goes_past_a_pcall() {
    let vm = vm();
    let mut fake = Fake::default();
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        vm.run(
            "test.edit.luau",
            "local ok = pcall(editor.step, \"x\", function()\n  editor.run(\"Panic\")\nend)\neditor.run(\"After\")",
            &mut fake,
        )
    }));
    assert!(panicked.is_err(), "the panic went on: {panicked:?}");
    assert!(fake.ran.is_empty(), "nothing ran after it: {:?}", fake.ran);
    assert_eq!(fake.steps, ["begin x"], "the host's own drop takes the step back, not the VM");
    run(&vm, "editor.run(\"Next\")").expect("usable again");
}

#[test]
fn a_syntax_error_names_its_line() {
    let error = run(&vm(), "local x = 1\nlocal = 2").expect_err("not Luau");
    assert!(
        matches!(&error, ScriptError::Syntax(text) if text.starts_with("test.edit.luau:2:")),
        "{error:?}"
    );
}

/// Luau's loader trusts bytecode whole, so a file that holds it would run outside the sandbox. Version 0 is the
/// loader's way to carry a compile error: read as bytecode, this gives its text back and runs nothing.
#[test]
fn a_script_is_text_and_never_bytecode() {
    let error = run(&vm(), "\0 read as bytecode").expect_err("not text");
    assert!(matches!(&error, ScriptError::Syntax(text) if !text.contains("read as bytecode")), "{error:?}");
}
