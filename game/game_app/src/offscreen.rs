//! `--capture <png>`: the game with no window, for a run nobody's watching. Draws its ticks
//! (`game_flow::capture`), writes the last frame and exits. `main` runs it on desktop and iOS, and Android's
//! `SDL_main` when the launching intent asks (M3 Z2b), under an activity whose window nothing draws to.
//!
//! With `--patch-dir` it patches as the window does (M4 P4): what's staged there installed first, then the
//! boot's update from the build's host (or `--update-host`'s, in a dev build), and the launch confirmed once
//! the frame's drawn. Exit test 2's lane (`cargo xtask patch rehearse`) runs it so.

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use game_flow::boot::BootUpdate;
use game_flow::capture::GameCapture;
use game_flow::photo::{encode_png, picture_scale, take_picture};
use game_flow::show::GameShow;
use game_flow::update::Patches;
use game_ui::menus::PlayerSettings;
use sapphire_platform::{
    App, AppControl, AppInitError, AppMetadata, Event, Os, Platform, pictures_dir, save_picture,
};
use sapphire_stage::Stage;

use crate::LOG_TARGET;
use crate::app::GameApp;
use crate::options::Options;

/// Does it all in `init`, and the first frame exits.
pub struct OffscreenGame;

impl App for OffscreenGame {
    const METADATA: AppMetadata = GameApp::METADATA;

    fn init(platform: &mut Platform) -> Result<Self, AppInitError> {
        let options = Options::parse(platform.args()).map_err(AppInitError::msg)?.placed(platform);
        let path = options.capture.clone().ok_or_else(|| AppInitError::msg("no --capture"))?;
        let mut patches = options.patch_setup(platform).map(|setup| Patches::open(platform.host(), setup));
        let host = patches.as_ref().map_or(platform.host(), Patches::host).clone();
        // A run nobody's playing shows the defaults, whatever whoever's machine this is has chosen, but for a
        // phone's dynamic resolution: a capture draws without it, and what it shows and records says so.
        let settings = PlayerSettings { dynamic_resolution: false, ..PlayerSettings::default() };
        let (show, first) = options.show(platform, host.content(), settings.clone())?;
        let update = patches.as_ref().and_then(Patches::check).map(|update| BootUpdate {
            update,
            remake: options.make_show(platform.user_dir(), settings, None),
        });
        let capture = options.capture();
        #[cfg(feature = "playtest")]
        let mut playtest = options.save_dir.as_deref().and_then(|dir| {
            crate::playtest::Playtest::begin(platform, &GameApp::METADATA, dir, show.settings())
        });
        let mut picture = Picture::default();
        let captured =
            game_flow::capture::capture_timed(&host, show, &first, &capture, update, |stage, frame| {
                if frame.is_some() {
                    picture.follow(stage, &capture);
                }
                #[cfg(feature = "playtest")]
                if let Some(playtest) = &mut playtest {
                    playtest.captured(stage, frame);
                }
            })?;
        #[cfg(feature = "playtest")]
        if let Some(playtest) = playtest {
            playtest.end(None);
        }
        picture.saved(capture.photo)?;
        if let Some(patches) = &mut patches {
            if let Some(running) = captured.boot.as_ref().and_then(|boot| boot.updated.as_ref()) {
                patches.reopen(running).map_err(AppInitError::msg)?;
            }
            patches.confirm_launch();
        }
        let (width, height) = capture.size;
        write_png(&path, width, height, &captured.pixels)?;
        tracing::info!(target: LOG_TARGET, path = %path.display(), "captured");
        Ok(Self)
    }

    fn event(&mut self, _: &mut Platform, _: &Event) -> AppControl {
        AppControl::Continue
    }

    fn iterate(&mut self, _: &mut Platform) -> AppControl {
        AppControl::Exit
    }
}

/// Photo mode's picture in a capture with `--photo` (M6 W18): taken on the first frame photo mode's open, at the
/// device's scale of the capture's size, and written at once where the player's pictures go, since the capture's
/// process ends at its last frame, before a job writing it would.
#[derive(Default)]
struct Picture {
    taken: Option<Result<PathBuf, AppInitError>>,
}

impl Picture {
    fn follow(&mut self, stage: &mut Stage<GameShow>, capture: &GameCapture) {
        if !capture.photo || self.taken.is_some() || stage.show.photo_mode().is_none() {
            return;
        }
        let scale = picture_scale(Os::CURRENT);
        let saved = take_picture(stage, 1.0, capture.size, scale).and_then(|picture| {
            let png = picture.png().map_err(|error| AppInitError::msg(error.to_string()))?;
            let dir =
                pictures_dir(&GameApp::METADATA).map_err(|error| AppInitError::msg(error.to_string()))?;
            save_picture(&dir, &png, sapphire_time::calendar_seconds())
                .map_err(|error| AppInitError::msg(error.to_string()))
        });
        self.taken = Some(saved);
    }

    /// What came of it: nothing asked, a picture saved, or why not. A picture `asked` for and never taken is an
    /// error, so a run meant to prove a device saves one can't pass without one.
    fn saved(self, asked: bool) -> Result<(), AppInitError> {
        match self.taken {
            None if asked => Err(AppInitError::msg(
                "--photo: photo mode never opened over a fight, so no picture was taken (a capture of 20 frames or \
                 fewer without --at-tick, or a run that never reaches a fight)",
            )),
            None => Ok(()),
            Some(Ok(path)) => {
                tracing::info!(target: LOG_TARGET, path = %path.display(), "photo mode's picture saved");
                Ok(())
            }
            Some(Err(error)) => Err(error),
        }
    }
}

fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), AppInitError> {
    let named = |error: String| AppInitError::msg(format!("--capture {}: {error}", path.display()));
    let file = BufWriter::new(File::create(path).map_err(|error| named(error.to_string()))?);
    encode_png(file, width, height, rgba).map_err(|error| named(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `--photo` asked for a picture: a capture that never took one fails, one that wasn't asked passes.
    #[test]
    fn a_picture_asked_for_and_never_taken_fails_the_capture() {
        let error = Picture::default().saved(true).expect_err("asked, none taken");
        assert!(error.to_string().contains("no picture was taken"), "{error}");
        assert!(Picture::default().saved(false).is_ok());
    }

    /// A capture into a folder that isn't there names the file it couldn't write.
    #[test]
    fn a_picture_that_cannot_be_written_names_its_file() {
        let path = std::env::temp_dir().join("sapphire-no-such-folder").join("title.png");
        let error = write_png(&path, 1, 1, &[0; 4]).expect_err("no such folder").to_string();
        assert!(error.contains("title.png"), "{error}");
    }
}
