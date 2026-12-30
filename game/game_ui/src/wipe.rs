//! The wipe that hides a zone's load (M3 W4): a retained screen (`content/ui/zone_wipe.ui.ron`) over everything
//! but a pause opened during a trip, its machine driven by where the fight's trip has got (`game_combat::fight::trip`).
//!
//! A game's flow asks the same of it for a restart (M3 G1): cover, stand the new run, clear ([`WipeAsk`]).
//!
//! The trip asks it to cover as it starts, and waits for its `covered` state before the swap; once the new
//! zone's first cells are in, it asks it to uncover, and the trip ends when it's back to `clear`. Its clock is
//! the real time the fight's camera was given ([`FightShow::take_trip_time`](game_combat::fight::FightShow::take_trip_time)),
//! which in a capture is the steps' sixtieths, so a frame at a tick shows the same wipe every run. The tree
//! takes what it's told on a frame it draws, dated when the trip moved, and says it's covered a frame after it is.
//! Asked to turn back part way, it goes the rest of its way first: its slats leave on the other side from the one
//! they come in from, so there's no way back for them to take.
//!
//! With no trip and nothing on screen, it draws nothing and costs a branch. One look for every trip, and
//! that look's a first draft: the document's to change, not this.
//!
//! A trip holds covered until its zone's pipelines are warm (M4 H1's warm-up, which no frame waits on), its zone
//! loaded and the cells around where it arrives on the renderer. Held covered for longer than [`SLOW_AFTER`] it
//! shows how far the warm-up has got, in its corner (M4 H2): a cold cache's trip can take seconds.

use bevy_reflect::Reflect;
use game_combat::fight::trip::TripPhase;
use sapphire_assets::AssetId;
use sapphire_look::{UiDrawList, UiPageState};
use sapphire_platform::{AppInitError, Timestamp};
use sapphire_render::quality::TierId;
use sapphire_render::{PipelineInventory, Renderer, WarmUpProgress};
use sapphire_rhi::GpuContext;
use sapphire_stage::content::{Content, ScreenAssets};
use sapphire_stage::scene::stream_settings;
use sapphire_ui::Atlas;

use crate::hud::ShownFight;
use crate::screen::{ScreenStack, StackSetup};

/// The wipe's document: `content/ui/zone_wipe.ui.ron`, by its sidecar's ID.
pub const ZONE_WIPE: AssetId = AssetId::from_text("6b1d4e9a-2f73-4c58-9e06-d47a83b5c912");

/// How many points high the wipe lays out on any target, so its slats' offsets clear any screen's width.
const POINTS_HIGH: f32 = 720.0;

/// How long, in seconds on its clock, it holds covered before it shows how far the load has got: longer than a
/// warm trip takes, so a trip whose zone a hub had coming never shows it.
pub const SLOW_AFTER: f64 = 1.0;

/// What the wipe's paths read.
#[derive(Clone, Debug, Default, Reflect)]
pub struct WipeModel {
    /// It's held covered past [`SLOW_AFTER`]: it shows how far the load has got.
    pub slow: bool,
    /// How much of the renderer's warm-up is done, 0 to 1: 1 once nothing warms.
    pub progress: f32,
}

/// Loads the wipe and covers `shown`'s zone trips with it, if its fight goes between zones
/// ([`Fight::travels`](game_combat::fight::Fight::travels)), streaming zones as `tier` does: once the fight's
/// set, before its first frame. It draws from `atlas`, or the existing HUD or screen atlas when omitted. What it
/// draws through is built here, so its first frame builds nothing. Whether it did.
pub fn cover_trips(
    shown: &mut ShownFight,
    atlas: Option<Atlas>,
    content: &mut Content,
    renderer: &mut Renderer,
    gpu: &GpuContext,
    tier: TierId,
) -> Result<bool, AppInitError> {
    shown.fight.show.set_zone_streaming(stream_settings(tier, renderer.settings()));
    if !shown.fight.travels() {
        return Ok(false);
    }
    let atlas = atlas
        .or_else(|| shown.hud.as_ref().map(|hud| hud.atlas().clone()))
        .or_else(|| shown.screen.as_ref().map(|screen| screen.atlas().clone()))
        .unwrap_or_else(Atlas::paint);
    shown.wipe_trips(ZoneWipe::load(atlas, content, renderer, gpu)?);
    Ok(true)
}

/// What a wipe's asked to do: cover the screen, or clear it. A trip asks by its phase ([`Self::of_trip`]),
/// and a game's flow as it restarts a run (M3 G1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WipeAsk {
    Cover,
    Clear,
}

impl WipeAsk {
    /// What a trip in `phase` asks: to cover until its new zone's in, then to clear.
    #[must_use]
    pub fn of_trip(phase: TripPhase) -> Self {
        if phase == TripPhase::Uncovering { Self::Clear } else { Self::Cover }
    }
}

/// A wipe over a fight's stage: see the [module docs](self).
#[derive(Debug)]
pub struct ZoneWipe {
    /// Its one screen.
    layer: ScreenStack,
    /// Its clock, in seconds since it was made.
    now: f64,
    /// What it was last asked.
    asked: Option<WipeAsk>,
    /// What its machine's to be told on the first frame drawn from then on, and when, on its clock.
    told: Option<(&'static str, f64)>,
    /// When its slats have gone the way they were last told, on its clock.
    still_at: f64,
    /// How long, in seconds, its slats take to cover the screen or to clear it.
    way: f64,
    /// It has something on screen, or is about to.
    showing: bool,
    /// How long it's held covered, on its clock, while still asked to cover.
    covered_for: f64,
}

impl ZoneWipe {
    /// The wipe from what `Content::load_screens` gave for [`ZONE_WIPE`], over `atlas`.
    pub fn new(assets: ScreenAssets, atlas: Atlas) -> Result<Self, String> {
        let setup = StackSetup { locale: "en".to_owned(), pseudo: false, scale: 1.0 };
        let document = assets.documents.first().ok_or("no wipe document")?;
        let mut layer = ScreenStack::new(assets.tables, assets.fonts, atlas, setup)?;
        layer.push(document, Box::new(WipeModel::default()), Timestamp::from_nanos(0), Vec::new())?;
        let moves = document.timelines.iter().filter(|each| matches!(&*each.name, "cover" | "uncover"));
        let last_keys = moves.flat_map(|timeline| &timeline.tracks).filter_map(|track| track.keys.last());
        let way = last_keys.map(|key| f64::from(key.at)).fold(0.0, f64::max);
        Ok(Self {
            layer,
            now: 0.0,
            asked: None,
            told: None,
            still_at: 0.0,
            way,
            showing: false,
            covered_for: 0.0,
        })
    }

    /// [`ZONE_WIPE`], loaded, over `atlas`, with what it draws through built, so its first frame builds
    /// nothing.
    pub fn load(
        atlas: Atlas,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Self, AppInitError> {
        let assets = content.load_screens(&[ZONE_WIPE], renderer, gpu)?;
        let wipe = Self::new(assets, atlas).map_err(AppInitError::msg)?;
        renderer.prewarm(&PipelineInventory { ui: true, ..PipelineInventory::default() });
        Ok(wipe)
    }

    /// Takes what it's asked, by a trip or a game's flow, and the real time since the last call, before the
    /// frame. What it's told starts when the ask changed, however many steps went by with no frame drawn: a
    /// capture's frame shows the same wipe whichever frames came before it.
    pub fn follow(&mut self, ask: Option<WipeAsk>, dt: f32) {
        let at = self.now;
        if self.showing || ask.is_some() {
            self.now += f64::from(dt.max(0.0));
        }
        self.covered_for = if self.covered() && ask == Some(WipeAsk::Cover) {
            self.covered_for + f64::from(dt.max(0.0))
        } else {
            0.0
        };
        let turn = match (self.asked, ask) {
            (None | Some(WipeAsk::Clear), Some(WipeAsk::Cover)) => Some("cover"),
            (Some(WipeAsk::Cover), Some(WipeAsk::Clear) | None) => Some("uncover"),
            _ => None,
        };
        if let Some(turn) = turn {
            // One that ends before it's told leaves nothing to tell.
            self.told = match self.told {
                None => Some((turn, at.max(self.still_at))),
                Some(_) => None,
            };
        }
        self.showing |= ask == Some(WipeAsk::Cover);
        self.asked = ask;
    }

    /// Whether it covers the screen, as of its last frame.
    #[must_use]
    pub fn covered(&self) -> bool {
        self.told.is_none() && self.layer.tree(0).state() == Some("covered")
    }

    /// Whether the screen's clear of it, as of its last frame.
    #[must_use]
    pub fn clear(&self) -> bool {
        self.told.is_none() && self.layer.tree(0).state().is_none_or(|state| state == "clear")
    }

    /// How far the renderer's warm-up has got, as the content's last update saw it, for the next draw: what it
    /// shows once it's held covered past [`SLOW_AFTER`].
    pub fn follow_warm_up(&mut self, warm_up: WarmUpProgress) {
        let slow = self.covered_for >= SLOW_AFTER;
        let model = self.layer.model_mut::<WipeModel>(0).expect("the wipe reads a WipeModel");
        model.slow = slow;
        model.progress = if warm_up.warming { warm_up.fraction() } else { 1.0 };
    }

    /// What the renderer's glyph pages hold, for the next draw.
    pub fn follow_pages(&mut self, pages: UiPageState) {
        self.layer.follow_pages(pages);
    }

    /// Writes the wipe into `list`, over whatever's there, for a target of `size` pixels: nothing while it's
    /// clear and no trip asks for it.
    pub fn draw(&mut self, size: (u32, u32), list: &mut UiDrawList) {
        self.draw_over(size, list, None);
    }

    /// As [`Self::draw`], sharing the text of the stack already drawn underneath, if any.
    pub(crate) fn draw_over(
        &mut self,
        size: (u32, u32),
        list: &mut UiDrawList,
        owner: Option<&mut ScreenStack>,
    ) {
        if !self.showing || size.0 == 0 || size.1 == 0 {
            return;
        }
        let now = Timestamp::from_nanos((self.now * 1e9) as u64);
        self.layer.set_now(now);
        self.layer.set_scale(size.1 as f32 / POINTS_HIGH);
        let viewport = list.viewport;
        let first = list.quads.len();
        self.layer.draw_layer(0..usize::MAX, size, list, owner);
        // The slats travel in a 720-point design. The list has just one viewport, so only the
        // wipe's vertices and scissors move into the coordinates already used by the fight.
        if viewport != list.viewport && viewport.into_iter().chain(list.viewport).all(|n| n > 0.0) {
            let x = viewport[0] / list.viewport[0];
            let y = viewport[1] / list.viewport[1];
            for quad in &mut list.quads[first..] {
                for point in [&mut quad.origin, &mut quad.axis_x, &mut quad.axis_y] {
                    point[0] *= x;
                    point[1] *= y;
                }
            }
            for mask in list.masks.iter_mut().rev().take_while(|m| m.first as usize >= first) {
                if let Some(rect) = &mut mask.rect {
                    rect[0] *= x;
                    rect[1] *= y;
                    rect[2] *= x;
                    rect[3] *= y;
                }
            }
            list.viewport = viewport;
        }
        if let Some((event, at)) = self.told.take_if(|&mut (_, at)| at <= self.now) {
            self.still_at = at + self.way;
            self.layer.tree_mut(0).fire(event, Timestamp::from_nanos((at * 1e9) as u64));
        }
        if self.asked.is_none() && self.clear() {
            self.showing = false;
        }
    }

    /// The tree, for a test of where it's got.
    #[must_use]
    pub fn tree(&self) -> &sapphire_ui::UiTree {
        self.layer.tree(0)
    }
}

#[cfg(test)]
mod tests {
    use sapphire_assets::ui::UiDocument;

    use super::*;

    const DOCUMENT: &str = include_str!("../../../content/ui/zone_wipe.ui.ron");

    #[test]
    fn the_wipe_is_named_by_its_sidecar_and_reads() {
        let sidecar = include_str!("../../../content/ui/zone_wipe.ui.ron.meta");
        assert!(sidecar.contains(&ZONE_WIPE.to_string()), "{ZONE_WIPE} isn't in {sidecar}");
        UiDocument::from_document(DOCUMENT).expect("it reads");
    }

    fn wipe() -> ZoneWipe {
        let document = UiDocument::from_document(DOCUMENT).expect("it reads");
        let table =
            sapphire_loc::StringTable { locale: "en".to_owned(), ..sapphire_loc::StringTable::default() };
        let assets = ScreenAssets { documents: vec![document], tables: vec![table], fonts: Vec::new() };
        ZoneWipe::new(assets, Atlas::paint()).expect("a wipe")
    }

    /// Frames of 1/60 s, following `phase`, until `until` or a second's gone.
    fn frames(wipe: &mut ZoneWipe, phase: Option<TripPhase>, until: impl Fn(&ZoneWipe) -> bool) -> u32 {
        let mut list = UiDrawList::default();
        for frame in 0..60 {
            wipe.follow(phase.map(WipeAsk::of_trip), 1.0 / 60.0);
            if until(wipe) {
                return frame;
            }
            list.reset();
            wipe.draw((320, 180), &mut list);
        }
        panic!("it never got there: {:?}", wipe.tree().state());
    }

    #[test]
    fn a_trip_covers_then_clears_and_an_idle_wipe_draws_nothing() {
        let mut wipe = wipe();
        let mut list = UiDrawList::default();
        wipe.follow(None, 1.0 / 60.0);
        wipe.draw((320, 180), &mut list);
        assert!(list.quads.is_empty(), "nothing with no trip");
        assert!(wipe.clear());

        let covering = frames(&mut wipe, Some(TripPhase::Covering), ZoneWipe::covered);
        // Its slats take 0.32 s, staggered by 0.04 s: 0.52 s, and a frame to say so.
        assert!((30..=34).contains(&covering), "{covering} frames to cover");
        assert!(!wipe.clear());
        frames(&mut wipe, Some(TripPhase::Swapping), ZoneWipe::covered);
        let uncovering = frames(&mut wipe, Some(TripPhase::Uncovering), ZoneWipe::clear);
        assert!((30..=34).contains(&uncovering), "{uncovering} frames to clear");
        wipe.follow(None, 1.0 / 60.0);
        list.reset();
        wipe.draw((320, 180), &mut list);
        list.reset();
        wipe.follow(None, 1.0 / 60.0);
        wipe.draw((320, 180), &mut list);
        assert!(list.quads.is_empty(), "nothing once it's clear again");
    }

    #[test]
    fn an_empty_frame_keeps_a_pending_cover() {
        let mut wipe = wipe();
        wipe.follow(Some(WipeAsk::Cover), 1. / 60.);
        let mut list = UiDrawList::default();
        wipe.draw((1280, 0), &mut list);
        wipe.draw((0, 720), &mut list);
        assert!(list.quads.is_empty() && wipe.told.is_some());
        frames(&mut wipe, Some(TripPhase::Covering), ZoneWipe::covered);
    }

    #[test]
    fn slats_follow_the_existing_viewport_across_resizes() {
        let mut wipe = wipe();
        frames(&mut wipe, Some(TripPhase::Covering), ZoneWipe::covered);
        let mut list = UiDrawList::default();
        for size in [(1280, 720), (1920, 1080), (2520, 1080)] {
            for scale in [1.0, 1.5, 2.0] {
                for (_, player) in crate::menus::SIZES {
                    list.reset();
                    let viewport = [size.0 as f32, size.1 as f32].map(|n| n / (scale * player));
                    list.viewport = viewport;
                    wipe.draw(size, &mut list);
                    assert_eq!(list.viewport, viewport);
                    assert_eq!(list.quads.len(), 6);
                    let mut bottom = 0.0;
                    for slat in &list.quads {
                        assert!(slat.origin[0].abs() < 0.001);
                        assert!((slat.axis_x[0] - viewport[0]).abs() < 0.001);
                        assert!((slat.origin[1] - bottom).abs() < 0.001);
                        bottom = slat.origin[1] + slat.axis_y[1];
                    }
                    assert!((bottom - viewport[1]).abs() < 0.001);
                }
            }
        }
    }

    #[test]
    fn the_wipe_reads_its_model() {
        use bevy_reflect::Typed;
        use sapphire_assets::ui::UiModel;

        let document = UiDocument::from_document(DOCUMENT).expect("it reads");
        assert_eq!(document.model.as_deref(), Some("zone_wipe.model.ron"));
        let model = UiModel::from_document(include_str!("../../../content/ui/zone_wipe.model.ron"))
            .expect("it reads");
        assert_eq!(model, UiModel::of_type(WipeModel::type_info()));
        assert!(document.path_issues(&model).is_empty());
    }

    /// A load held covered shows how far it's got only past [`SLOW_AFTER`], and not once it uncovers: a warm
    /// trip's frames are what they were before M4 H2.
    #[test]
    fn a_load_held_long_shows_how_far_it_has_got() {
        let mut wipe = wipe();
        let loading = |wipe: &ZoneWipe| {
            let tree = wipe.tree();
            tree.is_visible(tree.find("loading").expect("its corner"))
        };
        let warming = WarmUpProgress { warming: true, steps: 4, steps_done: 1, built: 9 };
        frames(&mut wipe, Some(TripPhase::Covering), ZoneWipe::covered);
        let mut list = UiDrawList::default();
        let mut shown_after = None;
        for frame in 0..120 {
            wipe.follow(Some(WipeAsk::Cover), 1.0 / 60.0);
            wipe.follow_warm_up(warming);
            list.reset();
            wipe.draw((320, 180), &mut list);
            if loading(&wipe) {
                shown_after = Some(frame);
                break;
            }
        }
        let shown_after = shown_after.expect("a long hold shows its progress");
        assert!((58..=62).contains(&shown_after), "shown after {shown_after} frames");
        // Its bar is drawn last, as much of the track as is done, and the same each frame until more is.
        for (steps_done, points) in [(1, 60.0), (1, 60.0), (3, 180.0), (4, 240.0)] {
            wipe.follow(Some(WipeAsk::Cover), 1.0 / 60.0);
            wipe.follow_warm_up(WarmUpProgress { steps_done, ..warming });
            list.reset();
            wipe.draw((320, 180), &mut list);
            // The track is 240 points long and ends 48 from the right. The bar's last quad ends where it does, or
            // has its cap's margin past that.
            let end = list.quads.last().expect("its bar");
            let drawn = (end.origin[0] + end.clip[1] * end.axis_x[0]).min(1232.0) - 992.0;
            assert!((drawn - points).abs() < 0.01, "{drawn} of 240 points at {steps_done} of 4");
        }
        wipe.follow(Some(WipeAsk::Clear), 1.0 / 60.0);
        wipe.follow_warm_up(WarmUpProgress::default());
        list.reset();
        wipe.draw((320, 180), &mut list);
        assert!(!loading(&wipe), "uncovering hides it");
    }

    #[test]
    fn a_trip_begun_while_it_uncovers_covers_again() {
        let mut wipe = wipe();
        frames(&mut wipe, Some(TripPhase::Covering), ZoneWipe::covered);
        let mut list = UiDrawList::default();
        for _ in 0..5 {
            wipe.follow(Some(WipeAsk::Clear), 1.0 / 60.0);
            wipe.draw((320, 180), &mut list);
        }
        assert_eq!(wipe.tree().state(), Some("uncovering"));
        frames(&mut wipe, Some(TripPhase::Covering), ZoneWipe::covered);
    }

    /// How much of the screen the slats in `list` cover, 0 to 1.
    fn covered_share(list: &UiDrawList) -> f32 {
        let [wide, high] = list.viewport;
        let area = |slat: &sapphire_look::UiQuad| {
            let (left, right) = (slat.origin[0], slat.origin[0] + slat.axis_x[0]);
            (right.min(wide) - left.max(0.0)).max(0.0) * slat.axis_y[1]
        };
        list.quads.iter().map(area).sum::<f32>() / (wide * high)
    }

    /// Asked to turn back part way, its slats finish their way first rather than jump to where the other way
    /// starts, which bared the whole screen in a frame, or hid it. Turned back twice, it goes on as it was.
    #[test]
    fn a_wipe_asked_to_turn_back_moves_no_faster() {
        use WipeAsk::{Clear, Cover};
        let cases: [(&[(u32, WipeAsk)], &str); 4] = [
            (&[(8, Clear), (90, Cover)], "covered"),
            (&[(8, Cover), (90, Clear)], "clear"),
            (&[(8, Clear), (3, Cover), (90, Clear)], "clear"),
            (&[(8, Cover), (3, Clear), (90, Cover)], "covered"),
        ];
        for (asks, ends) in cases {
            let mut wipe = wipe();
            let mut shown = 0.0;
            if asks[0].1 == Clear {
                frames(&mut wipe, Some(TripPhase::Covering), ZoneWipe::covered);
                shown = 1.0;
            }
            let mut list = UiDrawList::default();
            let asked = asks.iter().flat_map(|&(frames, ask)| std::iter::repeat_n(ask, frames as usize));
            for (frame, ask) in asked.enumerate() {
                wipe.follow(Some(ask), 1.0 / 60.0);
                list.reset();
                wipe.draw((1280, 720), &mut list);
                let share = covered_share(&list);
                // Left alone it moves at most 0.08 of the screen a frame.
                assert!((share - shown).abs() < 0.1, "{asks:?}, frame {frame}: {shown} to {share}");
                shown = share;
            }
            assert_eq!(wipe.tree().state(), Some(ends), "{asks:?}");
        }
    }
}
