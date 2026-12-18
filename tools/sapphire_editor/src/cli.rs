//! The editor's arguments, and its ways of running with no window: `--capture` draws a frame, and `--run` runs a
//! script of commands ([`crate::commands`]) or an editor script in Luau (`sapphire_editor_script`, M6 T20) and may
//! draw one after it.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use crate::app::{DEFAULT_LINK, Editor, Options};
use crate::capture::{self, Textures};
use crate::commands::{SCRIPT_SUFFIX, Script};

/// What `sapphire_editor` does when run with no arguments, for the rest see the crate's docs.
pub const USAGE: &str = "\
usage: sapphire_editor [<document>] [--link <address:port>] [--content <cook folder>] [--record <script>]
                       [--journal <folder>] [--pipeline <cooker>] [--game <dev sandbox>]
       sapphire_editor <document> --capture <png> [--size <w>x<h>] [--move <name>] [--tick <n>]
                       [--content <cook folder>]
       sapphire_editor [<document>] --run <script> [--capture <png> [--size <w>x<h>]]
                       [--link <address:port>] [--content <cook folder>] [--journal <folder>]
                       [--pipeline <cooker>] [--game <dev sandbox>]

--capture draws one frame to a PNG with no window and no GPU. --run runs a script of commands
(a .commands.ron) or an editor script in Luau (a .edit.luau) with no window, then draws its last
frame if --capture asks; a refused command or a script's error ends it, failing. --record keeps
every command a window's session runs in a script, which --run plays back. --journal keeps what's
unsaved in a folder after each command and offers what an editor that stopped there kept: a
window keeps one in its repository's target/editor_journal unless told where, and a script only
when told. A save cooks the content again into the cook folder, with the pipeline --pipeline
names or the one `cargo xtask content` builds beside it, and the viewport takes the packs it
rewrites; a script waits for its saves' cooks before it ends, and fails if the last was refused.
Play in game starts the dev sandbox --game names, or the one beside the editor, with no window,
on the cook folder's packs: every save goes to it over live link, and a script waits for its
answers. --link names the device a save and push goes to: a window's is 127.0.0.1:7811 unless
told otherwise, and --capture and --run talk to no device unless told one.";

/// What a capture draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureArgs {
    pub png: PathBuf,
    pub width: u32,
    pub height: u32,
    pub mv: Option<String>,
    pub tick: u32,
}

/// A script to run, and what to draw after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunArgs {
    pub script: PathBuf,
    /// The frame to draw when it's done: its move and tick are the script's to choose.
    pub capture: Option<CaptureArgs>,
    /// Where to keep a journal, whose offers the script can take or let go.
    pub journal: Option<PathBuf>,
}

/// What was asked for.
#[derive(Clone, Debug)]
pub enum Launch {
    /// Print usage and exit successfully, without starting a window.
    Help,
    /// A window, keeping the commands its session runs in a script if `record` names one, and its journal in
    /// `journal` if it names one.
    Window {
        options: Options,
        record: Option<PathBuf>,
        journal: Option<PathBuf>,
    },
    Capture(Options, CaptureArgs),
    Run(Options, RunArgs),
}

/// Reads a command line, program name first, as `std::env::args` and `Platform::args` give it.
pub fn parse_command_line(line: &[String]) -> Result<Launch, String> {
    parse(line.get(1..).unwrap_or_default())
}

/// Reads the arguments after the program's name.
pub fn parse(args: &[String]) -> Result<Launch, String> {
    let mut options = Options::default();
    let mut png = None;
    let mut size = None;
    let mut mv = None;
    let mut tick = None;
    let mut script = None;
    let mut record = None;
    let mut journal = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value =
            |what: &str| args.next().cloned().ok_or_else(|| format!("{what} needs a value\n\n{USAGE}"));
        match arg.as_str() {
            "--link" => {
                let text = value("--link")?;
                let address: SocketAddr =
                    text.parse().map_err(|_| format!("`{text}` isn't an address and port"))?;
                options.link = Some(address);
            }
            "--content" => options.content = Some(PathBuf::from(value("--content")?)),
            "--pipeline" => options.pipeline = Some(PathBuf::from(value("--pipeline")?)),
            "--game" => options.game = Some(PathBuf::from(value("--game")?)),
            "--capture" => png = Some(PathBuf::from(value("--capture")?)),
            "--move" => mv = Some(value("--move")?),
            "--tick" => {
                let text = value("--tick")?;
                tick = Some(text.parse().map_err(|_| format!("`{text}` isn't a tick"))?);
            }
            "--size" => {
                let text = value("--size")?;
                let parsed = text.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
                size = Some(parsed.ok_or_else(|| format!("`{text}` isn't a size like 1400x900"))?);
            }
            "--run" => script = Some(script_path(value("--run")?, true)?),
            "--record" => record = Some(script_path(value("--record")?, false)?),
            "--journal" => journal = Some(PathBuf::from(value("--journal")?)),
            "--help" | "-h" => return Ok(Launch::Help),
            flag if flag.starts_with('-') => return Err(format!("unknown argument `{flag}`\n\n{USAGE}")),
            path if options.file.is_none() => options.file = Some(PathBuf::from(path)),
            extra => return Err(format!("a second file `{extra}`\n\n{USAGE}")),
        }
    }
    if png.is_none() && (size.is_some() || mv.is_some() || tick.is_some()) {
        return Err(format!("--size, --move and --tick require --capture <png>\n\n{USAGE}"));
    }
    if script.is_some() && (mv.is_some() || tick.is_some()) {
        return Err(format!("with --run, the script says which move and tick\n\n{USAGE}"));
    }
    let size = size.unwrap_or((1400, 900));
    let capture =
        png.map(|png| CaptureArgs { png, width: size.0, height: size.1, mv, tick: tick.unwrap_or(0) });
    match (script, record) {
        (_, Some(_)) if capture.is_some() => Err(format!("--record keeps a window's session\n\n{USAGE}")),
        (None, _) if capture.is_some() && journal.is_some() => {
            Err(format!("--journal keeps a session's, and a capture has none\n\n{USAGE}"))
        }
        (Some(_), Some(_)) => Err(format!("--record keeps a window's session, not a script's\n\n{USAGE}")),
        (Some(script), None) => Ok(Launch::Run(options, RunArgs { script, capture, journal })),
        (None, record) => Ok(match capture {
            Some(capture) => Launch::Capture(options, capture),
            None => Launch::Window { options: window(options), record, journal },
        }),
    }
}

/// A window's options: a person at the machine, whose saves go to the device on [`DEFAULT_LINK`] unless `--link` names
/// another. Nothing with no window dials one it wasn't given (M6 line 51): a capture or a script's saves never reach
/// a game another process runs there.
fn window(mut options: Options) -> Options {
    options.link.get_or_insert_with(|| DEFAULT_LINK.parse().expect("a good default"));
    options
}

/// A script's path, which says what it is by its suffix: a script of commands, or, if `luau` allows it, an editor
/// script in Luau (M6 T20). A session records only commands.
fn script_path(text: String, luau: bool) -> Result<PathBuf, String> {
    if text.ends_with(SCRIPT_SUFFIX) || (luau && is_luau(Path::new(&text))) {
        Ok(PathBuf::from(text))
    } else if luau {
        Err(format!(
            "`{text}` isn't a script: its name ends with {SCRIPT_SUFFIX} or {}",
            sapphire_editor_script::SUFFIX
        ))
    } else {
        Err(format!("`{text}` isn't a script: its name ends with {SCRIPT_SUFFIX}"))
    }
}

/// Whether a script is an editor script in Luau, by its name, in any case: the cook passes over the same names.
fn is_luau(path: &Path) -> bool {
    path.to_str().is_some_and(|name| name.to_ascii_lowercase().ends_with(sapphire_editor_script::SUFFIX))
}

/// Runs a script on an editor started as `options`, with no window, then draws what it left if it's asked to: a
/// script of commands, which a refused command stops, naming the command and why; or an editor script in Luau,
/// which an error stops, naming the script's line. Unsaved recoveries stay in the journal on either outcome.
pub fn run_script(options: Options, args: &RunArgs) -> Result<(), String> {
    if let Some(capture) = &args.capture {
        capture::validate_size(capture.width, capture.height)?;
    }
    let script = if is_luau(&args.script) { None } else { Some(Script::read(&args.script)?) };
    let mut editor = Editor::new(options);
    if let Some(notice) = editor.notice().filter(|notice| notice.trouble) {
        return Err(notice.text.clone());
    }
    if let Some(journal) = &args.journal {
        editor.keep_journal_at(journal);
        if editor.journal().is_none() {
            return Err(editor
                .notice()
                .map_or_else(|| "no journal".to_owned(), |notice| notice.text.clone()));
        }
    }
    let ran = match &script {
        Some(script) => {
            editor.run_script(script).map_err(|error| format!("{}: {error}", args.script.display()))
        }
        None => editor.run_luau(&args.script),
    };
    // What its saves asked to cook lands before anything's drawn, whether or not the script went to its end.
    editor.finish_cooks();
    let journal = editor.journal().map(|journal| journal.stats().counters());
    let steps = editor.current().map(|current| current.document().history().1);
    editor.finish_journal(sapphire_document::Journal::close_script);
    // A script that drew passes (`Idle`) says what they took, a stats line a measure (M6 T12): a headless walk's
    // output, with its journal's writes (whole, and changes appended, M6 T12f) against the steps its document holds.
    if editor.timings().pass.taken() > 0 {
        eprint!("{}", editor.timings().report());
        // A brush's strokes say what their dabs did (M6 T13b): what its frames' times are paying for.
        let brush = editor.brush_stats();
        if brush.dabs > 0 {
            eprintln!(
                "brush: {} strokes, {} dabs, at most {} a command, {} tiles written, at most {} a dab, {} cells read",
                brush.strokes,
                brush.dabs,
                brush.most_dabs_a_command,
                brush.tiles_written,
                brush.most_tiles_a_dab,
                brush.cells_read
            );
        }
        if let Some(counters) = journal {
            let counters: Vec<String> =
                counters.iter().map(|(name, count)| format!("{name} {count}")).collect();
            let steps = steps.map_or_else(|| "no document's".to_owned(), |steps| steps.to_string());
            eprintln!("{}, over {steps} steps of its document's history", counters.join(", "));
        }
    }
    ran?;
    cook_verdict(&editor).map_err(|why| format!("{}: {why}", args.script.display()))?;
    match &args.capture {
        Some(capture) => write_frame(&mut editor, capture.width, capture.height, &capture.png),
        None => Ok(()),
    }
}

/// What a run makes of the cooks its saves asked for (M6 T21): `Err` saying what was refused, where and why when
/// the last was, so `--run` fails on it as on a refused command. A run with no cook to ask (no `--content`, as a
/// walk of T20's has) or whose saves asked for none passes here: exit test 9 reads the cook's log line,
/// `the editor's cook landed` with `editor.cooks_failed=0`, for the cook it needs.
///
/// # Errors
///
/// The last cook asked for was refused.
pub fn cook_verdict(editor: &Editor) -> Result<(), String> {
    let Some(refusal) = editor.cook_refusal() else { return Ok(()) };
    let source =
        refusal.source.as_deref().map_or_else(String::new, |source| format!(" {}", source.display()));
    let field = refusal.field.as_deref().map_or_else(String::new, |field| format!(" at {field}"));
    Err(format!("the cook refused{source}{field}: {}", refusal.message))
}

/// Draws one frame of the editor on `options` to a PNG: no window, no SDL, no GPU.
pub fn run_capture(options: Options, args: &CaptureArgs) -> Result<(), String> {
    if options.file.is_none() {
        return Err(format!("--capture needs a file\n\n{USAGE}"));
    }
    capture::validate_size(args.width, args.height)?;
    let mut editor = Editor::new(options);
    if let Some(notice) = editor.notice() {
        if notice.trouble {
            return Err(notice.text.clone());
        }
        tracing::warn!("{}", notice.text);
    }
    if let Some(name) = &args.mv
        && !editor.select_move(name)
    {
        return Err(format!("no move `{name}` in this file"));
    }
    editor.set_tick(args.tick);
    write_frame(&mut editor, args.width, args.height, &args.png)
}

/// Draws the editor as it stands, to a PNG.
pub fn write_frame(editor: &mut Editor, width: u32, height: u32, png: &Path) -> Result<(), String> {
    capture::validate_size(width, height)?;
    if let Ok(output) = png.canonicalize() {
        for id in editor.documents().ids() {
            if editor.documents().path(id).and_then(|path| path.canonicalize().ok()).as_ref() == Some(&output)
            {
                return Err(format!(
                    "{} is an open source document, not a capture destination",
                    png.display()
                ));
            }
        }
    }
    let ctx = egui::Context::default();
    let mut textures = Textures::default();
    // egui's panels and grids measure on their first passes.
    let mut last = None;
    for pass in 0..4 {
        let input = capture::raw_input(width, height, f64::from(pass) * 0.05);
        let output = ctx.run_ui(input, |ui| editor.ui(ui));
        if pass == 3 {
            last = Some(capture::rasterize(&ctx, &mut textures, output, width, height));
        } else {
            capture::settle(&ctx, &mut textures, output);
        }
    }
    let image = last.ok_or_else(|| "no frame".to_owned())?;
    image.write_png(png).map_err(|error| format!("{}: {error}", png.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &str) -> Vec<String> {
        text.split_whitespace().map(ToOwned::to_owned).collect()
    }

    #[test]
    fn a_capture_cannot_replace_an_open_source_document() {
        let dir = std::env::temp_dir().join(format!("sapphire_capture_source_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("test directory");
        let path = dir.join("source.moves.ron");
        let text = crate::edits::test_files::WARRIOR;
        std::fs::write(&path, text).expect("source");
        let mut editor = Editor::new(Options {
            file: Some(path.clone()),
            content: Some(dir.join("no cook")),
            link: Some("127.0.0.1:9".parse().expect("an address")),
            pipeline: None,
            game: None,
        });
        let error = write_frame(&mut editor, 32, 32, &path).expect_err("source alias refused");
        assert!(error.contains("open source document"), "{error}");
        assert_eq!(std::fs::read_to_string(&path).expect("source remains"), text);
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn a_window_and_a_capture_read_their_arguments() {
        let Ok(Launch::Window { options, record: None, journal: None }) =
            parse(&args("a.moves.ron --link 127.0.0.1:7900 --content cook --pipeline cooker --game sandbox"))
        else {
            panic!("a window")
        };
        assert_eq!(options.file, Some(PathBuf::from("a.moves.ron")));
        assert_eq!(options.link, Some("127.0.0.1:7900".parse().expect("an address")));
        assert_eq!(options.content, Some(PathBuf::from("cook")));
        assert_eq!(options.pipeline, Some(PathBuf::from("cooker")));
        assert_eq!(options.game, Some(PathBuf::from("sandbox")));

        let Ok(Launch::Capture(options, capture)) =
            parse(&args("a.moves.ron --capture out.png --size 800x600 --move light_1 --tick 7"))
        else {
            panic!("a capture")
        };
        assert_eq!(options.link, None, "a capture talks to no device");
        assert_eq!(
            capture,
            CaptureArgs {
                png: "out.png".into(),
                width: 800,
                height: 600,
                mv: Some("light_1".to_owned()),
                tick: 7
            }
        );
    }

    /// A window talks to the device on the default address unless told another; a capture and a script to none
    /// unless told one (M6 line 51), so a test's or a walk's saves reach no game another process runs there.
    #[test]
    fn only_a_window_talks_to_the_default_device_unasked() {
        let default = Some(DEFAULT_LINK.parse().expect("an address"));
        let Ok(Launch::Window { options, .. }) = parse(&args("a.moves.ron")) else { panic!("a window") };
        assert_eq!(options.link, default);
        let Ok(Launch::Run(options, _)) = parse(&args("a.zone.ron --run a.commands.ron")) else {
            panic!("a run")
        };
        assert_eq!(options.link, None);
        let Ok(Launch::Run(options, _)) = parse(&args("--run a.edit.luau --link 127.0.0.1:7811")) else {
            panic!("a run told its device")
        };
        assert_eq!(options.link, default);
        let Ok(Launch::Capture(options, _)) = parse(&args("a.moves.ron --capture x.png")) else {
            panic!("a capture")
        };
        assert_eq!(options.link, None);
        assert_eq!(Options::default().link, None, "an editor a test makes");
    }

    #[test]
    fn a_program_name_is_not_a_file() {
        let Ok(Launch::Window { options, .. }) = parse_command_line(&args("sapphire_editor")) else {
            panic!("a window")
        };
        assert_eq!(options.file, None);
        let Ok(Launch::Window { options, .. }) = parse_command_line(&args("sapphire_editor a.moves.ron"))
        else {
            panic!("a window")
        };
        assert_eq!(options.file, Some(PathBuf::from("a.moves.ron")));
        assert!(parse_command_line(&[]).is_ok());
    }

    #[test]
    fn capture_options_need_a_destination() {
        for flag in ["--move punch", "--tick 0", "--size 1400x900"] {
            for mode in ["", "--run a.commands.ron"] {
                let why = parse(&args(&format!("{mode} {flag}"))).expect_err("no destination");
                assert!(why.contains("--capture"), "{why}");
            }
        }
    }

    #[test]
    fn a_misspelled_argument_fails_rather_than_doing_something_else() {
        for bad in ["--capturee x.png", "a b", "--link nowhere", "--tick many", "--size big", "--move"] {
            assert!(parse(&args(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_script_runs_and_a_session_records_by_their_own_arguments() {
        let Ok(Launch::Run(_, run)) = parse(&args("--run a.commands.ron --capture out.png --size 800x600"))
        else {
            panic!("a run")
        };
        assert_eq!(run.script, PathBuf::from("a.commands.ron"));
        assert_eq!(run.capture.map(|capture| (capture.width, capture.height)), Some((800, 600)));
        let Ok(Launch::Window { record, .. }) = parse(&args("a.moves.ron --record s.commands.ron")) else {
            panic!("a window that records")
        };
        assert_eq!(record, Some(PathBuf::from("s.commands.ron")));
        let Ok(Launch::Run(_, run)) = parse(&args("--run a.commands.ron --journal kept")) else {
            panic!("a run that keeps a journal")
        };
        assert_eq!(run.journal, Some(PathBuf::from("kept")));
        let Ok(Launch::Window { journal, .. }) = parse(&args("a.moves.ron --journal kept")) else {
            panic!("a window that keeps a journal elsewhere")
        };
        assert_eq!(journal, Some(PathBuf::from("kept")));
        // An editor script in Luau runs as a script of commands does (M6 T20), but a session records only commands.
        let Ok(Launch::Run(_, run)) = parse(&args("a.zone.ron --run rename.edit.luau --capture out.png"))
        else {
            panic!("a Luau run")
        };
        assert_eq!(run.script, PathBuf::from("rename.edit.luau"));
        let Ok(Launch::Run(_, run)) = parse(&args("--run Check.EDIT.LUAU")) else {
            panic!("a Luau run, whatever the suffix's case")
        };
        assert_eq!(run.script, PathBuf::from("Check.EDIT.LUAU"));
        for bad in [
            "--run a.ron",
            "--record a.ron",
            "--run a.luau",
            "a.moves.ron --record s.edit.luau",
            "--run a.commands.ron --record b.commands.ron",
            "a.moves.ron --capture x.png --record b.commands.ron",
            "--run a.commands.ron --tick 3",
            "--run a.commands.ron --capture x.png --move light_1",
            "a.moves.ron --capture x.png --journal kept",
            "--run a.commands.ron --journal",
        ] {
            assert!(parse(&args(bad)).is_err(), "{bad}");
        }
    }
}
