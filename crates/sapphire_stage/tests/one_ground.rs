//! Presentation has one ground, the scene's: nobody else keeps one, nor a physics world to ask.

use std::path::{Path, PathBuf};

/// Who may have one outside tests, how many times each names it, and why.
type MayHaveOne = &'static [(&'static str, usize, &'static str)];

/// The places in a source that have one.
type Find = fn(&str) -> Vec<&str>;

const WORLDS: MayHaveOne = &[
    ("crates/sapphire_stage/src/ik.rs", 1, "makes the feet's test bed, which the scene is put on"),
    ("crates/sapphire_stage/src/ragdolls.rs", 1, "makes the falls' test bed, which the scene is put on"),
    ("game/game_combat/src/arena.rs", 2, "makes the arena's, and has it until its fighters are stood on it"),
    (
        "game/game_combat/src/arena/framing.rs",
        1,
        "a test of the camera, which looks through what it can't meet",
    ),
    (
        "game/game_combat/src/fight/trip.rs",
        1,
        "makes the zone's a trip goes to, which the scene is put on there",
    ),
];

const GROUNDS: MayHaveOne = &[
    ("crates/sapphire_stage/src/scene.rs", 2, "owns it, and borrows it whole to change it"),
    ("crates/sapphire_stage/src/bodies/list.rs", 2, "a frame's list, to which the scene lends it"),
    (
        "crates/sapphire_stage/src/bodies/joined/around/tests.rs",
        1,
        "tests, whose groups stand on it with no scene",
    ),
    ("game/game_combat/src/arena.rs", 1, "a test's, for actors presented with no scene"),
];

fn sources(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap_or_else(|error| panic!("{}: {error}", folder.display())) {
        let path = entry.expect("it lists").path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

/// `source` without its comments, on one line.
fn code(source: &str) -> String {
    let line = |line: &str| line.split("//").next().unwrap_or_default().trim().to_owned();
    source.lines().map(line).collect::<Vec<_>>().join(" ")
}

/// What's around each place in `code` that names a world by value: a field, a result, an alias or another name for one.
/// Not one that's borrowed, nor a call of one of its functions, nor its import.
fn worlds(code: &str) -> Vec<&str> {
    kept(code, "PhysicsWorld", "sapphire_physics::")
}

/// The same of a [`Ground`](sapphire_ground::Ground). Others have a `Ground` too, so only a source that names the
/// crate is read.
fn grounds(code: &str) -> Vec<&str> {
    if code.contains("sapphire_ground") { kept(code, "Ground", "sapphire_ground::") } else { Vec::new() }
}

fn kept<'a>(code: &'a str, name: &str, krate: &str) -> Vec<&'a str> {
    let named = code.match_indices(name).filter(|&(at, _)| {
        let after = &code[at + name.len()..];
        let before = code[..at].trim_end_matches(krate).trim_end();
        let word = |c: char| c.is_alphanumeric() || c == '_';
        if after.starts_with(word) || code[..at].ends_with(word) {
            return false;
        }
        // A variant of an enum.
        let path = before.strip_suffix("::").map(|path| path.rsplit(|c| !word(c)).next().unwrap_or_default());
        if path.is_some_and(|of| of.starts_with(char::is_uppercase)) {
            return false;
        }
        let statement = code[..at].rsplit([';', '}']).next().unwrap_or_default().trim_start();
        let imported = ["use ", "pub use "].iter().any(|import| statement.starts_with(import));
        if imported {
            return after.starts_with(" as ");
        }
        // Past `mut` and a lifetime, a borrow ends in `&`.
        let before = before.trim_end_matches("mut").trim_end();
        let borrow = before
            .rsplit_once('\'')
            .map_or(before, |(front, life)| if life.chars().all(word) { front } else { before });
        !(after.starts_with("::") || before.ends_with('&') || borrow.ends_with('&'))
    });
    named.map(|(at, _)| excerpt(code, at)).collect()
}

/// Some of `code` on either side of `at`.
fn excerpt(code: &str, at: usize) -> &str {
    let from = code[..at].char_indices().rev().nth(40).map_or(0, |(from, _)| from);
    let to = code[at..].char_indices().nth(40).map_or(code.len(), |(to, _)| at + to);
    &code[from..to]
}

/// A world of one's own is how each user of the ground once kept it, and each then had to be told when it changed. A
/// second `Ground` would be no better. A source that needs surfaces asks the `Ground` it's handed.
#[test]
fn nobody_in_presentation_has_a_ground_or_a_physics_world_of_their_own() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("the workspace");
    let mut files = Vec::new();
    for part in ["crates/sapphire_stage", "crates/sapphire_camera", "crates/sapphire_cues", "game", "apps"] {
        sources(&root.join(part), &mut files);
    }
    assert!(files.len() > 100, "{} files: they've moved", files.len());
    let mut wrong = Vec::new();
    let mut met = 0;
    for file in files {
        let text = std::fs::read_to_string(&file).expect("it reads");
        let name = file.strip_prefix(root).expect("it's in there").to_string_lossy().replace('\\', "/");
        if name.ends_with("tests/one_ground.rs") {
            continue;
        }
        let whole = code(&text);
        // A file's tests come last. They make worlds to stand a ground on.
        let played = whole.find("#[cfg(test)] mod tests {").map_or(&whole[..], |tests| &whole[..tests]);
        let kinds: [(_, _, Find, _); 2] =
            [("a world", WORLDS, worlds, false), ("a ground", GROUNDS, grounds, true)];
        for (what, may, find, those_share) in kinds {
            let own = if name.contains("/src/") { find(played) } else { Vec::new() };
            let expected = may.iter().find(|(allowed, ..)| *allowed == name).map(|&(_, count, _)| count);
            met += usize::from(expected.is_some());
            if own.len() != expected.unwrap_or(0) {
                let expected = expected.unwrap_or(0);
                wrong.push(format!("{name}: {what} {} times and not {expected}: {own:#?}", own.len()));
            }
            // Nor in a test does anyone share one, as those who kept one did.
            let shared =
                find(&whole).into_iter().filter(|place| place.contains("Arc<") || place.contains("Rc<"));
            if expected.is_none() || !those_share {
                wrong.extend(shared.map(|place| format!("{name}: shares {what}: {place}")));
            }
        }
    }
    assert!(wrong.is_empty(), "ask the scene's `Ground` instead:\n{}", wrong.join("\n"));
    assert_eq!(met, WORLDS.len() + GROUNDS.len(), "someone who may have one isn't there any more");
}

/// Each way to have one is found, and what isn't one is passed over.
#[test]
fn one_is_found_however_its_kept() {
    for kept in [
        "struct A { world: PhysicsWorld, }",
        "struct A(sapphire_physics::PhysicsWorld);",
        "struct A { world: Option<Box<PhysicsWorld>> }",
        "struct A { world: Arc<\n    PhysicsWorld,\n> }",
        "type Place = (PhysicsWorld, u32);",
        "fn place() -> Result<PhysicsWorld, String> {",
        "fn place<T>() -> PhysicsWorld where T: Copy {",
        "use sapphire_physics::PhysicsWorld as Place;",
        "use sapphire_physics::{Pose, PhysicsWorld as Place};",
    ] {
        assert_eq!(worlds(&code(kept)).len(), 1, "{kept}");
    }
    for passed in [
        "use sapphire_physics::PhysicsWorld;",
        "pub use sapphire_physics::{\n    Pose, PhysicsWorld,\n};",
        "fn ask(world: &PhysicsWorld, other: &mut PhysicsWorld) {}",
        "struct A<'a> { world: &'a PhysicsWorld, other: &'a mut sapphire_physics::PhysicsWorld }",
        "let ground = Ground::on(&PhysicsWorld::new(statics, 0)?);",
        "// Not a PhysicsWorld",
        "struct PhysicsWorlds; struct MyPhysicsWorld;",
    ] {
        assert_eq!(worlds(&code(passed)), Vec::<&str>::new(), "{passed}");
    }
    const USES: &str = "use sapphire_ground::{Ground, Purpose};";
    for kept in [
        "struct A { ground: Ground, }",
        "struct A(pub(crate) sapphire_ground::Ground);",
        "struct A { ground: Arc<Ground> }",
        "struct A { ground: Option<Box<\n    Ground,\n>> }",
        "static LAST: LazyLock<Ground> = LazyLock::new(Ground::default);",
        "use sapphire_ground::Ground as Floor;",
        "use sapphire_ground as surfaces; struct A { ground: surfaces::Ground }",
    ] {
        assert_eq!(grounds(&code(&format!("{USES} {kept}"))).len(), 1, "{kept}");
    }
    for passed in [
        "fn ask(ground: &Ground, other: &mut sapphire_ground::Ground) {}",
        "let ground = Ground::on(&world);",
        "match place { EffectPlace::Ground => 1, Self::Ground => 2 }",
        "struct GroundKind; struct ArenaGround;",
    ] {
        assert_eq!(grounds(&code(&format!("{USES} {passed}"))), Vec::<&str>::new(), "{passed}");
    }
    assert_eq!(grounds("enum Surface { Ground, Ice }"), Vec::<&str>::new(), "not the crate's");
}
