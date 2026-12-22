//! The storm deck's shadow on the world (M6 V12, the `shadows` module's `clouds`): patches under the deck
//! that drift with it, characters and a frozen body's ice darkening with the ground under them, and nothing at all
//! without a deck or on a tier that casts none. The deck's noise against its CPU twin is the library's
//! `shadows::clouds::tests::the_shaders_deck_shadow_matches_its_twin`.

use glam::Vec2;
use sapphire_render::{
    DeckShadow, PipelineFamily, PipelineInventory, StormDeck, StormSky, WaterInfo, WaterLook, WaterSurface,
};

use super::*;

/// How high the top-down camera hangs: about 2.2 km of ground across the image.
const HEIGHT: f32 = 3_000.0;

/// The shipped storm's deck (`content/weather/presets.weather.ron`) gathering: 650 m up, its belly 0.55 dark,
/// drifting at `drift` metres a second, at 0.5 cover (`CLOSING`), the most that keeps the term's whole strength,
/// where about 5 % of the ground lies open (a settled lid's patches are a quarter as deep, its darkening the
/// weather's key share's).
fn storm(drift: Vec2) -> StormSky {
    StormSky {
        deck: StormDeck { cover: 0.5, base: 650.0, darkness: 0.55, drift: 1.2 },
        drift,
        ..StormSky::default()
    }
}

/// Desktop-High's shadows with cloud shadows where `clouds`.
fn clouded(clouds: bool) -> RenderSettings {
    clouded_reading(clouds, DeckShadow::Hashed)
}

/// Desktop-High's shadows with cloud shadows where `clouds`, their deck read as `deck` says (M6 Y4b).
fn clouded_reading(clouds: bool, deck: DeckShadow) -> RenderSettings {
    let shadows = ShadowSettings { clouds, deck, ..ShadowSettings::default() };
    RenderSettings { shadows: Some(shadows), ..RenderSettings::default() }
}

/// A 3 km ground split at N·L 0.2, under a key light 60° up, seen from [`HEIGHT`] straight down: a cloud's
/// thick core takes it to the shade tone, the deck's thin parts and open sky leave it lit.
fn open_ground(settings: RenderSettings) -> Harness {
    let mut harness = Harness::new(settings);
    harness.add(&ground(), &surface(0.2), Mat4::from_scale(Vec3::new(1_500.0, 1.0, 1_500.0)));
    harness.sun_toward(toward(60.0, 30.0));
    harness.camera = top_down(Vec3::ZERO, HEIGHT);
    harness
}

/// The ground point at the middle of pixel `(x, y)` of [`open_ground`]'s view.
fn ground_at(x: usize, y: usize) -> Vec3 {
    let half = HEIGHT * (FOV * 0.5).tan();
    let across = |pixel: usize| ((pixel as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0) * half;
    Vec3::new(across(x), 0.0, across(y))
}

/// Each pixel's tone: `Some(true)` lit, `Some(false)` shaded, `None` neither (an edge).
fn tones(frame: &Frame) -> Vec<Option<bool>> {
    (0..SIZE as usize * SIZE as usize)
        .map(|index| {
            let rgb = frame.linear(index % SIZE as usize, index / SIZE as usize);
            if is_lit(rgb) { Some(true) } else { is_shaded(rgb).then_some(false) }
        })
        .collect()
}

/// The pixel deepest inside a patch of `tone`: the middle of the largest square all of that tone.
fn deepest(tones: &[Option<bool>], tone: bool) -> (usize, usize, usize) {
    let size = SIZE as usize;
    let mut best = (0, 0, 0);
    for y in 0..size {
        for x in 0..size {
            let mut reach = 0;
            while reach < x.min(y).min(size - 1 - x).min(size - 1 - y)
                && (y - reach - 1..=y + reach + 1).all(|row| {
                    (x - reach - 1..=x + reach + 1).all(|column| tones[row * size + column] == Some(tone))
                })
            {
                reach += 1;
            }
            if tones[y * size + x] == Some(tone) && reach >= best.2 {
                best = (x, y, reach);
            }
        }
    }
    best
}

#[test]
#[ignore = "needs a GPU"]
fn the_storm_decks_shadow_lies_in_patches_and_drifts_with_it() {
    let mut harness = open_ground(clouded(true));
    let calm = harness.render();
    assert!(!calm.stats.shadows.clouds, "no deck, no cloud shadows");
    assert!(tones(&calm).iter().all(|&tone| tone == Some(true)), "open ground under an open sky is lit");
    // The deck drifts 40 m a second along +X: frames half a second apart, from the first frame under it.
    harness.storm = storm(Vec2::new(40.0, 0.0));
    let under = harness.render();
    under.dump("clouds-under");
    assert!(under.stats.shadows.clouds);
    let before = tones(&under);
    let shaded = before.iter().filter(|&&tone| tone == Some(false)).count();
    let lit = before.iter().filter(|&&tone| tone == Some(true)).count();
    let pixels = before.len();
    assert!(shaded > pixels / 10 && lit > pixels / 10, "patches: {shaded} shaded, {lit} lit of {pixels}");
    for _ in 0..20 {
        harness.time += 0.5;
        harness.render();
    }
    let later = harness.render();
    later.dump("clouds-later");
    let after = tones(&later);
    // The patches moved 400 m toward +X: each ground point now shows what the point 400 m back did, but
    // within a pixel of a patch's edge.
    let (mut same, mut compared, mut moved) = (0, 0, 0);
    for y in 0..SIZE as usize {
        for x in 0..SIZE as usize {
            let point = ground_at(x, y);
            let Some(back) = later.pixel_of(point - Vec3::X * 400.0) else { continue };
            let (Some(then), Some(now)) =
                (before[back.1 * SIZE as usize + back.0], after[y * SIZE as usize + x])
            else {
                continue;
            };
            compared += 1;
            same += usize::from(then == now);
            moved += usize::from(before[y * SIZE as usize + x] != Some(now));
        }
    }
    assert!(compared > pixels / 2, "{compared}");
    assert!(same * 100 >= compared * 97, "the patches drifted with the deck: {same} of {compared}");
    assert!(moved * 20 > compared, "and they did move: {moved} of {compared}");
}

#[test]
#[ignore = "needs a GPU"]
fn a_character_darkens_under_a_clouds_shadow_with_the_ground() {
    let mut harness = open_ground(clouded(true));
    harness.storm = storm(Vec2::ZERO);
    let tones = tones(&harness.render());
    // A 2 m box's sun-facing side (N·L about 0.43, split at −0.08), a character, turns to shade where the
    // ground does: under a thick core's least light, not in a gap.
    for (tone, name) in [(false, "core"), (true, "gap")] {
        let (x, y, reach) = deepest(&tones, tone);
        assert!(reach >= 3, "a patch {reach} pixels deep");
        let at = ground_at(x, y);
        let mut close = Harness::new(clouded(true));
        close.storm = storm(Vec2::ZERO);
        close.sun_toward(toward(60.0, 30.0));
        let ground_place =
            Mat4::from_scale_rotation_translation(Vec3::new(50.0, 1.0, 50.0), Quat::IDENTITY, at);
        close.add(&ground(), &surface(0.2), ground_place);
        let place = Mat4::from_scale_rotation_translation(Vec3::new(1.0, 2.0, 1.0), Quat::IDENTITY, at);
        let box_ = close.add(&cuboid(), &surface(-0.08), place);
        close.character(box_, CharacterBody::capsule(at + Vec3::Y * 0.5, at + Vec3::Y * 1.5, 0.5), None);
        close.camera = looking(at + Vec3::new(7.0, 2.5, 1.0), at + Vec3::new(1.0, 0.8, 0.0));
        let frame = close.render();
        frame.dump(&format!("clouds-character-{name}"));
        let face = at + Vec3::new(0.5, 1.0, 0.0);
        if tone {
            assert!(frame.lit_at(face), "{name}: the box is lit in a gap: {:?}", frame.at(face));
        } else {
            assert!(frame.shaded_at(face), "{name}: the box is shaded under a core: {:?}", frame.at(face));
        }
        let beside = at + Vec3::new(2.0, 0.0, -0.5);
        assert_eq!(frame.lit_at(beside), tone, "{name}: the ground beside it alike: {:?}", frame.at(beside));
    }
}

#[test]
#[ignore = "needs a GPU"]
fn without_a_deck_or_on_a_tier_without_them_cloud_shadows_change_nothing() {
    // A box's cascade shadow on the ground under a camera looking straight down, so the receivers' own paths
    // run and no sky shows.
    let frame = |clouds: bool, deck: bool, declared: bool| {
        let mut harness = Harness::new(clouded(clouds));
        if declared {
            harness.renderer.prewarm(&may_storm());
        }
        harness.ground();
        harness.cuboid(Vec3::ZERO, Vec3::ONE);
        harness.sun_toward(toward(50.0, 20.0));
        harness.camera = top_down(Vec3::new(-1.0, 0.0, -0.5), 8.0);
        if deck {
            harness.storm = storm(Vec2::new(3.0, 1.0));
        }
        let frame = harness.render();
        frame.dump(&format!("clouds-{clouds}-deck-{deck}-declared-{declared}"));
        assert!(frame.stats.shadows.cascades_drawn > 0);
        assert_eq!(frame.stats.shadows.clouds, clouds && deck);
        frame.pixels
    };
    let plain = frame(false, false, false);
    assert!(plain.iter().any(|pixel| is_shaded(pixel_linear(*pixel))), "the box casts a shadow");
    // Mobile-Low's receivers compile the term out: a storm over them changes no pixel.
    assert!(frame(false, true, true) == plain, "a tier without cloud shadows ignores the deck");
    // A tier with them draws exactly as without them while the frame has no deck: a load that can't storm
    // builds its receivers without the term, and one that may storm branches past it.
    assert!(frame(true, false, false) == plain, "no deck, the frame as without cloud shadows");
    assert!(frame(true, false, true) == plain, "no deck in a load that may storm, the same");
}

/// What a load that may storm declares (`PipelineInventory::storm_sky`).
fn may_storm() -> PipelineInventory {
    PipelineInventory { storm_sky: true, ..PipelineInventory::default() }
}

/// The receivers cast the deck's shadow from the load that may storm (M6 V12 r4): its declaration builds every
/// receiver built so far again with `CLOUD_SHADOWS` on, and its first deck builds nothing; a load that didn't
/// declare one builds them at its first deck, as first uses, more than a tier without them builds there (the
/// storm sky's alone), into the same patches. They keep it: a second declaration builds nothing.
#[test]
#[ignore = "needs a GPU"]
fn a_load_that_may_storm_builds_its_receivers_casting_the_decks_shadow() {
    for deck in [DeckShadow::Hashed, DeckShadow::Baked, DeckShadow::Table] {
        a_load_that_may_storm_builds_its_receivers_reading_the_deck(deck);
    }
}

/// [`a_load_that_may_storm_builds_its_receivers_casting_the_decks_shadow`] with the deck read as `deck` says (M6
/// Y4b): a tier that reads it baked builds its receivers and its face pass baked from the start.
fn a_load_that_may_storm_builds_its_receivers_reading_the_deck(deck: DeckShadow) {
    let first_deck = |clouds: bool, declared: bool| {
        let mut harness = open_ground(clouded_reading(clouds, deck));
        // Past the first frame, where a build on the frame's thread is a hitch.
        harness.render();
        harness.render();
        let on_frame = harness.renderer.stats().pipelines.frame_thread_builds;
        if declared {
            let built = harness.renderer.prewarm(&may_storm());
            assert!(built > 0, "the declaration builds the receivers and the storm sky");
            assert_eq!(harness.renderer.prewarm(&may_storm()), 0, "and keeps them");
        }
        let before = harness.renderer.stats().pipelines.first_use_builds;
        harness.storm = storm(Vec2::ZERO);
        let frame = harness.render();
        assert_eq!(frame.stats.shadows.clouds, clouds);
        if declared {
            let on_frame = frame.stats.pipelines.frame_thread_builds - on_frame;
            assert_eq!(on_frame, 0, "every receiver, the face pass's too, built off the frame's thread");
        }
        (frame.stats.pipelines.first_use_builds - before, tones(&frame))
    };
    let (declared, patches) = first_deck(true, true);
    assert_eq!(declared, 0, "{deck:?}: a declared deck builds nothing at its first frame");
    let (undeclared, same) = first_deck(true, false);
    let (sky, _) = first_deck(false, false);
    assert!(
        undeclared > sky,
        "{deck:?}: the receivers built at an undeclared deck: {undeclared} against {sky}"
    );
    assert!(same == patches, "{deck:?}: into the same patches");
}

/// The deck read from its window baked about the camera (M6 Y4b) draws the hashed deck's patches: from 1,200 m up,
/// about 870 m of ground across, under a key light 85° up, so the 300 m window (centred where the camera's height
/// meets the deck along the light, about 105 m off the ground under it at this height) lies inside the view and the
/// rest hashes. The two light the ground within a few thousandths of the key light, so no pixel parts by more than
/// two codes. The window bakes whole on its first frame, then nothing while the deck holds still; a tier that hashes
/// bakes nothing.
#[test]
#[ignore = "needs a GPU"]
fn the_baked_deck_draws_the_hashed_decks_patches() {
    let frame = |deck: DeckShadow| {
        let mut harness = Harness::new(clouded_reading(true, deck));
        harness.add(&ground(), &surface(0.2), Mat4::from_scale(Vec3::new(1_500.0, 1.0, 1_500.0)));
        harness.sun_toward(toward(85.0, 30.0));
        harness.camera = top_down(Vec3::new(40.0, 0.0, -25.0), 1_200.0);
        harness.storm = storm(Vec2::ZERO);
        let first = harness.render();
        let baked = if deck == DeckShadow::Baked { 64 * 64 } else { 0 };
        assert_eq!(first.stats.shadows.deck_texels_baked, baked, "{deck:?}");
        let frame = harness.render();
        assert_eq!(frame.stats.shadows.deck_texels_baked, 0, "{deck:?}: a still deck bakes nothing more");
        frame.dump(&format!("clouds-deck-{deck:?}"));
        frame
    };
    let (hashed, baked) = (frame(DeckShadow::Hashed), frame(DeckShadow::Baked));
    for (name, frame) in [("hashed", &hashed), ("baked", &baked)] {
        let tones = tones(frame);
        let shaded = tones.iter().filter(|&&tone| tone == Some(false)).count();
        let lit = tones.iter().filter(|&&tone| tone == Some(true)).count();
        assert!(shaded > tones.len() / 20 && lit > tones.len() / 20, "{name}: {shaded} shaded, {lit} lit");
    }
    let apart =
        |pixel: (&[u8; 4], &[u8; 4])| (0..3).map(|c| pixel.0[c].abs_diff(pixel.1[c])).max().unwrap_or(0);
    let worst = hashed.pixels.iter().zip(&baked.pixels).map(apart).max().unwrap_or(0);
    // On Metal 28 pixels part, along the patch's edge inside the window, each by 1.
    assert!(worst <= 2, "the baked deck parts from the hashed by {worst} codes");
}

/// The deck read from the lattice's table (M6 Y4c) draws the hashed deck's frame byte for byte: the open ground's
/// patches from 3 km up under a key light 60° up on each of three frames of a drifting deck, and a character's box
/// under a thick core close up. On Metal and WARP; lavapipe rounds the two reads a unit in the last place apart
/// here and there (`is_lavapipe`), so there no pixel may part by more than one code, and the test says how many do.
#[test]
#[ignore = "needs a GPU"]
fn the_deck_read_from_its_table_draws_the_hashed_decks_frame_byte_for_byte() {
    let mut lavapipe = false;
    let mut open = |deck: DeckShadow| {
        let mut harness = open_ground(clouded_reading(true, deck));
        lavapipe = is_lavapipe(&harness.gpu);
        harness.storm = storm(Vec2::new(40.0, 10.0));
        (0..3)
            .map(|_| {
                harness.time += 0.5;
                let frame = harness.render();
                assert!(frame.stats.shadows.clouds, "{deck:?}");
                frame
            })
            .collect::<Vec<_>>()
    };
    let (hashed, table) = (open(DeckShadow::Hashed), open(DeckShadow::Table));
    hashed[0].dump("clouds-table-hashed");
    table[0].dump("clouds-table");
    let tones = tones(&hashed[0]);
    let shaded = tones.iter().filter(|&&tone| tone == Some(false)).count();
    assert!(shaded > tones.len() / 10, "patches under the deck: {shaded}");
    let alike = |what: &str, hashed: &[[u8; 4]], table: &[[u8; 4]]| {
        if !lavapipe {
            assert!(hashed == table, "{what}");
            return;
        }
        let (count, worst) = parted(hashed, table);
        // Straight to stderr, which the test harness doesn't capture: CI's lavapipe job shows a passing frame too.
        let report = format!("{what}: {count} pixels part on lavapipe, by up to {worst} codes\n");
        std::io::Write::write_all(&mut std::io::stderr(), report.as_bytes()).expect("stderr");
        assert!(worst <= 1, "{what}: {count} pixels part by up to {worst} codes");
    };
    for (index, (hashed, table)) in hashed.iter().zip(&table).enumerate() {
        alike(&format!("the ground's frame {index}"), &hashed.pixels, &table.pixels);
    }
    let (x, y, reach) = deepest(&tones, false);
    assert!(reach >= 3, "a core {reach} pixels deep");
    let at = ground_at(x, y);
    let close = |deck: DeckShadow| {
        let mut close = Harness::new(clouded_reading(true, deck));
        close.storm = storm(Vec2::new(40.0, 10.0));
        close.time = 1.5;
        close.sun_toward(toward(60.0, 30.0));
        let ground_place =
            Mat4::from_scale_rotation_translation(Vec3::new(50.0, 1.0, 50.0), Quat::IDENTITY, at);
        close.add(&ground(), &surface(0.2), ground_place);
        let place = Mat4::from_scale_rotation_translation(Vec3::new(1.0, 2.0, 1.0), Quat::IDENTITY, at);
        let box_ = close.add(&cuboid(), &surface(-0.08), place);
        close.character(box_, CharacterBody::capsule(at + Vec3::Y * 0.5, at + Vec3::Y * 1.5, 0.5), None);
        close.camera = looking(at + Vec3::new(7.0, 2.5, 1.0), at + Vec3::new(1.0, 0.8, 0.0));
        close.render().pixels
    };
    alike("the character under a core", &close(DeckShadow::Hashed), &close(DeckShadow::Table));
}

/// A pixel's linear colour.
fn pixel_linear(pixel: [u8; 4]) -> [f32; 3] {
    [0, 1, 2].map(|c| srgb_to_linear(pixel[c]))
}

/// A frozen body's ice, 8 m square about `at` on the ground's plane: a square of two triangles over a deep info
/// texture, a texel a metre.
struct Ice {
    vertices: Vec<[f32; 5]>,
    texels: Vec<sapphire_render::water::InfoTexel>,
    at: Vec3,
}

impl Ice {
    const HALF: f32 = 4.0;

    fn new(at: Vec3) -> Self {
        let corner = |u: f32, v: f32| {
            let (x, z) = (at.x + (u * 2.0 - 1.0) * Self::HALF, at.z + (v * 2.0 - 1.0) * Self::HALF);
            [x, at.y, z, u, v]
        };
        let vertices = vec![corner(0.0, 0.0), corner(1.0, 0.0), corner(1.0, 1.0), corner(0.0, 1.0)];
        let side = (2.0 * Self::HALF) as usize;
        let texel = sapphire_zone::water::drawn::texel(4.0, 18.0, [0.0; 2]);
        Self { vertices, texels: vec![texel; side * side], at }
    }

    fn surface(&self) -> WaterSurface<'_> {
        let half = Vec3::new(Self::HALF, 0.0, Self::HALF);
        let side = (2.0 * Self::HALF) as u32;
        WaterSurface {
            vertices: &self.vertices,
            indices: &[0, 3, 2, 0, 2, 1],
            bounds: (self.at - half, self.at + half),
            info: WaterInfo {
                origin: [self.at.x - Self::HALF, self.at.z - Self::HALF],
                texel: 1.0,
                width: side,
                height: side,
                texels: &self.texels,
                flow_scale: 0.0,
            },
        }
    }
}

/// The ice's pipelines built on first use so far (`PipelineFamily::Ice`).
fn ice_builds(harness: &Harness) -> usize {
    let report = harness.renderer.first_use_report();
    report.builds.iter().filter(|build| build.family == PipelineFamily::Ice).count()
}

/// A frozen body takes the deck's shadow as every other receiver does (M6 V12 with V6's ice): its pipelines cast it
/// from a load that may storm and declares ice, building none at its first deck, and ice built before the first
/// deck of a load that declared none is built again then, as a first use. Either way the ice under a thick core
/// reads darker than the same ice under the same deck on a tier without cloud shadows (the deck's reflection in the
/// ice alike in both, so only the shadow's term tells them apart).
#[test]
#[ignore = "needs a GPU"]
fn the_ice_takes_the_decks_shadow() {
    let mut ground = open_ground(clouded(true));
    ground.storm = storm(Vec2::ZERO);
    let (x, y, reach) = deepest(&tones(&ground.render()), false);
    assert!(reach >= 3, "a core {reach} pixels deep");
    let core = ground_at(x, y);
    let ice_light = |clouds: bool, declared: bool| {
        let mut harness = Harness::new(clouded(clouds));
        harness.sun_toward(toward(60.0, 30.0));
        harness.camera = top_down(core, 6.0);
        if declared {
            let inventory = PipelineInventory { ice: true, ..may_storm() };
            assert!(harness.renderer.prewarm(&inventory) > 0);
        }
        let ice = Ice::new(core);
        let look = WaterLook { shown: true, frozen: true, ..WaterLook::default() };
        harness.renderer.upload_water(ice.surface(), look).expect("a frozen body");
        // The ice drawn before any deck, then the deck's first frame.
        harness.render();
        let before = ice_builds(&harness);
        harness.storm = storm(Vec2::ZERO);
        harness.render();
        let built = ice_builds(&harness) - before;
        if declared {
            assert_eq!(ice_builds(&harness), 0, "a declared deck and ice build no ice on the frame");
        } else if clouds {
            assert!(built > 0, "the first deck builds the ice again, casting its shadow");
        } else {
            assert_eq!(built, 0, "a tier without cloud shadows builds no ice at a deck");
        }
        let frame = harness.render();
        assert_eq!(frame.stats.shadows.clouds, clouds);
        assert_eq!(frame.stats.ice_surfaces.draws, 1, "the ice drawn");
        frame.dump(&format!("clouds-ice-{clouds}-{declared}"));
        // The middle of the view, all ice: its mean light, linear.
        let middle = SIZE as usize / 2;
        let block = middle - 16..middle + 16;
        let light: f32 = block
            .clone()
            .flat_map(|y| block.clone().map(move |x| (x, y)))
            .map(|(x, y)| frame.linear(x, y).iter().sum::<f32>())
            .sum();
        light / (32.0 * 32.0 * 3.0)
    };
    let unshadowed = ice_light(false, false);
    for declared in [true, false] {
        let shadowed = ice_light(true, declared);
        assert!(
            shadowed < unshadowed * 0.8,
            "declared {declared}: the ice under a core takes its shadow: {shadowed} against {unshadowed}"
        );
    }
}
