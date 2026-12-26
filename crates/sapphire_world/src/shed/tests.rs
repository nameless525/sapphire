//! Shedding from chunks laid by hand, into the world's effects of the shipped library: no zone, no GPU.

use sapphire_look::VfxFrame;
use sapphire_look::wind::{Wind, WindState};
use sapphire_vfx::EffectLibrary;

use super::*;
use crate::effects::world_budget;

const TICK: f32 = 1.0 / 60.0;
/// Where the eye stands: the origin, at a person's height.
const EYE: Vec3 = Vec3::new(0.0, 1.7, 0.0);

/// A tree's crown from 3 to 6 m up, 3 m across, on a trunk from its root.
const CANOPY: [Vec3; 2] = [Vec3::new(-1.5, 3.0, -1.5), Vec3::new(1.5, 6.0, 1.5)];
const WHOLE: [Vec3; 2] = [Vec3::new(-1.5, 0.0, -1.5), Vec3::new(1.5, 6.0, 1.5)];

/// Kind 0 sheds `falling_leaf` at `per_second`, `burst` at a blow; kind 1, a tree too, sheds nothing.
fn kinds(per_second: f32, burst: u32) -> Vec<ShedKind> {
    let shed = Shed { effect: "falling_leaf".to_owned(), per_second, burst, color: None };
    vec![
        ShedKind { shed: Some(shed), canopy: CANOPY, whole: WHOLE },
        ShedKind { shed: None, canopy: CANOPY, whole: WHOLE },
    ]
}

/// One chunk a tree, each `(kind, x, z)` standing on level ground: each in a square of its own.
fn grove(trees: &[(u32, f32, f32)]) -> (Vec<CellChunk>, Vec<ScatterInstance>) {
    let chunks: Vec<(u32, Vec<[f32; 2]>)> = trees.iter().map(|&(kind, x, z)| (kind, vec![[x, z]])).collect();
    stands(&chunks)
}

/// Chunks of `(kind, trees)`, each tree `[x, z]` on level ground.
fn stands(stands: &[(u32, Vec<[f32; 2]>)]) -> (Vec<CellChunk>, Vec<ScatterInstance>) {
    let mut plants = Vec::new();
    let mut chunks = Vec::new();
    for (kind, trees) in stands {
        let start = plants.len();
        plants.extend(trees.iter().map(|&[x, z]| ScatterInstance::new([x, 0.0, z], 0, 128, 0, 0)));
        let (low, high) = trees.iter().fold(([f32::MAX; 2], [f32::MIN; 2]), |(low, high), &[x, z]| {
            ([low[0].min(x), low[1].min(z)], [high[0].max(x), high[1].max(z)])
        });
        chunks.push(CellChunk {
            kind: *kind,
            roots_min: [low[0], 0.0, low[1]],
            roots_max: [high[0], 0.0, high[1]],
            plants: start..plants.len(),
            far: false,
        });
    }
    (chunks, plants)
}

/// Which of `trees` each leaf falling fell from: the one whose root is nearest where it was loosed, across the ground.
fn fallen_from(shedding: &Shedding, trees: &[(u32, f32, f32)]) -> Vec<usize> {
    shedding
        .fallen()
        .map(|(at, _)| {
            let across = |&(_, x, z): &(u32, f32, f32)| (x - at.x).powi(2) + (z - at.z).powi(2);
            (0..trees.len()).min_by(|&a, &b| across(&trees[a]).total_cmp(&across(&trees[b]))).expect("trees")
        })
        .collect()
}

fn world(tier: TierId) -> WorldEffects {
    WorldEffects::new(EffectLibrary::default_effects(), world_budget(tier))
}

/// `trees` laid in a world of `tier`'s, seen from [`EYE`].
fn laid(tier: TierId, kinds: &[ShedKind], trees: &[(u32, f32, f32)]) -> (Shedding, WorldEffects) {
    let effects = world(tier);
    let (chunks, plants) = grove(trees);
    let mut shedding = Shedding::new(leaf_budget(tier));
    shedding.lay(kinds, chunks.iter().map(|chunk| (chunk, &plants[..])), &effects);
    shedding.set_eye(Some(EYE));
    (shedding, effects)
}

/// `ticks` steps of the world from `from`, shedding in `wind`.
fn run(shedding: &mut Shedding, effects: &mut WorldEffects, wind: &ResolvedWind, from: u64, ticks: u64) {
    for tick in from..from + ticks {
        shedding.step(effects, wind, tick, TICK);
        effects.step(TICK);
    }
}

fn calm() -> ResolvedWind {
    ResolvedWind::CALM
}

/// The field of the global wind `wind` alone at `seconds`.
fn blowing(wind: &Wind, seconds: f64) -> ResolvedWind {
    ResolvedWind { state: WindState::new(wind, seconds), ..ResolvedWind::CALM }
}

/// Chunks whose canopies are past 30 m from the eye shed nothing, nor does a kind that doesn't shed or a shedding
/// with no eye; one within sheds.
#[test]
fn chunks_past_thirty_metres_shed_nothing() {
    // The near tree's crown is 8.5 m off; the far one's 31.5 m, past the reach; the quiet one's 3.5 m.
    let trees = [(0, 10.0, 0.0), (0, 0.0, 33.0), (1, 5.0, -16.5)];
    let (mut shedding, mut effects) = laid(TierId::DesktopHigh, &kinds(4.0, 0), &trees);
    run(&mut shedding, &mut effects, &calm(), 0, 120);
    let from = fallen_from(&shedding, &trees);
    assert!(from.len() > 2, "the near tree sheds: {:?}", shedding.stats());
    assert!(from.iter().all(|&chunk| chunk == 0), "only the near tree: {from:?}");
    assert_eq!(shedding.stats().chunks, 1, "one chunk sheds");
    let (mut blind, mut effects) = laid(TierId::DesktopHigh, &kinds(4.0, 0), &trees);
    blind.set_eye(None);
    run(&mut blind, &mut effects, &calm(), 0, 120);
    assert_eq!(blind.stats().shed, 0, "nothing sheds with no eye");
}

/// The tier's cap holds however fast chunks shed, and when a step owes more than it, the nearest chunk takes it.
#[test]
fn the_tiers_cap_holds_nearest_first() {
    for tier in [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh, TierId::MobileLow] {
        let trees = [(0, 20.0, 0.0), (0, 4.0, 0.0), (0, -12.0, 0.0)];
        let (mut shedding, mut effects) = laid(tier, &kinds(16.0, 0), &trees);
        // Four seconds in one step owe each chunk 64, past every tier's cap: the nearest (the second laid) takes
        // them all.
        shedding.step(&mut effects, &calm(), 0, 4.0);
        let cap = leaf_cap(tier);
        assert_eq!(shedding.stats().leaves, cap, "{tier:?}");
        assert!(fallen_from(&shedding, &trees).iter().all(|&tree| tree == 1), "{tier:?}: the nearest first");
        for tick in 1..600 {
            effects.step(TICK);
            shedding.step(&mut effects, &calm(), tick, TICK);
            assert!(shedding.stats().leaves <= cap, "{tier:?} at {tick}: {:?}", shedding.stats());
        }
        assert!(shedding.stats().dropped == 0, "the world had room: {:?}", shedding.stats());
    }
}

/// A gust swells a chunk's rate, and a lull slackens it: over a minute in the same air, a gust's front over the
/// chunk sheds more than an even wind, and an even wind more than a lull.
#[test]
fn a_gust_raises_the_rate() {
    let trees = [(0, 10.0, 0.0)];
    let middle = Vec3::new(10.0, 4.5, 0.0);
    let gusty = Wind { direction: Vec3::X, strength: 1.0, gustiness: 0.8 };
    let at = |seconds: f64| blowing(&gusty, seconds);
    let gust_at = |wind: &ResolvedWind| wind.state.gust(middle);
    let times = (0..2048).map(|step| f64::from(step) * 0.5);
    let gust = times.clone().map(at).max_by(|a, b| gust_at(a).total_cmp(&gust_at(b))).expect("times");
    let lull = times.map(at).min_by(|a, b| gust_at(a).total_cmp(&gust_at(b))).expect("times");
    assert!(gust_at(&gust) > 1.7 && gust_at(&lull) < 0.3, "{} {}", gust_at(&gust), gust_at(&lull));
    let shed = |wind: &ResolvedWind| {
        let (mut shedding, mut effects) = laid(TierId::DesktopHigh, &kinds(0.5, 0), &trees);
        run(&mut shedding, &mut effects, wind, 0, 3600);
        shedding.stats().shed
    };
    let (strong, even, slack) = (shed(&gust), shed(&calm()), shed(&lull));
    assert!(strong > even && even > slack, "gust {strong}, even {even}, lull {slack}");
    assert!((15..=45).contains(&even), "about half a leaf a second for a minute: {even}");
}

/// A blow landing in a shedding tree, its trunk or its crown, bursts its kind's leaves loose at the next step; one
/// beside it, one in a tree that doesn't shed and one in a tree past the reach burst nothing.
#[test]
fn a_hit_in_a_canopy_bursts_and_one_outside_doesnt() {
    let trees = [(0, 4.0, 0.0), (1, -6.0, 0.0), (0, 0.0, 40.0)];
    let (mut shedding, mut effects) = laid(TierId::DesktopHigh, &kinds(1e-4, 6), &trees);
    let wind = calm();
    for (tick, (blow, bursts)) in [
        (Vec3::new(9.0, 1.0, 0.0), 0),
        (Vec3::new(-6.0, 1.0, 0.0), 0),
        (Vec3::new(0.0, 1.0, 40.0), 0),
        (Vec3::new(4.4, 1.2, 0.3), 6),
        (Vec3::new(3.0, 5.0, -1.0), 6),
    ]
    .into_iter()
    .enumerate()
    {
        let before = shedding.stats().leaves;
        shedding.blow(blow);
        shedding.step(&mut effects, &wind, tick as u64, TICK);
        let stats = shedding.stats();
        assert_eq!(stats.leaves - before, bursts, "a blow at {blow}: {stats:?}");
    }
    assert_eq!(shedding.stats().bursts, 2);
    assert!(fallen_from(&shedding, &trees).iter().all(|&tree| tree == 0));
}

/// Two trees in one chunk: a blow in one bursts that tree's crown, and a blow in the gap between them, inside the
/// chunk's box round both, bursts nothing.
#[test]
fn a_hit_bursts_the_tree_it_lands_in_not_its_chunk() {
    let (chunks, plants) = stands(&[(0, vec![[2.0, 0.0], [8.0, 0.0]])]);
    let effects = world(TierId::DesktopHigh);
    let mut shedding = Shedding::new(leaf_budget(TierId::DesktopHigh));
    shedding.lay(&kinds(1e-4, 6), chunks.iter().map(|chunk| (chunk, &plants[..])), &effects);
    shedding.set_eye(Some(EYE));
    let mut effects = effects;
    shedding.blow(Vec3::new(5.0, 1.2, 0.0));
    shedding.step(&mut effects, &calm(), 0, TICK);
    assert_eq!((shedding.stats().leaves, shedding.stats().bursts), (0, 0), "the gap bursts nothing");
    shedding.blow(Vec3::new(8.4, 1.2, 0.3));
    shedding.step(&mut effects, &calm(), 1, TICK);
    assert_eq!(shedding.stats().leaves, 6, "{:?}", shedding.stats());
    let trees = [(0, 2.0, 0.0), (0, 8.0, 0.0)];
    assert!(fallen_from(&shedding, &trees).iter().all(|&tree| tree == 1), "from the tree it hit");
}

/// With the rate running as the forest's walk sees it, every tier keeps its leaves near half its cap over three
/// minutes, the rate falling with the cap, and a blow when they are at that half sheds its whole burst, Mobile-Low's
/// too, whose cap of 12 makes room for it by ending its oldest leaves.
#[test]
fn a_burst_sheds_whole_with_the_rate_running() {
    for tier in [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh, TierId::MobileLow] {
        // Two chunks at the forest's 1.5 a second keep about 20 of Desktop-High's 48 falling, as its walk does.
        let trees = [(0, 4.0, 0.0), (0, -8.0, 4.0)];
        let (mut shedding, mut effects) = laid(tier, &kinds(1.5, 8), &trees);
        // Three minutes, so the median's spread sits well inside the bounds on the phones.
        let mut counts = Vec::with_capacity(10_800);
        for tick in 0..10_800 {
            shedding.step(&mut effects, &calm(), tick, TICK);
            effects.step(TICK);
            counts.push(shedding.stats().leaves);
        }
        counts.sort_unstable();
        let (cap, p50) = (leaf_cap(tier), counts[counts.len() / 2]);
        assert!((cap / 4..=cap / 2).contains(&p50), "{tier:?}: p50 {p50} of {cap}");
        // On until the leaves falling are at their median, then a blow in the first tree.
        let mut tick = 10_800;
        while shedding.stats().leaves > p50 && tick < 12_000 {
            run(&mut shedding, &mut effects, &calm(), tick, 1);
            tick += 1;
        }
        let (before, shed) = (shedding.stats().leaves, shedding.stats().shed);
        shedding.blow(Vec3::new(4.2, 1.0, 0.1));
        shedding.step(&mut effects, &calm(), tick, 0.0);
        // What the blow shed: a step of no time sheds nothing at the rate.
        let burst = shedding.stats().shed - shed;
        assert_eq!(burst, 8, "{tier:?}: {burst} of 8 over {before} {:?}", shedding.stats());
    }
}

/// A blow at a full cap still sheds its whole burst: the oldest leaves falling end to make room, counted as let go.
#[test]
fn a_blow_at_a_full_cap_still_bursts() {
    // Mobile-Low's cap of 12 filled by two bursts of 6, then a third.
    let (mut shedding, mut effects) = laid(TierId::MobileLow, &kinds(1e-4, 6), &[(0, 4.0, 0.0)]);
    for tick in 0..2 {
        shedding.blow(Vec3::new(4.2, 1.0, 0.1));
        run(&mut shedding, &mut effects, &calm(), tick, 1);
    }
    assert_eq!(shedding.stats().leaves, leaf_cap(TierId::MobileLow), "{:?}", shedding.stats());
    let first: Vec<_> = shedding.leaves.iter().map(|leaf| leaf.handle).collect();
    shedding.blow(Vec3::new(4.2, 1.0, 0.1));
    run(&mut shedding, &mut effects, &calm(), 2, 1);
    let stats = shedding.stats();
    assert_eq!((stats.leaves, stats.shed, stats.bursts, stats.left), (12, 18, 3, 6), "{stats:?}");
    // The six that fell first ended; the six after them fall on.
    assert!(first[..6].iter().all(|&handle| !effects.is_playing(handle)));
    assert!(first[6..].iter().all(|&handle| effects.is_playing(handle)));
}

/// A leaf shed at the reach's edge isn't let go as the eye steps back a little: only past [`LET_GO_REACH`].
#[test]
fn a_leaf_at_the_reachs_edge_falls_on_a_step_back() {
    // The tree's crown is 28.5 m off, inside the reach; then 33.5 m, inside the 35 m a leaf is let go past; then
    // 38.5 m, past it.
    let (mut shedding, mut effects) = laid(TierId::DesktopHigh, &kinds(1e-4, 6), &[(0, 30.0, 0.0)]);
    shedding.blow(Vec3::new(30.0, 1.0, 0.0));
    run(&mut shedding, &mut effects, &calm(), 0, 2);
    assert_eq!(shedding.stats().leaves, 6);
    shedding.set_eye(Some(Vec3::new(-5.0, 1.7, 0.0)));
    run(&mut shedding, &mut effects, &calm(), 2, 2);
    assert_eq!((shedding.stats().leaves, shedding.stats().left), (6, 0), "{:?}", shedding.stats());
    shedding.set_eye(Some(Vec3::new(-10.0, 1.7, 0.0)));
    run(&mut shedding, &mut effects, &calm(), 4, 2);
    assert_eq!((shedding.stats().leaves, shedding.stats().left), (0, 6), "{:?}", shedding.stats());
}

/// A leaf whose chunk leaves the reach is let go at once, its slot freed: the eye walking away from a tree leaves
/// none of its leaves falling, long before they'd have landed.
#[test]
fn leaves_are_let_go_as_their_chunk_leaves_the_reach() {
    let (mut shedding, mut effects) = laid(TierId::DesktopHigh, &kinds(1e-4, 6), &[(0, 4.0, 0.0)]);
    shedding.blow(Vec3::new(4.0, 1.0, 0.0));
    run(&mut shedding, &mut effects, &calm(), 0, 2);
    assert_eq!(shedding.stats().leaves, 6);
    let drawn = |effects: &mut WorldEffects| {
        let mut frame = VfxFrame::default();
        effects.append_frame(&mut frame, 1.0);
        (frame.effects.len(), frame.mesh_particles.len())
    };
    assert_eq!(drawn(&mut effects), (6, 18), "three leaves a play");
    shedding.set_eye(Some(Vec3::new(60.0, 1.7, 0.0)));
    run(&mut shedding, &mut effects, &calm(), 2, 2);
    assert_eq!((shedding.stats().leaves, shedding.stats().left), (0, 6), "{:?}", shedding.stats());
    assert_eq!(drawn(&mut effects), (0, 0), "their slots are free");
}

/// The world's other effects take no wind from a shedding: only the leaves are carried by the air.
#[test]
fn only_the_leaves_take_the_wind() {
    let gale = blowing(&Wind { direction: Vec3::X, strength: 12.0, gustiness: 0.0 }, 0.0);
    // Where each of a leaf's and a mist's particles lie after two seconds, in the gale and in calm air.
    let drawn = |wind: &ResolvedWind| {
        let (mut shedding, mut effects) = laid(TierId::DesktopHigh, &kinds(1e-4, 1), &[(0, 4.0, 0.0)]);
        let mist = effects.find("fall_mist").expect("the shipped mist");
        effects.spawn(mist, Placement::at(Vec3::new(-6.0, 1.0, 0.0))).expect("room");
        shedding.blow(Vec3::new(4.0, 1.0, 0.0));
        run(&mut shedding, &mut effects, wind, 0, 120);
        let mut frame = VfxFrame::default();
        effects.append_frame(&mut frame, 1.0);
        // The leaves are mesh particles (M6 N16), the mist's haze, droplets and far haze (M6 H8b) stateless
        // instances, whose wind is in each, so the mist's whole draw is compared.
        let leaves: Vec<Vec3> = frame.mesh_particles.iter().map(|leaf| leaf.position).collect();
        (leaves, frame.stateless.clone())
    };
    let ((blown, misted), (still, calm_mist)) = (drawn(&gale), drawn(&calm()));
    assert!(!misted.is_empty() && misted == calm_mist, "the mist takes no wind");
    let mean_x = |points: &[Vec3]| points.iter().map(|at| at.x).sum::<f32>() / points.len().max(1) as f32;
    assert!(!blown.is_empty() && mean_x(&blown) > mean_x(&still) + 1.0, "the leaf is carried");
}

/// Seen looking one way, the chunk before the eye takes the cap before one as near behind it; looking the other
/// way, the other one does.
#[test]
fn the_chunk_before_the_eye_goes_first() {
    for (forward, first) in [(Vec3::X, 1), (Vec3::NEG_X, 0)] {
        let trees = [(0, -6.0, 0.0), (0, 6.0, 0.0)];
        let (mut shedding, mut effects) = laid(TierId::MobileLow, &kinds(16.0, 0), &trees);
        shedding.set_view(Some(EYE), forward);
        shedding.step(&mut effects, &calm(), 0, 4.0);
        assert!(fallen_from(&shedding, &trees).iter().all(|&tree| tree == first), "looking along {forward}");
    }
}

/// What falls is the same every run: the same chunks at the same ticks shed the same leaves, at the same places in
/// the same order, whatever order the chunks were laid in and however long the shedding has run, and they draw
/// where they drew.
#[test]
fn the_same_ticks_shed_the_same_leaves() {
    let trees = [(0, 4.0, 0.0), (0, -12.0, 3.0), (0, 2.0, 20.0)];
    let leaves = |trees: &[(u32, f32, f32)], from: u64, ticks: u64| {
        let (mut shedding, mut effects) = laid(TierId::DesktopHigh, &kinds(1.2, 0), trees);
        run(&mut shedding, &mut effects, &calm(), from, ticks);
        let mut frame = VfxFrame::default();
        effects.append_frame(&mut frame, 1.0);
        let drawn: Vec<Vec3> = frame.sprites.iter().map(|sprite| sprite.position).collect();
        (shedding.stats(), shedding.fallen().collect::<Vec<_>>(), drawn)
    };
    let first = leaves(&trees, 1000, 600);
    assert!(first.1.len() > 10 && first.0.leaves < leaf_cap(TierId::DesktopHigh), "{:?}", first.0);
    assert_eq!(first, leaves(&trees, 1000, 600), "run again");
    let backward: Vec<_> = trees.iter().rev().copied().collect();
    assert_eq!(first.1, leaves(&backward, 1000, 600).1, "laid in the other order");
    // A shedding begun at tick 1540 sheds in its first second what one running since 1000 shed in its last.
    let fresh = leaves(&trees, 1540, 60).1;
    let late: Vec<_> = first.1.iter().copied().filter(|&(_, tick)| tick >= 1540).collect();
    assert!(!fresh.is_empty() && fresh == late, "fresh {fresh:?} against {late:?}");
}

/// A kind whose effect the world's library hasn't sheds nothing.
#[test]
fn a_kind_whose_effect_isnt_in_the_library_sheds_nothing() {
    let mut kinds = kinds(16.0, 6);
    kinds[0].shed.as_mut().expect("sheds").effect = "no_such_leaf".to_owned();
    let (mut shedding, mut effects) = laid(TierId::DesktopHigh, &kinds, &[(0, 4.0, 0.0)]);
    shedding.blow(Vec3::new(4.0, 1.0, 0.0));
    run(&mut shedding, &mut effects, &calm(), 0, 60);
    assert_eq!((shedding.stats().shed, shedding.stats().chunks), (0, 0));
}

/// A leaf ends with its fall, and gives its place under the cap back: a burst's leaves are gone twenty seconds on.
#[test]
fn leaves_end_with_their_lives() {
    let (mut shedding, mut effects) = laid(TierId::DesktopHigh, &kinds(1e-4, 6), &[(0, 4.0, 0.0)]);
    shedding.blow(Vec3::new(4.0, 1.0, 0.0));
    run(&mut shedding, &mut effects, &calm(), 0, 1);
    assert_eq!(shedding.stats().leaves, 6);
    run(&mut shedding, &mut effects, &calm(), 1, 1200);
    assert_eq!(shedding.stats().leaves, 0, "{:?}", shedding.stats());
}

/// M6 N16: at a tier's cap of plays, each the tier's leaves, with the library's placed mesh effects playing beside
/// them, no play of leaves is refused its mesh particles and no tier draws past its own: at most 144, 96, 72 and 12
/// leaves. Mobile-Low's one leaf a play is each of the effect's three hues by turns.
#[test]
fn a_tiers_leaves_draw_whole_within_its_mesh_particles() {
    for (tier, leaves) in [
        (TierId::DesktopHigh, 144),
        (TierId::DesktopLow, 96),
        (TierId::MobileHigh, 72),
        (TierId::MobileLow, 12),
    ] {
        let (mut shedding, mut effects) = laid(tier, &kinds(16.0, 0), &[(0, 4.0, 0.0)]);
        // What a zone might place: the one preset of the world's made of mesh particles that fits beside every
        // tier's leaves.
        let placed = effects.find("dust_devil").expect("shipped");
        effects.spawn(placed, Placement::at(Vec3::new(-6.0, 0.0, 0.0))).expect("room");
        let mut frame = VfxFrame::default();
        let mut most = 0;
        let mut hues = std::collections::BTreeSet::new();
        for tick in 0..900 {
            shedding.step(&mut effects, &calm(), tick, TICK);
            effects.step(TICK);
            frame.clear();
            effects.append_frame(&mut frame, 1.0);
            let stats = effects.stats().vfx;
            assert_eq!(stats.dropped_mesh_particles, 0, "{tier:?} at {tick}: {stats:?}");
            assert!(stats.mesh_particles <= world_budget(tier).max_mesh_particles, "{tier:?}: {stats:?}");
            let falling = frame.mesh_particles.iter().filter(|leaf| leaf.position.x > 0.0);
            most = most.max(falling.clone().count() as u32);
            // The three hues are told apart by how much green they have to their red.
            hues.extend(falling.map(|leaf| (leaf.color.y / leaf.color.x * 8.0) as u32));
        }
        assert_eq!(shedding.stats().dropped, 0, "{tier:?}: the world had room");
        assert!(most <= leaves && most * 4 >= leaves * 3, "{tier:?}: {most} leaves of {leaves}");
        assert!(hues.len() >= 3, "{tier:?}: a mix of hues: {hues:?}");
    }
}

/// Which emitters a play fires: as many in a row as the tier gives, from one the hash chooses, round the list.
#[test]
fn a_small_tiers_play_fires_some_of_its_emitters() {
    assert_eq!([0, 1, 2, 3].map(|hash| firing(1, 3, hash)), [0b001, 0b010, 0b100, 0b001]);
    assert_eq!([0, 1, 2].map(|hash| firing(2, 3, hash)), [0b011, 0b110, 0b101]);
    assert_eq!(firing(3, 3, 1), 0b111);
}

/// A chunk in view goes before a nearer one out of it on every tier, and on a tier whose cap cuts its rate the one
/// out of view gives it its rate: a crown 23.5 m before the eye takes the whole cap from one 1.5 m behind it.
#[test]
fn a_chunk_in_view_goes_before_one_out_of_it() {
    for tier in [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh, TierId::MobileLow] {
        let trees = [(0, -3.0, 0.0), (0, 25.0, 0.0)];
        let (mut shedding, mut effects) = laid(tier, &kinds(16.0, 0), &trees);
        shedding.set_view(Some(EYE), Vec3::X);
        shedding.step(&mut effects, &calm(), 0, 4.0);
        assert_eq!(shedding.stats().leaves, leaf_cap(tier), "{tier:?}");
        assert!(fallen_from(&shedding, &trees).iter().all(|&tree| tree == 1), "{tier:?}: the one in view");
    }
}

/// On Mobile-Low the chunks out of view shed nothing while one is in view, and the leaves a minute sheds stay about
/// as many as with no view; on Desktop-High, whose cap doesn't cut its rate, they stay exactly as many.
#[test]
fn the_leaves_out_of_view_fall_in_it_as_many() {
    let trees = [(0, -6.0, 0.0), (0, 0.0, -8.0), (0, 0.0, 8.0), (0, 10.0, 0.0)];
    for tier in [TierId::MobileLow, TierId::DesktopHigh] {
        let shed = |forward: Option<Vec3>| {
            let (mut shedding, mut effects) = laid(tier, &kinds(0.5, 0), &trees);
            if let Some(forward) = forward {
                shedding.set_view(Some(EYE), forward);
            }
            let mut from = Vec::new();
            for tick in 0..3600 {
                shedding.step(&mut effects, &calm(), tick, TICK);
                effects.step(TICK);
                from.extend(fallen_from(&shedding, &trees));
            }
            from.sort_unstable();
            from.dedup();
            (shedding.stats().shed, from)
        };
        let (blind, _) = shed(None);
        let (seeing, from) = shed(Some(Vec3::X));
        if tier == TierId::MobileLow {
            assert_eq!(from, vec![3], "only the tree in view sheds");
            let ratio = seeing as f32 / blind as f32;
            assert!((0.6..=1.4).contains(&ratio), "{seeing} shed against {blind} with no view");
        } else {
            assert_eq!(seeing, blind, "Desktop-High sheds as many");
        }
    }
}

/// A turn of a degree moves no leaf: a ring of crowns 15 m about the eye, every 30°, sheds the same leaves from the
/// same trees looking along x and a degree off it, all from the three in view.
#[test]
fn a_degrees_turn_moves_no_leaf() {
    let trees: Vec<(u32, f32, f32)> = (0..12)
        .map(|step| {
            let angle = (step as f32 * 30.0).to_radians();
            (0, 15.0 * angle.cos(), 15.0 * angle.sin())
        })
        .collect();
    let fallen = |forward: Vec3| {
        let (mut shedding, mut effects) = laid(TierId::MobileLow, &kinds(0.3, 0), &trees);
        shedding.set_view(Some(EYE), forward);
        let mut leaves = Vec::new();
        for tick in 0..1800 {
            shedding.step(&mut effects, &calm(), tick, TICK);
            effects.step(TICK);
            leaves.extend(shedding.fallen().map(|(at, tick)| (tick, at.to_array().map(f32::to_bits))));
        }
        leaves.sort_unstable();
        leaves.dedup();
        (leaves, shedding.stats())
    };
    let (along, stats) = fallen(Vec3::X);
    let (turned, _) = fallen(Quat::from_rotation_y(1f32.to_radians()) * Vec3::X);
    assert!(along.len() > 4, "the ring sheds: {stats:?}");
    assert!(stats.leaves < leaf_cap(TierId::MobileLow), "under the cap: {stats:?}");
    assert_eq!(along, turned, "a degree's turn sheds the same leaves");
    let from: Vec<usize> = along
        .iter()
        .map(|&(_, at)| {
            let [x, _, z] = at.map(f32::from_bits);
            let across = |&(_, tx, tz): &(u32, f32, f32)| (tx - x).powi(2) + (tz - z).powi(2);
            (0..trees.len()).min_by(|&a, &b| across(&trees[a]).total_cmp(&across(&trees[b]))).expect("trees")
        })
        .collect();
    assert!(from.iter().all(|tree| [0, 1, 11].contains(tree)), "only the three in view: {from:?}");
}

#[test]
fn relaying_reuses_kind_and_near_storage() {
    let kinds = kinds(4.0, 0);
    let trees = [(0, 10.0, 0.0), (0, 0.0, 33.0)];
    let (mut shedding, effects) = laid(TierId::DesktopHigh, &kinds, &trees);
    let storage = (shedding.kinds.as_ptr(), shedding.near.as_ptr());
    let (chunks, plants) = grove(&trees[..1]);
    shedding.lay(&kinds[..1], chunks.iter().map(|chunk| (chunk, &plants[..])), &effects);
    assert_eq!(storage, (shedding.kinds.as_ptr(), shedding.near.as_ptr()));
    assert_eq!(shedding.kinds.len(), 1);
    assert_eq!(shedding.chunks.len(), 1);
    assert!(shedding.near.is_empty());
}
