use std::fmt::Write as _;

use sapphire_look::UiQuad;

use super::*;
use crate::layout::Insets;

/// The shipped look's colors, by what they mean.
const LOOK: HudLook = HudLook::shipped();
const MINT: [u8; 4] = LOOK.player;
const ROSE: [u8; 4] = LOOK.enemy;
const EMBER: [u8; 4] = LOOK.loss;
const VIOLET: [u8; 4] = LOOK.meter;
const ELEMENT: [u8; 4] = LOOK.element;
const LIT: [u8; 4] = LOOK.lit;
const VIOLET_INK: [u8; 4] = LOOK.ready_fill;

/// Whether `quad` fills with `color`: flat, or brightening to it along a bar.
fn fills(quad: &UiQuad, color: [u8; 4]) -> bool {
    quad.color == color || (quad.gradient != [0.0; 3] && quad.color_end == color)
}

fn ms(ms: u64) -> Timestamp {
    Timestamp::from_nanos(ms * 1_000_000)
}

/// iPhone 17 Pro's landscape insets, about.
const NOTCHED: Insets = Insets { left: 62.0, top: 0.0, right: 62.0, bottom: 21.0 };
/// A notch that's on the top instead, and a tall bar on the left: nothing should cross either.
const STRANGE: Insets = Insets { left: 90.0, top: 48.0, right: 10.0, bottom: 34.0 };

/// Frames every layout must hold on: the three aspect ratios of spec §5.17, real devices, with and
/// without insets, and a window smaller than any phone, which shrinks to fit.
fn frames() -> Vec<(&'static str, UiMetrics)> {
    let frame = |w: f32, h: f32, insets| UiMetrics::new(Vec2::new(w, h), insets);
    vec![
        ("4:3", frame(480.0, 360.0, Insets::default())),
        ("16:9", frame(640.0, 360.0, Insets::default())),
        ("21:9", frame(840.0, 360.0, Insets::default())),
        ("4:3 with a notch", frame(480.0, 360.0, NOTCHED)),
        ("16:9 with a notch", frame(640.0, 360.0, NOTCHED)),
        ("21:9 with a notch", frame(840.0, 360.0, NOTCHED)),
        ("16:9 strange", frame(640.0, 360.0, STRANGE)),
        ("iPhone 17 Pro", frame(874.0, 402.0, NOTCHED)),
        ("iPad Air", frame(1180.0, 820.0, Insets { bottom: 20.0, ..Insets::default() })),
        ("a wide Android phone", frame(914.0, 411.0, Insets { left: 32.0, ..Insets::default() })),
        // The narrowest phone a party's slots and swap stand on (M5 C9), and the smallest phone in landscape.
        ("iPhone SE", frame(667.0, 375.0, Insets::default())),
        ("a desktop", frame(1920.0, 1080.0, Insets::default())),
        ("a tiny window", frame(320.0, 180.0, Insets::default())),
    ]
}

fn hit_circle(button: &ButtonLayout) -> Rect {
    Rect::around(button.center, Vec2::splat(button.hit))
}

/// Every problem with `layout`, for one frame.
fn problems(name: &str, layout: &HudLayout) -> String {
    let mut problems = String::new();
    let safe = layout.safe;
    let mut fail = |what: String| {
        let _ = writeln!(problems, "{name}: {what}");
    };
    let drawn = [
        ("attack", layout.attack.rect()),
        ("dodge", layout.dodge.rect()),
        ("skill", layout.skill.rect()),
        // With its energy's ring around it.
        ("ultimate", Rect::around(layout.ultimate.center, Vec2::splat(layout.ultimate.half * ULTIMATE_RING))),
        ("player's health", layout.player.hp),
        ("player's energy", layout.energy),
        ("player's poise", layout.player.poise),
        ("enemy's health", layout.enemy.hp),
        ("enemy's poise", layout.enemy.poise),
        ("the stick at rest", Rect::around(layout.stick.rest, Vec2::splat(layout.stick.radius))),
        ("swap", layout.swap.rect()),
        // A party's slots (M5 C9): each chip, and its health with room for two digits of seconds after it.
        ("the party's first slot", party_row(layout, 0)),
        ("the party's second slot", party_row(layout, 1)),
        ("the party's third slot", party_row(layout, 2)),
    ];
    for (index, (what, rect)) in drawn.iter().enumerate() {
        if !safe.contains_rect(*rect) {
            fail(format!("{what} {rect:?} leaves the safe area {safe:?}"));
        }
        for (other, against) in &drawn[index + 1..] {
            if rect.overlaps(*against) {
                fail(format!("{what} {rect:?} overlaps {other} {against:?}"));
            }
        }
    }
    let buttons = [
        ("attack", &layout.attack),
        ("dodge", &layout.dodge),
        ("skill", &layout.skill),
        ("ultimate", &layout.ultimate),
        ("swap", &layout.swap),
    ];
    for (index, (what, button)) in buttons.iter().enumerate() {
        if !safe.contains_rect(hit_circle(button)) {
            fail(format!("{what}'s hit circle {:?} leaves the safe area", hit_circle(button)));
        }
        if button.hit < button.half {
            fail(format!("{what} can't be pressed everywhere it shows"));
        }
        for (other, against) in &buttons[index + 1..] {
            if button.center.distance(against.center) < button.hit + against.hit {
                fail(format!("{what}'s and {other}'s hit circles overlap"));
            }
        }
        if layout.stick.zone.overlaps(hit_circle(button)) {
            fail(format!("the stick's zone reaches {what}"));
        }
        // A finger's reach, on a phone: 44 points across at least (Apple's minimum). A smaller
        // frame scales everything, this too.
        if button.hit * 2.0 < 44.0 * layout.scale {
            fail(format!("{what}'s hit circle is too small for a thumb: {}", button.hit * 2.0));
        }
    }
    if !safe.contains_rect(layout.stick.zone) {
        fail(format!("the stick's zone {:?} leaves the safe area", layout.stick.zone));
    }
    if !layout.stick.zone.contains(layout.stick.rest) {
        fail("the stick rests outside its own zone".to_owned());
    }
    problems
}

/// A party slot's row as it's drawn: its chip, leaning, to the end of two digits of its rest's seconds at
/// the largest text after its health.
fn party_row(layout: &HudLayout, place: usize) -> Rect {
    let party = &layout.party;
    let row = &party.rows[place];
    let chip = Rect::around(row.chip, Vec2::splat(party.chip_half));
    let digits = row.digits.x + 2.0 * 0.71 * party.digit_height * 1.5;
    Rect::new(chip.min, Vec2::new(digits, chip.max.y.max(row.hp.max.y)))
}

#[test]
fn every_layout_holds_inside_the_safe_area_with_nothing_overlapping() {
    let failures: String =
        frames().iter().map(|(name, metrics)| problems(name, &HudLayout::new(*metrics))).collect();
    assert!(failures.is_empty(), "\n{failures}");
}

#[test]
fn anchors_keep_each_widget_s_distance_from_its_edge_across_aspect_ratios() {
    // Each width's safe area is at least as wide as a phone's, so nothing scales here. 4:3 with a
    // notch, which no device has, shrinks to fit instead: see `every_layout_holds`.
    for (first_width, insets) in [(480.0, Insets::default()), (640.0, NOTCHED)] {
        let layouts = [first_width, 720.0, 840.0, 1100.0]
            .map(|width| HudLayout::new(UiMetrics::new(Vec2::new(width, 360.0), insets)));
        let first = &layouts[0];
        for layout in &layouts {
            let safe = layout.safe;
            let first_safe = first.safe;
            assert_eq!(layout.scale, 1.0);
            // The right thumb's cluster stays on the corner, the left thumb's stick on its own.
            assert_eq!(safe.max - layout.attack.center, first_safe.max - first.attack.center);
            assert_eq!(safe.max - layout.dodge.center, first_safe.max - first.dodge.center);
            assert_eq!(safe.max - layout.skill.center, first_safe.max - first.skill.center);
            assert_eq!(safe.max - layout.ultimate.center, first_safe.max - first.ultimate.center);
            assert_eq!(safe.max - layout.swap.center, first_safe.max - first.swap.center);
            assert_eq!(layout.party.rows[0].chip - safe.min, first.party.rows[0].chip - first_safe.min);
            assert_eq!(layout.energy.min - safe.min, first.energy.min - first_safe.min);
            assert_eq!(layout.stick.rest - safe.min, first.stick.rest - first_safe.min);
            // The player's bars on the top left, the enemy's on the middle of the top.
            assert_eq!(layout.player.hp.min - safe.min, first.player.hp.min - first_safe.min);
            let middle = safe.center().x;
            assert!((layout.enemy.hp.center().x - middle).abs() < 1e-3);
            assert_eq!(layout.enemy.hp.min.y - safe.min.y, first.enemy.hp.min.y - first_safe.min.y);
        }
    }
}

#[test]
fn insets_move_the_controls_by_what_they_cover() {
    let plain = HudLayout::new(UiMetrics::new(Vec2::new(874.0, 402.0), Insets::default()));
    let notched = HudLayout::new(UiMetrics::new(Vec2::new(874.0, 402.0), NOTCHED));
    assert_eq!(notched.attack.center - plain.attack.center, Vec2::new(-NOTCHED.right, -NOTCHED.bottom));
    assert_eq!(notched.stick.rest - plain.stick.rest, Vec2::new(NOTCHED.left, -NOTCHED.bottom));
    assert_eq!(notched.player.hp.min.x - plain.player.hp.min.x, NOTCHED.left);
}

fn values() -> HudValues {
    HudValues {
        player: FighterValues { hp: 0.8, poise: 0.5, hp_points: Some(6480) },
        enemy: Some(FighterValues { hp: 0.6, poise: 0.3, hp_points: None }),
        skill: SkillValues { cooldown: 0.5, seconds: Some(3) },
        ..HudValues::default()
    }
}

fn quad_corners(quad: &UiQuad) -> [Vec2; 4] {
    let origin = Vec2::from(quad.origin);
    let (x, y) = (Vec2::from(quad.axis_x), Vec2::from(quad.axis_y));
    [origin, origin + x, origin + y, origin + x + y]
}

/// The list a HUD with `values` draws at `layout`, with nobody on the zones.
fn draw(layout: &HudLayout, values: &HudValues) -> UiDrawList {
    let mut hud = CombatHud::new();
    let actions = TouchActions::default();
    hud.update(ms(0), values, &actions);
    let mut list = UiDrawList::default();
    hud.draw(layout, &actions, &mut list);
    list
}

#[test]
fn a_draw_names_its_atlas_and_viewport_and_counts_its_quads() {
    let layout = HudLayout::new(UiMetrics::new(Vec2::new(640.0, 360.0), Insets::default()));
    let mut hud = CombatHud::new();
    let actions = TouchActions::default();
    hud.update(ms(0), &values(), &actions);
    let mut list = UiDrawList::default();
    let stats = hud.draw(&layout, &actions, &mut list);
    assert_eq!(list.viewport, [640.0, 360.0]);
    assert!(Arc::ptr_eq(list.atlas.as_ref().unwrap(), hud.atlas()));
    assert_eq!(stats.quads as usize, list.quads.len());
    assert!(stats.quads < 64, "{} quads for a frame with no damage numbers", stats.quads);
    // A second draw appends, for a caller drawing more over it.
    let stats = hud.draw(&layout, &actions, &mut list);
    assert_eq!(stats.quads as usize * 2, list.quads.len());
}

#[test]
fn a_fighter_with_no_enemy_draws_fewer_bars() {
    let layout = HudLayout::new(UiMetrics::new(Vec2::new(640.0, 360.0), Insets::default()));
    let with = draw(&layout, &values()).quads.len();
    let alone = draw(&layout, &HudValues { enemy: None, ..values() }).quads.len();
    assert!(alone < with);
}

/// A full unit of the bar's distance field in points.
fn bar_field_points(track: &UiQuad, list: &UiDrawList) -> f32 {
    let atlas = list.atlas.as_ref().unwrap();
    let texels = (track.uv[3] - track.uv[1]) * atlas.height as f32;
    track.axis_y[1] * 2.0 * atlas.spread / texels
}

#[test]
fn empty_thin_tracks_keep_their_rims_outside_the_fill() {
    let layout = HudLayout::new(UiMetrics::new(Vec2::new(1280.0, 720.0), Insets::default()));
    let mut party = PartyValues::default();
    party.push(PartyMember::default());
    let mut empty = HudValues {
        enemy: Some(FighterValues::default()),
        ultimate: Some(UltimateValues::default()),
        party: Some(party),
        ..HudValues::default()
    };
    empty.others.push(0.0);
    let list = draw(&layout, &empty);
    let other = Rect::around(
        layout.others.center(),
        Vec2::new(OTHER_BAR_WIDTH - OTHER_BAR_GAP, layout.others.height()) * 0.5,
    );
    for rect in [layout.player.poise, layout.enemy.poise, layout.energy, other, layout.party.rows[0].hp] {
        let track = list
            .quads
            .iter()
            .find(|quad| {
                let [start, _, _, end] = quad_corners(quad);
                quad.color == LOOK.track && ((start + end) * 0.5 - rect.center()).length() < 1e-3
            })
            .expect("track");
        let points = bar_field_points(track, &list);
        assert_eq!(track.outline_color, LOOK.rim);
        assert!((track.outline * points - LOOK.rim_width).abs() < 1e-3, "{rect:?}");
        // Recover the inner edge from the field. The track still meets the fill on all four sides.
        let inset = Vec2::splat(track.edge * points);
        let [start, _, _, end] = quad_corners(track);
        assert!((start + inset - rect.min).length() < 1e-3);
        assert!((end - inset - rect.max).length() < 1e-3);
    }
}

#[test]
fn no_rim_remains_when_the_enemy_has_no_room_for_its_bars() {
    let design = HudDesign { bars_gap: 640.0, ..*HudDesign::shipped() };
    let layout = HudLayout::designed(UiMetrics::new(Vec2::new(640.0, 360.0), Insets::default()), &design);
    assert_eq!(layout.enemy.poise.width(), 0.0);
    let alone = draw(&layout, &HudValues { enemy: None, ..values() });
    assert_eq!(draw(&layout, &values()).quads.len(), alone.quads.len());
}

/// A boss's bars draw in the boss's place, wider than a foe's, with an inked mark across its health for each
/// phase it has room for, and none at either end of the bar (M3 B3).
#[test]
fn a_boss_draws_its_bars_in_its_own_place_with_a_mark_for_each_phase() {
    let layout = HudLayout::new(UiMetrics::new(Vec2::new(874.0, 402.0), Insets::default()));
    assert!(layout.boss.hp.width() > layout.enemy.hp.width(), "wider than a foe's");
    assert!(layout.boss.hp.height() > layout.enemy.hp.height(), "and taller");
    let foe = draw(&layout, &values()).quads;
    let mut boss = BossBar::default();
    for share in [0.75, 0.5, 0.25, 0.0, 1.0, f32::NAN] {
        boss.mark(share);
    }
    assert_eq!(boss.marks(), [0.75, 0.5, 0.25], "an end, or no number, says nothing");
    let drawn = draw(&layout, &HudValues { boss: Some(boss), ..values() }).quads;
    assert_eq!(drawn.len(), foe.len() + 3, "a mark each");
    let inked = drawn.iter().filter(|quad| quad.color[..3] == INK[..3]).count();
    assert_eq!(inked, foe.iter().filter(|quad| quad.color[..3] == INK[..3]).count() + 3);
    let alone = draw(&layout, &HudValues { enemy: None, boss: Some(boss), ..values() }).quads;
    assert_eq!(
        alone.len(),
        draw(&layout, &HudValues { enemy: None, ..values() }).quads.len(),
        "no foe, no marks"
    );

    let mut full = BossBar::default();
    for _ in 0..MAX_PHASE_MARKS + 2 {
        full.mark(0.5);
    }
    assert_eq!(full.marks().len(), MAX_PHASE_MARKS, "what it has no room for isn't shown");
}

/// A small bar for each other foe, in a row under the enemy's, each inside it however narrow the frame. With
/// none, it draws what it always drew.
#[test]
fn other_foes_get_a_small_bar_each() {
    let drawn = |metrics: UiMetrics, count: usize| {
        let layout = HudLayout::new(metrics);
        let mut others = OtherFoes::default();
        for _ in 0..count {
            others.push(0.5);
        }
        let list = draw(&layout, &HudValues { others, ..values() });
        (layout, list.quads)
    };
    for size in [Vec2::new(640.0, 360.0), Vec2::new(480.0, 360.0), Vec2::new(2000.0, 900.0)] {
        let metrics = UiMetrics::new(size, Insets::default());
        let (layout, none) = drawn(metrics, 0);
        assert!(layout.others.min.y >= layout.enemy.poise.max.y, "it's under the bars");
        let (_, full) = drawn(metrics, MAX_OTHER_FOES);
        assert_eq!(full.len(), none.len() + 2 * MAX_OTHER_FOES, "{size}: a case and its fill");
    }

    let mut layout = HudLayout::new(UiMetrics::new(Vec2::new(1280., 720.), Insets::default()));
    layout.others.max.x = layout.others.min.x + 40.;
    let none = draw(&layout, &values()).quads.len();
    for count in [1, MAX_OTHER_FOES] {
        let mut others = OtherFoes::default();
        for _ in 0..count {
            others.push(0.5);
        }
        let list = draw(&layout, &HudValues { others, ..values() });
        assert_eq!(list.quads.len(), none + 2 * count);
        let mut tracks = list.quads.iter().filter(|quad| {
            let [start, _, _, end] = quad_corners(quad);
            quad.color == LOOK.track && layout.others.contains((start + end) * 0.5)
        });
        let gap = layout.others.width() / count as f32 * (OTHER_BAR_GAP / OTHER_BAR_WIDTH);
        for _ in 0..count {
            let track = tracks.next().expect("other foe's track");
            let rim = track.outline * bar_field_points(track, &list);
            assert!((rim - LOOK.rim_width.min(gap * 0.5)).abs() < 1e-3, "{rim} rim in a gap of {gap}");
        }
    }
    let mut foes = OtherFoes::default();
    for _ in 0..MAX_OTHER_FOES + 3 {
        foes.push(1.0);
    }
    assert_eq!(foes.bars().len(), MAX_OTHER_FOES, "what it has no room for isn't shown");
}

/// A pause adds a veil over all of the frame and two bars in its middle, on top of what was there and
/// nothing else, and off again draws what it drew. No scene pauses, so no golden moves.
#[test]
fn a_pause_lays_a_veil_over_the_frame_and_a_mark_in_its_middle() {
    let mut frames = frames();
    frames.push(("portrait", UiMetrics::new(Vec2::new(360.0, 800.0), Insets::default())));
    let bar = Atlas::paint().sprites.bar;
    for (name, metrics) in frames {
        let layout = HudLayout::new(metrics);
        let mut hud = CombatHud::new();
        let actions = &TouchActions::default();
        hud.update(ms(0), &values(), actions);
        let draw = |hud: &CombatHud| {
            let mut list = UiDrawList::default();
            hud.draw(&layout, actions, &mut list);
            list.quads
        };
        let plain = draw(&hud);
        hud.show_pause(true);
        let paused = draw(&hud);
        assert_eq!(paused[..plain.len()], plain[..], "{name}: what was there stays");
        let [veil, first, second] = paused[plain.len()..] else {
            panic!("{name}: {} quads over the HUD", paused.len() - plain.len());
        };

        // The shape inside its cell's margin, less its corners' radius, covers the frame.
        let corners = quad_corners(&veil);
        let per_texel = veil.axis_y[1] / (bar.size[1] + 2.0 * crate::atlas::SPREAD);
        let inset = (crate::atlas::SPREAD + crate::atlas::BAR_CORNER) * per_texel;
        assert!(corners[0].x + inset <= 0.0 && corners[0].y + inset <= 0.0, "{name}: {corners:?}");
        assert!(
            corners[3].x - inset >= metrics.size.x && corners[3].y - inset >= metrics.size.y,
            "{name}: {corners:?}"
        );

        // The mark stands in the safe area's middle, a bar to each side, longer than wide and upright.
        let middle = metrics.safe().center();
        let center = |quad: &UiQuad| (quad_corners(quad)[0] + quad_corners(quad)[3]) * 0.5;
        assert!(center(&first).x < middle.x && middle.x < center(&second).x, "{name}");
        assert!(((center(&first) + center(&second)) * 0.5 - middle).length() < 1e-3, "{name}");
        assert_eq!(first.uv, bar.uv);
        assert!(
            first.axis_x[1] < 0.0 && first.axis_x[1].abs() > first.axis_y[0].abs(),
            "{name}: it stands up"
        );
        assert!(first.axis_x[0].abs() < 1e-6, "{name}: upright, as the rest are");

        hud.show_pause(false);
        assert_eq!(draw(&hud), plain, "{name}: off again");
    }
}

/// Who came in has less than who left, and no hit landed: no segment of health shows as lost, on their
/// bar alone. The same drop without a swap is a hit, and shows.
#[test]
fn someone_coming_in_with_less_shows_no_loss() {
    let layout = HudLayout::new(UiMetrics::new(Vec2::new(640.0, 360.0), Insets::default()));
    let mut hud = CombatHud::new();
    let actions = &TouchActions::default();
    let fighters = |player: f32, enemy: f32| HudValues {
        player: FighterValues { hp: player, ..FighterValues::default() },
        enemy: Some(FighterValues { hp: enemy, ..FighterValues::default() }),
        ..HudValues::default()
    };
    let losses = |hud: &CombatHud| {
        let mut list = UiDrawList::default();
        hud.draw(&layout, actions, &mut list);
        let shown = |quad: &&UiQuad| quad.color == EMBER;
        list.quads.iter().filter(shown).count()
    };
    hud.update(ms(0), &fighters(0.9, 0.8), actions);
    assert_eq!(losses(&hud), 0);
    hud.update(ms(16), &fighters(0.5, 0.8), actions);
    assert_eq!(losses(&hud), 1, "a hit shows");

    hud.fighters_came_in([true, false]);
    hud.update(ms(32), &fighters(0.3, 0.8), actions);
    assert_eq!(losses(&hud), 0, "nobody hit whoever came in, and the last one's loss went with them");
    hud.update(ms(48), &fighters(0.2, 0.8), actions);
    assert_eq!(losses(&hud), 1, "their first hit shows");

    // Each fighter's own: the enemy's loss stands through the player's swap, and goes with its own.
    hud.fighters_came_in([true, false]);
    hud.update(ms(64), &fighters(0.2, 0.6), actions);
    assert_eq!(losses(&hud), 1, "the enemy's hit, alone");
    hud.fighters_came_in([true, false]);
    hud.update(ms(80), &fighters(0.2, 0.6), actions);
    assert_eq!(losses(&hud), 1, "the enemy's trail doesn't start over with the player's");
    hud.fighters_came_in([false, true]);
    hud.update(ms(96), &fighters(0.2, 0.4), actions);
    assert_eq!(losses(&hud), 0, "its own does");
}

#[test]
fn the_trailing_segment_holds_then_catches_up_on_the_real_clock() {
    let mut trail = Trail::default();
    trail.update(0.8, 0.0);
    assert_eq!((trail.value, trail.trail), (0.8, 0.8), "the first value shows no loss");
    trail.update(0.5, 0.016);
    assert_eq!((trail.value, trail.trail), (0.5, 0.8), "the loss shows");
    // Inside the hold nothing moves, however frames fall.
    for _ in 0..20 {
        trail.update(0.5, 0.016);
    }
    assert_eq!(trail.trail, 0.8);
    for _ in 0..3 {
        trail.update(0.5, 0.016);
    }
    assert!(trail.hold <= TRAIL_HOLD);
    // Past it, it closes at its rate down to the value, no further.
    for _ in 0..200 {
        trail.update(0.5, 0.016);
    }
    assert_eq!(trail.trail, 0.5);
    // A second hit in the catching up holds again.
    trail.update(0.3, 0.016);
    assert_eq!(trail.trail, 0.5);
    // A heal takes the segment along at once.
    trail.update(0.9, 0.016);
    assert_eq!((trail.value, trail.trail), (0.9, 0.9));
}

#[test]
fn a_hit_shows_in_the_bar_s_quads_through_the_real_clock_alone() {
    let layout = HudLayout::new(UiMetrics::new(Vec2::new(640.0, 360.0), Insets::default()));
    let actions = TouchActions::default();
    let mut hud = CombatHud::new();
    let at = |hud: &mut CombatHud, time: u64, hp: f32| {
        let values =
            HudValues { player: FighterValues { hp, poise: 0.5, hp_points: None }, ..HudValues::default() };
        hud.update(ms(time), &values, &actions);
        let mut list = UiDrawList::default();
        hud.draw(&layout, &actions, &mut list);
        list.quads.iter().filter(|quad| quad.color == EMBER).count()
    };
    assert_eq!(at(&mut hud, 0, 0.8), 0, "nothing lost yet");
    assert_eq!(at(&mut hud, 16, 0.6), 1, "a trailing segment");
    assert_eq!(at(&mut hud, 300, 0.6), 1, "held");
    assert_eq!(at(&mut hud, 3000, 0.6), 0, "caught up, however long the frame");
}

#[test]
fn a_damage_number_punches_in_floats_up_fades_and_goes() {
    let layout = HudLayout::new(UiMetrics::new(Vec2::new(640.0, 360.0), Insets::default()));
    let actions = TouchActions::default();
    let mut hud = CombatHud::new();
    hud.update(ms(1000), &HudValues::default(), &actions);
    let baseline = {
        let mut list = UiDrawList::default();
        hud.draw(&layout, &actions, &mut list);
        list.quads.len()
    };
    let spawned_at = Vec2::new(320.0, 180.0);
    hud.spawn_damage(1284, spawned_at, DamageKind::Normal);
    // The digits' quads at `time`: their height, the row's middle and their alpha.
    let snapshot = |hud: &mut CombatHud, time: u64| {
        hud.update(ms(time), &HudValues::default(), &actions);
        let mut list = UiDrawList::default();
        let stats = hud.draw(&layout, &actions, &mut list);
        let digits = &list.quads[baseline..];
        let shape = digits.first().map(|quad| {
            let [top, _, bottom, _] = quad_corners(quad);
            (bottom.y - top.y, (top.y + bottom.y) * 0.5, quad.color[3])
        });
        (digits.len(), stats.damage_numbers, shape)
    };
    let (count, shown, shape) = snapshot(&mut hud, 1000);
    assert_eq!((count, shown), (4, 1), "one number, four digits");
    let (born_height, born_y, born_alpha) = shape.unwrap();
    assert_eq!(born_alpha, 255);
    assert!((born_y - spawned_at.y).abs() < 1e-3, "at the hit");

    let (_, _, shape) = snapshot(&mut hud, 1140);
    let (settled_height, settled_y, _) = shape.unwrap();
    assert!((born_height / settled_height - 1.35).abs() < 1e-3, "popped in at 1.35×");
    assert!(settled_y < born_y, "rising");

    let (_, _, shape) = snapshot(&mut hud, 1800);
    let (_, late_y, late_alpha) = shape.unwrap();
    assert!(late_y < settled_y, "still rising");
    assert!(late_alpha < 255, "fading");

    let (count, shown, _) = snapshot(&mut hud, 1950);
    assert_eq!((count, shown), (0, 0), "gone at its end");
}

#[test]
fn damage_numbers_past_the_limit_replace_the_oldest() {
    let actions = TouchActions::default();
    let layout = HudLayout::new(UiMetrics::new(Vec2::new(640.0, 360.0), Insets::default()));
    let mut hud = CombatHud::new();
    hud.update(ms(0), &HudValues::default(), &actions);
    for value in 0..MAX_DAMAGE_NUMBERS as u32 + 3 {
        hud.spawn_damage(value, Vec2::new(100.0, 100.0), DamageKind::Heavy);
    }
    let mut list = UiDrawList::default();
    let stats = hud.draw(&layout, &actions, &mut list);
    assert_eq!(stats.damage_numbers, MAX_DAMAGE_NUMBERS as u32);
    assert!(hud.damage.iter().flatten().all(|number| number.value >= 3), "the first three went");
}

/// The numbers alive, by value.
fn numbers_alive(hud: &CombatHud) -> Vec<u32> {
    let mut alive: Vec<u32> = hud.damage.iter().flatten().map(|number| number.value).collect();
    alive.sort_unstable();
    alive
}

fn spawn(hud: &mut CombatHud, values: impl IntoIterator<Item = u32>) {
    for value in values {
        hud.spawn_damage(value, Vec2::new(100.0, 100.0), DamageKind::Normal);
    }
}

/// Review PLT-004: which slot a number is in says nothing of its age once one has expired and its slot
/// has been taken again.
#[test]
fn the_oldest_number_goes_whatever_slot_it_is_in() {
    let actions = TouchActions::default();
    let values = HudValues::default();
    let expired = ms(960);
    assert!(seconds_since(expired, ms(0)) >= DAMAGE_LIFE && seconds_since(expired, ms(100)) < DAMAGE_LIFE);

    // The first slot's number expires and a new one takes its place. The next past the limit replaces
    // the oldest left, and not the new one.
    let mut hud = CombatHud::new();
    hud.update(ms(0), &values, &actions);
    spawn(&mut hud, [0]);
    hud.update(ms(100), &values, &actions);
    spawn(&mut hud, 1..16);
    hud.update(expired, &values, &actions);
    assert_eq!(numbers_alive(&hud), (1..16).collect::<Vec<_>>());
    spawn(&mut hud, [100]);
    spawn(&mut hud, [101]);
    assert_eq!(numbers_alive(&hud), (2..16).chain([100, 101]).collect::<Vec<_>>());

    // Slots in the middle expire, some of them, and their refills outlive everything older.
    let mut hud = CombatHud::new();
    hud.update(ms(100), &values, &actions);
    spawn(&mut hud, 0..16);
    for number in hud.damage.iter_mut().flatten().filter(|number| (5..8).contains(&number.value)) {
        number.born = ms(0);
    }
    hud.update(expired, &values, &actions);
    assert_eq!(hud.damage.iter().flatten().count(), 13);
    spawn(&mut hud, [100, 101, 102]);
    spawn(&mut hud, [103, 104]);
    let kept: Vec<u32> = (2..5).chain(8..16).chain(100..105).collect();
    assert_eq!(numbers_alive(&hud), kept);

    // Numbers spawned in one frame have one time, and go in the order they came, however far past the
    // limit, round and round the slots.
    let mut hud = CombatHud::new();
    hud.update(ms(0), &values, &actions);
    spawn(&mut hud, 0..50);
    assert_eq!(numbers_alive(&hud), (34..50).collect::<Vec<_>>());

    // Clearing starts over from nothing.
    hud.clear_damage();
    spawn(&mut hud, 0..17);
    assert_eq!(numbers_alive(&hud), (1..17).collect::<Vec<_>>());
}

#[test]
fn clearing_takes_the_numbers_off_and_a_new_one_shows() {
    let actions = TouchActions::default();
    let layout = HudLayout::new(UiMetrics::new(Vec2::new(640.0, 360.0), Insets::default()));
    let mut hud = CombatHud::new();
    hud.update(ms(0), &HudValues::default(), &actions);
    for value in 0..MAX_DAMAGE_NUMBERS as u32 + 3 {
        hud.spawn_damage(value, Vec2::new(100.0, 100.0), DamageKind::Heavy);
    }
    hud.clear_damage();
    let mut list = UiDrawList::default();
    assert_eq!(hud.draw(&layout, &actions, &mut list).damage_numbers, 0);
    hud.spawn_damage(7, Vec2::new(100.0, 100.0), DamageKind::Normal);
    let mut list = UiDrawList::default();
    assert_eq!(hud.draw(&layout, &actions, &mut list).damage_numbers, 1);
}

#[test]
fn the_cooldown_sweep_and_its_seconds_show_until_the_skill_is_ready_then_it_flashes() {
    let layout = HudLayout::new(UiMetrics::new(Vec2::new(640.0, 360.0), Insets::default()));
    let actions = TouchActions::default();
    let mut hud = CombatHud::new();
    let quads = |hud: &mut CombatHud, time: u64, cooldown: f32| {
        let values = HudValues {
            skill: SkillValues { cooldown, seconds: (cooldown > 0.0).then_some(2) },
            ..HudValues::default()
        };
        hud.update(ms(time), &values, &actions);
        let mut list = UiDrawList::default();
        hud.draw(&layout, &actions, &mut list);
        list.quads
    };
    let cooling = quads(&mut hud, 0, 0.25);
    let sweep: Vec<f32> = cooling.iter().map(|quad| quad.sweep).filter(|&sweep| sweep > 0.0).collect();
    assert_eq!(sweep, [0.25], "one wedge, the share still to go");

    let ready = quads(&mut hud, 16, 0.0);
    assert!(ready.iter().all(|quad| quad.sweep == 0.0));
    // The flash is the element's soft ring, apart from the ready skill's own rim in the same color.
    let flash = |quad: &UiQuad| quad.outline_color[..3] == ELEMENT[..3] && quad.softness > 0.0;
    assert!(ready.iter().any(flash), "the flash");
    for swap in [true, false] {
        let mut fresh = CombatHud::new();
        quads(&mut fresh, 0, 0.25);
        quads(&mut fresh, 16, 0.);
        fresh.fighters_came_in([swap, false]);
        assert!(!quads(&mut fresh, 100, if swap { 0. } else { 0.5 }).iter().any(flash));
    }
    let settled = quads(&mut hud, 16 + (READY_FLASH * 1000.0) as u64 + 1, 0.0);
    assert!(!settled.iter().any(flash), "over");
    assert!(settled.iter().any(|quad| quad.outline_color == ELEMENT), "ringed in the element's color, ready");
}

#[test]
fn values_outside_their_ranges_clamp_and_nan_reads_as_zero() {
    let bad = HudValues {
        player: FighterValues { hp: f32::NAN, poise: 7.0, hp_points: None },
        enemy: Some(FighterValues { hp: -1.0, poise: f32::INFINITY, hp_points: None }),
        boss: None,
        skill: SkillValues { cooldown: f32::NAN, seconds: None },
        others: {
            let mut others = OtherFoes::default();
            others.push(f32::NAN);
            others.push(7.0);
            others
        },
        ultimate: Some(UltimateValues { energy: f32::NAN, ready: false }),
        party: Some({
            let mut party =
                PartyValues { swap: SkillValues { cooldown: -2.0, seconds: None }, ..PartyValues::default() };
            party.push(PartyMember { hp: f32::NAN, rest: 4.0, ..PartyMember::default() });
            party
        }),
    };
    let good = sanitized(&bad);
    assert_eq!(good.others.bars(), &[0.0, 1.0]);
    assert_eq!((good.player.hp, good.player.poise), (0.0, 1.0));
    let enemy = good.enemy.unwrap();
    assert_eq!((enemy.hp, enemy.poise), (0.0, 1.0));
    assert_eq!(good.skill.cooldown, 0.0);
    assert_eq!(good.ultimate.map(|ultimate| ultimate.energy), Some(0.0));
    let party = good.party.unwrap();
    assert_eq!((party.members()[0].hp, party.members()[0].rest, party.swap.cooldown), (0.0, 1.0, 0.0));
    let full = sanitized(&HudValues {
        ultimate: Some(UltimateValues { energy: 3.0, ready: true }),
        ..HudValues::default()
    });
    assert_eq!(full.ultimate, Some(UltimateValues { energy: 1.0, ready: true }));
}

#[test]
fn a_design_with_a_field_it_doesnt_know_or_a_number_it_cant_lay_out_is_refused_by_name() {
    let shipped = include_str!("../../default_hud.ron");
    assert_eq!(&HudDesign::from_ron(shipped).expect("reads"), HudDesign::shipped());
    let refused = HudDesign::from_ron(&shipped.replacen("margin:", "marginn:", 1)).expect_err("a typo");
    assert!(refused.to_string().contains("marginn"), "{refused}");
    let refused = HudDesign::from_ron(&shipped.replacen("hp_height:", "hp_hieght:", 1)).expect_err("a typo");
    assert!(refused.to_string().contains("hp_hieght"), "{refused}");
    for (from, to, named) in [
        (
            "attack: (offset: (-10.0, -10.0), half: 36.0",
            "attack: (offset: (-10.0, -10.0), half: 0.0",
            "attack.half",
        ),
        ("rest: (92.0, -84.0)", "rest: (NaN, -84.0)", "stick.rest.0"),
        ("poise_to: 0.86", "poise_to: 1.86", "enemy.poise_to"),
        ("mark_width: 2.0", "mark_width: 0.0", "boss.mark_width"),
        ("poise_top: 8.0", "poise_top: 11.0", "player.poise_top/poise_bottom"),
        ("poise_from: 0.14", "poise_from: 0.95", "enemy.poise_from/poise_to"),
        ("others_top: 13.0", "others_top: 16.0", "enemy.others_top/others_bottom"),
        ("energy: (top: 13.0", "energy: (top: 16.0", "energy.top/bottom"),
        ("from: 0.0, to: 0.62", "from: 0.7, to: 0.62", "energy.from/to"),
    ] {
        let refused = HudDesign::from_ron(&shipped.replacen(from, to, 1)).expect_err(from);
        assert!(refused.to_string().contains(named), "{from}: {refused}");
    }
}

/// A design from before the ultimate (M3 Q3c) has no ultimate's button or energy meter, and lays them out
/// where the shipped one does: what's shipped is what a design with none gets.
#[test]
fn a_design_with_no_ultimate_gets_the_shipped_one() {
    let shipped = include_str!("../../default_hud.ron");
    let design = HudDesign::shipped();
    assert_eq!(design.ultimate, ButtonDesign::shipped_ultimate());
    assert_eq!(design.energy, MeterDesign::shipped_energy());
    let older: String = shipped
        .lines()
        .filter(|line| {
            !line.trim_start().starts_with("ultimate:") && !line.trim_start().starts_with("energy:")
        })
        .map(|line| format!("{line}\n"))
        .collect();
    assert_ne!(older, shipped, "both lines went");
    assert_eq!(&HudDesign::from_ron(&older).expect("reads"), design);
    for (from, to, named) in [
        (
            "ultimate: (offset: (-122.0, -122.0), half: 25.0",
            "ultimate: (offset: (-122.0, -122.0), half: -1.0",
            "ultimate.half",
        ),
        ("energy: (top: 13.0", "energy: (top: inf", "energy.top"),
        ("to: 0.62", "to: 1.62", "energy.to"),
    ] {
        let refused = HudDesign::from_ron(&shipped.replacen(from, to, 1)).expect_err(from);
        assert!(refused.to_string().contains(named), "{from}: {refused}");
    }
}

/// What the HUD draws of an ultimate: nothing without one; a violet meter and a ring swept as far as
/// it's full while it charges; a closed ring nearly white, the ink violet, once it's ready. The meter
/// draws with the bars, and the button only with the controls.
#[test]
fn an_ultimate_draws_its_meter_and_button_only_when_there_is_one() {
    let layout = HudLayout::new(UiMetrics::new(Vec2::new(640.0, 360.0), Insets::default()));
    let with = |ultimate| HudValues { ultimate, ..values() };
    let violet = |quads: &[UiQuad]| quads.iter().filter(|quad| fills(quad, VIOLET)).count();
    let swept = |quads: &[UiQuad]| -> Vec<f32> {
        quads.iter().map(|quad| quad.sweep).filter(|&sweep| sweep > 0.0).collect()
    };
    let outlined =
        |quads: &[UiQuad], color: [u8; 4]| quads.iter().filter(|quad| quad.outline_color == color).count();

    let none = draw(&layout, &with(None)).quads;
    assert_eq!(violet(&none), 0);
    assert_eq!(outlined(&none, VIOLET) + outlined(&none, LIT), 0);

    let charging = draw(&layout, &with(Some(UltimateValues { energy: 0.4, ready: false }))).quads;
    assert_eq!(violet(&charging), 1, "the meter's fill");
    let fill = charging.iter().find(|quad| fills(quad, VIOLET)).unwrap();
    let end = fill.origin[0] + fill.axis_x[0] * fill.clip[1];
    assert!((end - layout.energy.min.x - 0.4 * layout.energy.width()).abs() < 1e-3);
    // The skill's cooldown is the other wedge.
    assert_eq!(swept(&charging), [0.5, 0.4], "the ring, as far as it's full");
    assert_eq!(outlined(&charging, VIOLET), 1, "the ring");
    assert_eq!(outlined(&charging, LIT), 0, "not ready");
    assert!(charging.len() > none.len());
    // Everything else is the same quads with or without it, in the same order.
    let mut rest = charging.iter();
    assert!(none.iter().all(|quad| rest.any(|other| other == quad)), "it only adds");

    let empty = draw(&layout, &with(Some(UltimateValues { energy: 0.0, ready: false }))).quads;
    assert_eq!(violet(&empty), 0, "no fill for an empty meter");
    assert_eq!(swept(&empty), [0.5], "no arc either");

    let list = draw(&layout, &with(Some(UltimateValues { energy: 1.0, ready: true })));
    let ready = &list.quads;
    assert_eq!(swept(ready), [0.5], "the ring is closed");
    let meter = ready.iter().find(|quad| quad.color == LIT).expect("the meter's full and lit");
    let points = bar_field_points(meter, &list);
    assert!((meter.outline * points - 1.2).abs() < 1e-3);
    assert!((meter.softness * points - 0.6).abs() < 1e-3);
    assert!(ready.iter().any(|quad| quad.color == VIOLET_INK), "the button's ink is violet");
    assert!(outlined(ready, LIT) >= 2, "the ring and the button's edge");

    // A pad in use: the meter stays, the button goes.
    let mut hud = CombatHud::new();
    let actions = TouchActions::default();
    hud.show_controls(false);
    hud.update(ms(0), &with(Some(UltimateValues { energy: 0.4, ready: false })), &actions);
    let mut list = UiDrawList::default();
    hud.draw(&layout, &actions, &mut list);
    assert_eq!(violet(&list.quads), 1, "the meter");
    assert_eq!(swept(&list.quads), Vec::<f32>::new(), "no button");
}

/// It flashes as it fills, as the skill does coming off cooldown, and not when it first shows up full.
#[test]
fn an_ultimate_flashes_as_it_becomes_ready_and_its_halo_breathes() {
    let layout = HudLayout::new(UiMetrics::new(Vec2::new(640.0, 360.0), Insets::default()));
    let actions = TouchActions::default();
    let at = |hud: &mut CombatHud, time: u64, energy: f32| {
        let values = HudValues {
            ultimate: Some(UltimateValues { energy, ready: energy >= 1.0 }),
            ..HudValues::default()
        };
        hud.update(ms(time), &values, &actions);
        let mut list = UiDrawList::default();
        hud.draw(&layout, &actions, &mut list);
        list.quads
    };
    // A flash is the one quad outlined in a faded white.
    let flashes = |quads: &[UiQuad]| {
        let flash = |quad: &&UiQuad| {
            quad.outline_color[..3] == LIT[..3] && quad.color == [0; 4] && quad.softness > 0.0
        };
        quads.iter().filter(flash).count()
    };
    let mut hud = CombatHud::new();
    assert_eq!(flashes(&at(&mut hud, 0, 1.0)), 0, "already full: no flash");
    let mut hud = CombatHud::new();
    assert_eq!(flashes(&at(&mut hud, 0, 0.9)), 0);
    assert_eq!(flashes(&at(&mut hud, 16, 1.0)), 1, "it got there");
    assert_eq!(flashes(&at(&mut hud, 16 + (READY_FLASH * 1000.0) as u64 + 1, 1.0)), 0, "over");

    // The halo breathes on the real clock, between its ends.
    let halo = |quads: &[UiQuad]| {
        quads
            .iter()
            .find(|quad| quad.color[..3] == VIOLET[..3] && quad.color[3] < 255)
            .map(|quad| quad.color[3])
    };
    let breaths: Vec<u8> = [0, 350, 700, 1050, 1400]
        .into_iter()
        .map(|time| halo(&at(&mut hud, 5600 + time, 1.0)).expect("a halo"))
        .collect();
    assert_eq!(breaths[0], breaths[4], "one breath");
    assert!(breaths[2] > breaths[1] && breaths[1] > breaths[0], "{breaths:?}");
    assert_eq!(breaths[1], breaths[3], "it falls as it rose");
}

/// A game moves a button by a document, and what's drawn and what takes a touch move with it.
#[test]
fn a_design_moves_what_it_says_and_nothing_else() {
    let metrics = UiMetrics::new(Vec2::new(874.0, 402.0), Insets::default());
    let shipped = HudLayout::new(metrics);
    let mut design = *HudDesign::shipped();
    design.dodge.offset = [-40.0, -140.0];
    design.dodge.hit = 50.0;
    let moved = HudLayout::designed(metrics, &design);
    let was = Vec2::from(HudDesign::shipped().dodge.offset);
    assert_eq!(moved.dodge.center, shipped.dodge.center + Vec2::new(-40.0, -140.0) - was);
    assert_eq!(moved.dodge.hit, 50.0);
    assert_eq!((moved.attack, moved.skill, moved.stick), (shipped.attack, shipped.skill, shipped.stick));
    assert_eq!((moved.player, moved.enemy), (shipped.player, shipped.enemy));
}

/// What a health bar says by colour it says by shape too (M4 A5, m4-plan §3 "Colour"): where its fill
/// ends and the ember of what a hit just took begins is an inked edge, since the enemy's rose and the
/// ember are only Oklab 0.096 apart, and about 0.06 under deuteranopia and tritanopia as Machado et al.
/// (2009) simulate them.
#[test]
fn a_health_bar_s_loss_ends_at_an_inked_edge_not_a_colour_alone() {
    use sapphire_look::color_vision::{APART, Dichromacy, distance, srgb_bytes_to_linear};
    let (rose, ember) = (srgb_bytes_to_linear(ROSE), srgb_bytes_to_linear(EMBER));
    // Why the edge is there: close even to a trichromat, and closer under deuteranopia and tritanopia.
    for dichromacy in [Dichromacy::Deuteranopia, Dichromacy::Tritanopia] {
        let seen = distance(dichromacy.simulate(rose), dichromacy.simulate(ember));
        assert!(seen < APART, "{dichromacy:?}: {seen}");
    }

    let layout = HudLayout::new(UiMetrics::new(Vec2::new(640.0, 360.0), Insets::default()));
    let actions = TouchActions::default();
    let mut hud = CombatHud::new();
    let at = |hud: &mut CombatHud, time: u64, hp: f32| {
        let values = HudValues {
            player: FighterValues { hp: 0.9, ..FighterValues::default() },
            enemy: Some(FighterValues { hp, ..FighterValues::default() }),
            ..HudValues::default()
        };
        hud.update(ms(time), &values, &actions);
        let mut list = UiDrawList::default();
        hud.draw(&layout, &actions, &mut list);
        let edges: Vec<_> =
            list.quads.iter().filter(|quad| quad.color == INK && quad.outline == 0.0).collect();
        let losses = list.quads.iter().filter(|quad| quad.color == EMBER).count();
        (edges.len(), losses)
    };
    let (still, none) = at(&mut hud, 0, 0.8);
    assert_eq!(none, 0);
    let (edges, losses) = at(&mut hud, 16, 0.5);
    assert_eq!((edges - still, losses), (1, 1), "one edge, with the loss it bounds");
    assert_eq!(at(&mut hud, 3000, 0.5), (still, 0), "and none once it caught up");
}

/// A design from before the party (M5 C9) has no swap button or slots, and lays them out where the shipped
/// one does.
#[test]
fn a_design_with_no_party_gets_the_shipped_one() {
    let shipped = include_str!("../../default_hud.ron");
    let design = HudDesign::shipped();
    assert_eq!(design.swap, ButtonDesign::shipped_swap());
    assert_eq!(design.party, PartyDesign::shipped());
    let mut lines = shipped.lines();
    let mut older = String::new();
    // The swap's line, and the party's block to its close.
    while let Some(line) = lines.next() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("swap:") {
            continue;
        }
        if trimmed.starts_with("party:") {
            for inner in lines.by_ref() {
                if inner.trim_start().starts_with("),") {
                    break;
                }
            }
            continue;
        }
        older.push_str(line);
        older.push('\n');
    }
    assert!(!older.contains("swap:") && !older.contains("party:"), "{older}");
    assert_eq!(&HudDesign::from_ron(&older).expect("reads"), design);
    for (from, to, named) in [
        (
            "swap: (offset: (-16.0, -186.0), half: 20.0",
            "swap: (offset: (-16.0, -186.0), half: 0.0",
            "swap.half",
        ),
        ("row_height: 24.0", "row_height: -24.0", "party.row_height"),
        ("row_gap: 4.0", "row_gap: NaN", "party.row_gap"),
    ] {
        let refused = HudDesign::from_ron(&shipped.replacen(from, to, 1)).expect_err(from);
        assert!(refused.to_string().contains(named), "{from}: {refused}");
    }
}

/// Three members: the first on the field, its swap's cooldown a quarter left; the second next, rested; the
/// third resting, two seconds left.
fn party() -> PartyValues {
    let swap = SkillValues { cooldown: 0.25, seconds: Some(1) };
    let mut party = PartyValues { swap, ..PartyValues::default() };
    party.push(PartyMember { hp: 0.8, on_field: true, ..PartyMember::default() });
    party.push(PartyMember { hp: 1.0, next: true, ..PartyMember::default() });
    party.push(PartyMember { hp: 0.5, rest: 0.6, seconds: Some(2), ..PartyMember::default() });
    party
}

/// What the HUD draws of a party (M5 C9): nothing without one, and with one a slot for each member and the
/// swap's button, only adding to what it draws without. The slots draw with the bars, and the button only
/// with the controls.
#[test]
fn a_party_draws_its_slots_and_swap_only_when_there_is_one() {
    let layout = HudLayout::new(UiMetrics::new(Vec2::new(874.0, 402.0), NOTCHED));
    let with = |party| HudValues { party, ..values() };
    let swept = |quads: &[UiQuad]| -> Vec<f32> {
        quads.iter().map(|quad| quad.sweep).filter(|&sweep| sweep > 0.0).collect()
    };
    let none = draw(&layout, &with(None)).quads;
    let some = draw(&layout, &with(Some(party()))).quads;
    let mut rest = some.iter();
    assert!(none.iter().all(|quad| rest.any(|other| other == quad)), "it only adds");
    // The third member's rest with the bars, then the skill's cooldown and the swap's with the controls.
    assert_eq!(swept(&some), [0.6, 0.5, 0.25]);
    let mints = |quads: &[UiQuad]| quads.iter().filter(|quad| fills(quad, MINT)).count();
    assert_eq!(mints(&some) - mints(&none), 3 + 1, "three slots' health and the pointer");
    // Everything it adds is inside its slots or its button.
    let slots = Rect::new(
        layout.party.rows[0].chip - Vec2::splat(layout.party.chip_half * 3.0),
        layout.party.rows[2].digits + Vec2::new(60.0, layout.party.chip_half * 3.0),
    );
    let swap = Rect::around(layout.swap.center, Vec2::splat(layout.swap.half * 1.8));
    for quad in some.iter().filter(|quad| !none.contains(quad)) {
        let middle = quad_corners(quad).into_iter().fold(Vec2::ZERO, |sum, corner| sum + corner) / 4.0;
        assert!(slots.contains(middle) || swap.contains(middle), "{middle} is in neither");
    }

    // A pad in use: the slots stay, the button goes.
    let mut hud = CombatHud::new();
    let actions = TouchActions::default();
    hud.show_controls(false);
    hud.update(ms(0), &with(Some(party())), &actions);
    let mut list = UiDrawList::default();
    hud.draw(&layout, &actions, &mut list);
    assert_eq!(swept(&list.quads), [0.6], "the third's rest, and no skill or swap");
}

/// A fallen member is struck through, a mark of its own shape, and shows no rest; with nobody to bring in
/// and no cooldown, the swap has no wedge and its arrows dim.
#[test]
fn a_fallen_member_is_struck_through_and_nobody_to_bring_in_dims_the_swap() {
    let layout = HudLayout::new(UiMetrics::new(Vec2::new(640.0, 360.0), Insets::default()));
    let mut down = PartyValues::default();
    down.push(PartyMember { hp: 0.4, on_field: true, ..PartyMember::default() });
    down.push(PartyMember { hp: 0.0, down: true, rest: 0.5, seconds: Some(3), ..PartyMember::default() });
    assert!(!down.has_next());
    let quads = draw(&layout, &HudValues { party: Some(down), ..HudValues::default() }).quads;
    let strikes = quads.iter().filter(|quad| quad.color == ROSE).count();
    assert_eq!(strikes, 1, "one strike, and no foe's bar");
    assert!(quads.iter().all(|quad| quad.sweep == 0.0), "no rest drawn for the fallen, no swap's wait");
    let dimmed = faded(WHITE, COOLING_ICON);
    assert_eq!(quads.iter().filter(|quad| quad.color == dimmed).count(), 4, "two stems and two heads");
}

/// A design from before the look was the design's (M6 W26, version 3) draws in the shipped look: what's
/// shipped is what a design with none gets.
#[test]
fn a_version_2_design_reads_with_the_shipped_look() {
    let shipped = include_str!("../../default_hud.ron");
    assert_eq!(HudDesign::shipped().look, HudLook::shipped());
    let (before, rest) = shipped.split_once("        look: (").expect("the shipped look");
    let (_, after) = rest.split_once("\n        ),\n").expect("the look's close");
    let older = format!("{before}{after}").replacen("version: 3,", "version: 2,", 1);
    assert!(!older.contains("look:") && older.contains("version: 2,"), "{older}");
    assert_eq!(&HudDesign::from_ron(&older).expect("reads"), HudDesign::shipped());
}

/// A look with a field it doesn't know, a weight that isn't a size or a share that isn't one is refused by
/// name, as the places are.
#[test]
fn a_look_with_a_field_it_doesnt_know_or_a_weight_it_cant_draw_is_refused_by_name() {
    let shipped = include_str!("../../default_hud.ron");
    let refused = HudDesign::from_ron(&shipped.replacen("element:", "elemnt:", 1)).expect_err("a typo");
    assert!(refused.to_string().contains("elemnt"), "{refused}");
    for (from, to, named) in [
        ("rim_width: 0.75", "rim_width: 0.0", "look.rim_width"),
        ("button_rim_width: 1.25", "button_rim_width: NaN", "look.button_rim_width"),
        ("damage_height: 16.0", "damage_height: -16.0", "look.damage_height"),
        ("heavy_scale: 1.5", "heavy_scale: 0.0", "look.heavy_scale"),
        ("fill_from: 0.62", "fill_from: 1.62", "look.fill_from"),
        ("glyph_outline_width: 1.25", "glyph_outline_width: 0.0", "look.glyph_outline_width"),
    ] {
        let refused = HudDesign::from_ron(&shipped.replacen(from, to, 1)).expect_err(from);
        assert!(refused.to_string().contains(named), "{from}: {refused}");
    }
}

/// The floors the thin look keeps (M6 W26): every number the HUD draws stands 13 points tall or more, above the
/// 12 the text's default is held to on a Deck (`game_ui`'s `tests/text_size.rs`, which measures them drawn), and
/// a cooldown's seconds over its button 20; a heavy hit's is half again a normal one's and no more; every button
/// takes a thumb 68 points across at least and everywhere its smaller disc shows; every glyph's dark outline is
/// a point wide or more; and a bar is never thinner than 2 points, a phone's 6 pixels.
#[test]
fn the_shipped_design_keeps_its_floors() {
    let design = HudDesign::shipped();
    let look = &design.look;
    let numbers = [
        ("the player's health", design.player.bars.digit_height),
        ("the enemy's", design.enemy.bars.digit_height),
        ("a boss's", design.boss.bars.digit_height),
        ("a party's slot", design.party.digit_height),
        ("a damage number", look.damage_height),
    ];
    for (what, height) in numbers {
        assert!(height >= 13.0, "{what}'s digits are {height} points tall");
    }
    assert!(look.countdown_height >= 20.0, "a cooldown's seconds are {} points tall", look.countdown_height);
    assert!(look.glyph_outline_width >= 1.0, "a glyph's outline is {} points wide", look.glyph_outline_width);
    assert_eq!(look.heavy_scale, 1.5, "a heavy hit's number, against a normal one's");
    let buttons = [
        ("attack", design.attack),
        ("dodge", design.dodge),
        ("skill", design.skill),
        ("ultimate", design.ultimate),
        ("swap", design.swap),
    ];
    for (what, button) in buttons {
        assert!(button.hit * 2.0 >= 68.0, "{what} takes a finger {} across", button.hit * 2.0);
        assert!(button.hit >= button.half, "{what} can't be pressed everywhere it shows");
    }
    let bars = [
        ("the player's health", design.player.bars.hp_height),
        ("the enemy's", design.enemy.bars.hp_height),
        ("a boss's", design.boss.bars.hp_height),
        ("the player's poise", design.player.bars.poise_bottom - design.player.bars.poise_top),
        ("the enemy's", design.enemy.bars.poise_bottom - design.enemy.bars.poise_top),
        ("the energy", design.energy.bottom - design.energy.top),
        ("the other foes'", design.enemy.others_bottom - design.enemy.others_top),
        ("a party's slot's health", design.party.bar_height),
    ];
    for (what, height) in bars {
        assert!(height >= 2.0, "{what} is {height} points thick");
    }
}

/// A round button draws in two quads, its disc and its glyph, where the cut one drew three with its shadow, and
/// the stick at rest in two where it drew three (M6 W26): the thin look costs no more quads than the heavy one.
#[test]
fn the_controls_draw_a_disc_and_a_glyph_each() {
    let layout = HudLayout::new(UiMetrics::new(Vec2::new(640.0, 360.0), Insets::default()));
    let values = HudValues { skill: SkillValues::default(), ..values() };
    let mut hud = CombatHud::new();
    let actions = TouchActions::default();
    hud.update(ms(0), &values, &actions);
    let mut shown = UiDrawList::default();
    let with = hud.draw(&layout, &actions, &mut shown).quads;
    hud.show_controls(false);
    let mut hidden = UiDrawList::default();
    let without = hud.draw(&layout, &actions, &mut hidden).quads;
    assert_eq!(with - without, 3 * 2 + 2, "three buttons and the stick at rest");
    let discs = shown.quads.iter().filter(|quad| quad.uv == hud.atlas.sprites.disc.uv).count();
    assert_eq!(discs, 3 + 2, "each button's disc, and the stick's ring and knob");
}
