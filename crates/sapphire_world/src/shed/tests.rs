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
    let shed = Shed { effect: "falling_leaf".to_owned(), per_second, burst };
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
        });
    }
    (chunks, plants)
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
    let from: Vec<u32> = shedding.fallen_from().collect();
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
        assert!(shedding.fallen_from().all(|chunk| chunk == 1), "{tier:?}: the nearest first");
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
    assert!(shedding.fallen_from().all(|chunk| chunk == 0));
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
    // The crown about the tree at 8 m spans 6.5 to 9.5 m across.
    assert!(shedding.fallen_at().all(|at| at.x > 6.0), "from the tree it hit");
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
        let (leaves, mist): (Vec<_>, Vec<_>) =
            frame.sprites.iter().map(|sprite| sprite.position).partition(|at| at.x > 0.0);
        (leaves, mist)
    };
    let ((blown, misted), (still, calm_mist)) = (drawn(&gale), drawn(&calm()));
    assert!(!misted.is_empty() && misted == calm_mist, "the mist takes no wind");
    let mean_x = |points: &[Vec3]| points.iter().map(|at| at.x).sum::<f32>() / points.len().max(1) as f32;
    assert!(!blown.is_empty() && mean_x(&blown) > mean_x(&still) + 1.0, "the leaf is carried");
}

/// What falls is the same every run: the same chunks at the same ticks shed the same leaves, whatever else the
/// world's effects play.
#[test]
fn the_same_ticks_shed_the_same_leaves() {
    let trees = [(0, 4.0, 0.0), (0, -12.0, 3.0)];
    let leaves = || {
        let (mut shedding, mut effects) = laid(TierId::DesktopLow, &kinds(2.0, 0), &trees);
        run(&mut shedding, &mut effects, &calm(), 1000, 600);
        (shedding.stats(), shedding.fallen_from().collect::<Vec<_>>())
    };
    assert_eq!(leaves(), leaves());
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
