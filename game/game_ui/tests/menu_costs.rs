//! What the game's menus cost a frame once warm, against spec §3.2's UI line of 0.3 ms desktop and 1.0 ms
//! mobile, and that they allocate nothing. Installs `CountingAllocator` as this binary's global allocator.
//!
//! `cargo test --release -p game_ui --test menu_costs -- --ignored --nocapture` prints the costs.

#![allow(clippy::print_stdout, reason = "printing the numbers is the ignored test's whole job")]
#![allow(clippy::disallowed_methods, reason = "timing them needs the OS clock, and nothing here ships")]

mod support;

use std::alloc::System;
use std::time::Instant;

use game_ui::menus::{CharacterModel, GameMenus, HudModel, MenuScreen, MenuSetup, PlayerSettings};
use sapphire_core::alloc::{self, CountingAllocator, PER_THREAD_COUNTS};
use sapphire_input::RawInput;
use sapphire_look::UiDrawList;
use sapphire_platform::{Scancode, Timestamp};
use sapphire_ui::Atlas;
use support::walk::{CHARACTER, SETTINGS};
use support::{Screens, assets, subtitles};

#[global_allocator]
static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

const SIZE: (u32, u32) = (1280, 720);
/// How many frames a measure takes: a good minute of a menu.
const FRAMES: u64 = 4000;
/// How often focus moves, in frames: a held stick's repeat is about this.
const STEP_EVERY: u64 = 12;

fn at(frame: u64) -> Timestamp {
    Timestamp::from_nanos(1_000_000_000 + frame * 16_666_667)
}

/// Japanese, the costlier language, with the fight's words and `over` on top.
fn menus(over: Option<MenuScreen>) -> (GameMenus, UiDrawList) {
    let settings = PlayerSettings { language: "ja".to_owned(), ..PlayerSettings::default() };
    let Screens { assets, menus: screens } = assets();
    let setup = MenuSetup {
        screens,
        settings,
        bindings: sapphire_controls::default_bindings().unwrap(),
        can_leave: true,
        can_mark: false,
        pseudo: false,
        version: support::VERSION.to_owned(),
    };
    let mut menus = GameMenus::new(assets, Atlas::paint(), setup).unwrap();
    menus.open(MenuScreen::HUD);
    if let Some(screen) = over {
        menus.open(screen);
    }
    let mut list = UiDrawList::default();
    // In, and every row's look and its kick seen once.
    for frame in 0..200 {
        frame_at(&mut menus, frame, &mut list);
    }
    (menus, list)
}

/// How long each of a cutscene's lines shows, in frames, and then as long with none, over and over.
const LINE_EVERY: u64 = 90;

/// A cutscene over the HUD (M3 Q4): the fight's words gone and the subtitles coming and going, each line
/// and its speaker in turn and then nothing.
fn follow_cutscene(menus: &mut GameMenus, frame: u64, lines: &[(String, Option<String>)]) {
    let model = menus.model_mut::<HudModel>(MenuScreen::HUD).unwrap();
    model.fight_words = 0.0;
    let line = lines.get((frame / LINE_EVERY) as usize % (lines.len() + 1));
    model
        .follow_subtitle(line.map(|(key, _)| key.as_str()), line.and_then(|(_, speaker)| speaker.as_deref()));
}

/// A frame of it: focus going up and down a list, and what's shown drawn.
fn frame_at(menus: &mut GameMenus, frame: u64, list: &mut UiDrawList) {
    let scancode = if frame / STEP_EVERY % 8 < 4 { Scancode::DOWN } else { Scancode::UP };
    let down = match frame % STEP_EVERY {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    };
    if let Some(down) = down {
        menus.controls_mut().push(at(frame), RawInput::Key { scancode, down });
    }
    menus.update(at(frame));
    menus.take_commands().for_each(drop);
    list.reset();
    menus.draw(SIZE, list);
}

#[test]
fn a_menu_frame_allocates_nothing_once_warm() {
    if !PER_THREAD_COUNTS {
        // Process-wide totals can't tell this thread's allocations from the test harness's.
        return;
    }
    for over in [None, Some(MenuScreen::PAUSE), Some(SETTINGS)] {
        let (mut menus, mut list) = menus(over);
        let ((), counts) = alloc::count_in_scope(|| {
            for frame in 200..1200 {
                frame_at(&mut menus, frame, &mut list);
            }
        });
        assert_eq!(counts.allocations, 0, "{over:?}: {counts:?}");
    }
}

#[test]
fn moving_between_warmed_skills_reuses_the_detail_buffer() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let (mut menus, mut list) = menus(Some(CHARACTER));
    // Finish the warm-up's round trip, back to the first skill.
    for frame in 200..288 {
        frame_at(&mut menus, frame, &mut list);
    }
    for step in 0..20 {
        let (scancode, expected) = if step % 2 == 0 {
            (Scancode::DOWN, "character-detail-dodge")
        } else {
            (Scancode::UP, "character-detail-attack")
        };
        for offset in 0..STEP_EVERY {
            let now = at(288 + step * STEP_EVERY + offset);
            if offset < 2 {
                menus.controls_mut().push(now, RawInput::Key { scancode, down: offset == 0 });
            }
            // Drawing changed text can allocate to shape it. The focus update itself mustn't.
            let ((), counts) = alloc::count_in_scope(|| menus.update(now));
            assert_eq!(counts.allocations, 0, "step {step}: {counts:?}");
            assert_eq!(menus.model_mut::<CharacterModel>(CHARACTER).unwrap().detail, expected);
            list.reset();
            menus.draw(SIZE, &mut list);
        }
    }
}

/// A cutscene's subtitle allocates nothing while its line holds. A new line costs its shaping, as any text
/// that changes does, on the frame it comes up.
#[test]
fn a_subtitle_allocates_nothing_while_its_line_holds() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let lines = subtitles();
    let (mut menus, mut list) = menus(None);
    let warm = 200 + LINE_EVERY * (lines.len() as u64 + 1);
    for frame in 200..warm {
        follow_cutscene(&mut menus, frame, &lines);
        frame_at(&mut menus, frame, &mut list);
    }
    for frame in warm..warm + 1000 {
        let ((), counts) = alloc::count_in_scope(|| {
            follow_cutscene(&mut menus, frame, &lines);
            frame_at(&mut menus, frame, &mut list);
        });
        let into = frame % LINE_EVERY;
        assert!(into == 0 || counts.allocations == 0, "frame {frame}, {into} into its line: {counts:?}");
    }
}

#[test]
#[ignore = "prints costs"]
fn costs() {
    for (label, over) in [
        ("the HUD's words", None),
        ("the pause over them", Some(MenuScreen::PAUSE)),
        ("the settings", Some(SETTINGS)),
        ("the character screen", Some(CHARACTER)),
        ("the dialogue panel", Some(MenuScreen::DIALOGUE)),
        ("a cutscene's subtitles", None),
    ] {
        let lines = if label.starts_with("a cutscene") { subtitles() } else { Vec::new() };
        let (mut menus, mut list) = menus(over);
        let mut samples: Vec<f64> = (200..200 + FRAMES)
            .map(|frame| {
                let start = Instant::now();
                if !lines.is_empty() {
                    follow_cutscene(&mut menus, frame, &lines);
                }
                frame_at(&mut menus, frame, &mut list);
                start.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        samples.sort_by(f64::total_cmp);
        let share = |share: f64| samples[((samples.len() - 1) as f64 * share).round() as usize];
        println!(
            "{label:<24} {:>4} quads   p50 {:>7.4} ms   p99 {:>7.4} ms",
            list.quads.len(),
            share(0.5),
            share(0.99)
        );
    }
}

#[test]
fn every_settled_modal_screen_has_an_allocation_free_frame() {
    if !PER_THREAD_COUNTS {
        return;
    }
    for entry in support::menus().screens.iter().filter(|screen| screen.modal) {
        let screen = MenuScreen::named(&entry.name);
        let (mut menus, mut list) = menus(Some(screen));
        assert!(menus.is_open(screen), "{}", entry.name);
        let ((), counts) = alloc::count_in_scope(|| {
            for frame in 200..300 {
                menus.update(at(frame));
                list.reset();
                menus.draw(SIZE, &mut list);
            }
        });
        assert_eq!(counts.allocations, 0, "{}: {counts:?}", entry.name);
    }
}

#[test]
fn boot_and_a_covered_fight_allocate_nothing_once_warm() {
    use game_ui::boot::BootScreen;
    use game_ui::hud::{FightHud, HudOptions};
    use game_ui::wipe::{WipeAsk, ZoneWipe};
    if !PER_THREAD_COUNTS {
        return;
    }
    let layer = |name| {
        let mut layer = assets().assets;
        layer.documents = vec![support::document_in(name, &[support::content().join("ui")])];
        layer
    };
    let mut boot = BootScreen::new(layer("boot"), "ja").unwrap();
    let mut list = UiDrawList::default();
    let mut draw_boot = || {
        list.reset();
        boot.show("boot-step-loading", 0.5);
        boot.draw(SIZE, 1. / 60., &mut list);
    };
    for _ in 0..120 {
        draw_boot();
    }
    let ((), counts) = alloc::count_in_scope(|| {
        for _ in 0..100 {
            draw_boot();
        }
    });
    assert_eq!(counts.allocations, 0, "boot: {counts:?}");

    let (mut menus, mut list) = menus(None);
    let mut hud = FightHud::new(HudOptions::default());
    let mut wipe = ZoneWipe::new(layer("zone_wipe"), Atlas::paint()).unwrap();
    let mut draw = |frame| {
        list.reset();
        menus.update(at(frame));
        wipe.follow(Some(WipeAsk::Cover), 1. / 60.);
        wipe.follow_warm_up(Default::default());
        hud.draw(SIZE, &mut list);
        menus.draw_with_wipe(SIZE, &mut list, &mut wipe);
    };
    for frame in 200..320 {
        draw(frame);
    }
    let ((), counts) = alloc::count_in_scope(|| {
        for frame in 320..420 {
            draw(frame);
        }
    });
    assert!(wipe.covered());
    assert!(wipe.tree().is_visible(wipe.tree().find("loading-text").unwrap()));
    assert_eq!(counts.allocations, 0, "covered fight: {counts:?}");
}
