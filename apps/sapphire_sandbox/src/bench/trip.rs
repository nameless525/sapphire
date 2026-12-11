//! `--trip-from` (M6 W1b, `dev` builds): a counting walk's trip into its zone at a frame, by the stage's own trip
//! path, so a trip into a zone is counted (exit test 7's "a trip into a zone with an ocean") with no zone gaining an
//! exit and no digest moving.
//!
//! The walk stands first in the zone it trips from, at its `player_start`, with nothing walking. At its frame the
//! zone `--zone` names comes as a game's next zone does under a wipe: asked for and hurried
//! ([`Scene::prefetch_zone`](sapphire_stage::scene::Scene::prefetch_zone), `hurry_zone`), its pack's pipelines and its
//! look's built off the frame as it comes, then arrived in once it's ready (`arrive_in_zone`), where the rail
//! `--zone-walk` names starts (`walk_zone`) and the view is cut (`cut_view`, as the game's swap does), and the
//! arrival ended once its first cells are in (`end_arrival`). It leaves out what a game's swap does for its
//! player and its next trips: no figure is stood on the arrival (`stand_on`) and no exit is prefetched
//! (`prefetch_exits`), since the walk has neither. Every
//! frame between steps, prepares, records and counts as any other, so a pipeline the trip left to a frame fails the
//! bench as one its load left would. While the zone comes the bench's frames keep a game's pace, 60 a second, as a
//! wipe's frames do: unpaced, a bench's frames run a hundred times as fast as its zone's reads land, and the trip
//! would take most of the walk standing.

use std::time::Duration;

use sapphire_platform::AppInitError;
use sapphire_stage::scene::{ZoneLoad, ZoneTarget};

use super::Pace;
use crate::LOG_TARGET;
use crate::offscreen::Stage;
use crate::options::Options;

/// Where the trip has got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leg {
    /// Standing in the zone it trips from, until its frame.
    Standing,
    /// Asked for at this frame, coming.
    Coming { asked: u64 },
    /// Arrived in at this frame, its first cells coming.
    Arriving { asked: u64, arrived: u64 },
    /// Over at this frame.
    Over,
}

/// A counting walk's trip ([`Options::trip_from`]).
pub(crate) struct TripStep {
    target: ZoneTarget,
    /// The frame it goes at.
    at: u64,
    /// The rail walked once it's there, and at how many metres a second.
    rail: (String, f32),
    leg: Leg,
    /// A game's pace while the zone comes.
    pace: Pace,
}

impl TripStep {
    /// The trip `options` asks for, if any: the zone `--zone` names, its pack mounted to find it.
    pub(crate) fn of(stage: &mut Stage, options: &Options) -> Result<Option<Self>, AppInitError> {
        let (Some((_, at)), Some((stem, spawner)), Some(rail)) =
            (&options.trip_from, &options.zone, &options.zone_walk)
        else {
            return Ok(None);
        };
        let target = stage.content.zone_target(stem, spawner)?;
        let pace = Pace::new(Duration::from_secs(1) / 60);
        Ok(Some(Self { target, at: *at, rail: rail.clone(), leg: Leg::Standing, pace }))
    }

    /// Before each of the bench's frames: while the zone comes, waits for the frame's start at a game's pace.
    pub(crate) fn pace(&mut self) {
        if matches!(self.leg, Leg::Coming { .. }) {
            self.pace.wait();
        }
    }

    /// Takes the trip on after the bench's frame `frame`.
    pub(crate) fn frame(
        &mut self,
        stage: &mut Stage,
        options: &Options,
        frame: u64,
    ) -> Result<(), AppInitError> {
        let zone = self.target.zone;
        match self.leg {
            Leg::Standing if frame >= self.at => {
                let settings = options
                    .stream
                    .settings(stage.quality.active().id, stage.renderer.settings())
                    .ok_or_else(|| {
                        AppInitError::msg("--trip-from needs a zone to stream: not with --stream off")
                    })?;
                stage.scene.prefetch_zone(self.target.clone(), settings);
                stage.scene.hurry_zone(zone);
                self.leg = Leg::Coming { asked: frame };
            }
            Leg::Standing | Leg::Over => {}
            Leg::Coming { asked } => match stage.scene.zone_load(zone) {
                ZoneLoad::Ready => {
                    if stage.scene.arrive_in_zone(zone, &mut stage.content).is_none() {
                        return Err(AppInitError::msg(format!(
                            "--trip-from: zone {zone} was ready and didn't arrive"
                        )));
                    }
                    let (rail, speed) = (&self.rail.0, self.rail.1);
                    stage.scene.walk_zone(rail, speed, &stage.content).map_err(AppInitError::msg)?;
                    // The camera jumped, as a game's swap tells the history and the cached cascades.
                    stage.scene.cut_view();
                    self.leg = Leg::Arriving { asked, arrived: frame };
                }
                ZoneLoad::Failed(error) => {
                    return Err(AppInitError::msg(format!("--trip-from: zone {zone} didn't come: {error}")));
                }
                ZoneLoad::Waiting => {}
            },
            Leg::Arriving { asked, arrived } => {
                if stage.scene.zone_arrived(&stage.content) {
                    stage.scene.end_arrival(&mut stage.content);
                    tracing::info!(
                        target: LOG_TARGET,
                        %zone,
                        asked,
                        coming_frames = arrived - asked,
                        arriving_frames = frame - arrived,
                        "zone trip step"
                    );
                    self.leg = Leg::Over;
                }
            }
        }
        Ok(())
    }

    /// An error unless the trip is over by the walk's end.
    pub(crate) fn finish(&self) -> Result<(), AppInitError> {
        match self.leg {
            Leg::Over => Ok(()),
            leg => Err(AppInitError::msg(format!(
                "--trip-from: the walk ended with its trip into zone {} at {leg:?}",
                self.target.zone
            ))),
        }
    }
}
