//! `cargo xtask editor [<file.moves.ron>] [editor args]`: the combat timeline editor (spec §5.28, M2 T3),
//! built for the host and pointed at the editor's cook (the desktop cook with what only an editor reads, such
//! as each zone's shapes), so a move's clips, the character and a zone's placements are there to preview. Everything after `editor` goes to the tool as it is.
//!
//! This opens a window, so it's for a person at the machine; agents use `--capture` and the crate's tests
//! (`docs/development-iteration.md`, "The timeline editor"). The cook's lock goes before it starts, so a
//! cook beside a running editor doesn't wait for it to close; the editor notices the new cook itself. A save in
//! the editor cooks again with the pipeline this cook built (M6 T5), under the same lock. Its Play in game (M6 T19)
//! starts the dev sandbox built here, in the same profile, offscreen on the same cook.

use std::process::Command;

use crate::content::{self, Cook};
use crate::platforms;
use crate::workspace::{self, BuildProfile, CargoBuild};

const TOOL: &str = "sapphire_editor";
/// What Play in game starts.
const GAME: &str = "sapphire_sandbox";

pub fn run(args: Vec<String>) -> anyhow::Result<()> {
    let env = platforms::host_build_env()?;
    // Build the editor first so it can print its own help without loading any assets.
    let tool = workspace::build_binary(
        &CargoBuild { package: TOOL, target: None, profile: BuildProfile::Tools, features: &[], env: &env },
        TOOL,
    )?;
    let mut command = Command::new(tool);
    let mode = requirements(&args);
    if mode != Requires::Help {
        let dir = content::cook(Cook::Editor)?.dir.clone();
        command.arg("--content").arg(dir).arg("--pipeline").arg(content::pipeline()?);
    }
    if mode == Requires::Game {
        let game = workspace::build_binary(
            &CargoBuild {
                package: GAME,
                target: None,
                profile: BuildProfile::Tools,
                features: &["dev".to_owned()],
                env: &env,
            },
            GAME,
        )?;
        command.arg("--game").arg(game);
    }
    command.args(args);
    workspace::run(&mut command)
}

#[derive(Debug, PartialEq, Eq)]
enum Requires {
    Help,
    Cook,
    Game,
}

/// The editor owns validation. Its value-taking options can include filenames that
/// look like switches. Scripts can launch the game even when capturing their final frame.
fn requirements(args: &[String]) -> Requires {
    let mut args = args.iter();
    let (mut capture, mut script, mut supplied) = (false, false, false);
    while let Some(option) = args.next() {
        match option.as_str() {
            "--help" | "-h" => return Requires::Help,
            "--capture" => capture = true,
            "--run" => script = true,
            "--game" => supplied = true,
            "--link" | "--content" | "--pipeline" | "--move" | "--tick" | "--size" | "--record"
            | "--journal" => {}
            _ => continue,
        }
        args.next();
    }
    if supplied || (capture && !script) { Requires::Cook } else { Requires::Game }
}

#[test]
fn editor_dependencies_match_the_requested_mode() {
    let check = |args: &str| requirements(&args.split_whitespace().map(str::to_owned).collect::<Vec<_>>());
    assert_eq!(check("--help"), Requires::Help);
    assert_eq!(check("move.ron --capture pic.png"), Requires::Cook);
    assert_eq!(check("--run test.ron --capture pic.png"), Requires::Game);
    assert_eq!(check("--game game"), Requires::Cook);
    assert_eq!(check("--move --help"), Requires::Game);
    assert_eq!(check("move.ron"), Requires::Game);
}
