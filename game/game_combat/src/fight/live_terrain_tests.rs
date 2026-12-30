//! A fight on terrain a `dev` build's brushes change as it runs (M6 W14d), with no GPU: a push reaching the
//! simulation the fighters move in and the arena's own world, which the feet, the camera, footsteps and falls read,
//! and the stage's held tiles reaching a fight that starts over them.

use sapphire_anim::Clip;
use sapphire_anim::{BodyTuning, CharacterMotion, IkRig};
use sapphire_gameplay::TerrainCellEdit;
use sapphire_gameplay::replay::RunStart;
use sapphire_gameplay::{ActorActions, ActorId, Buttons, Stick, TickActions};
use sapphire_stage::ik::{IkControls, IkDriver};
use sapphire_synthetic_zone::nature::land;
use sapphire_zone::terrain::hole_words;

use super::falls_tests::stock;
use super::scene_tests::{GRAPH_CLIP, Staged, clip, fighting};
use super::*;
use crate::arena::flat_terrain_ground;

/// A metre, in the flat cells' heights (0 to 32 m).
const METRE: u16 = (u16::MAX as u32 / 32) as u16;

/// Cell `[x, z]` of [`flat_terrain_ground`] raised to `metres` everywhere, with a hole at its square `(i, j)`.
fn raised(cell: [i32; 2], metres: u16, hole: Option<(u32, u32)>) -> TerrainCellEdit {
    let mut holes = vec![0; hole_words(17)];
    if let Some((i, j)) = hole {
        let square = j * 16 + i;
        holes[(square / 32) as usize] |= 1 << (square % 32);
    }
    TerrainCellEdit { cell, heights: vec![metres * METRE; 17 * 17], holes }
}

/// The ground under world `(x, z)` in `world`, from 30 m up.
fn floor(world: &PhysicsWorld, x: f32, z: f32) -> Option<f32> {
    world.floor_below(Vec3::new(x, 30.0, z), 64.0)
}

/// [`raised`]'s height, in metres.
fn metres(value: u16) -> f32 {
    sapphire_zone::terrain::metres(value * METRE, 0.0, 32.0)
}

/// The arena's own world takes a push (M6 W14d): unshared, in place, handing nothing back; shared, through a copy
/// that becomes its world, the one it let go of handed back as it was, both met at the new height and through the
/// new hole, and digesting alike. A cell past its terrain changes and copies nothing, and a refusal changes nothing.
#[test]
fn a_push_reaches_the_arenas_world_in_place_or_by_a_copy() {
    let edit = [raised([20, 20], 3, Some((8, 8)))];
    let mut alone = flat_terrain_ground();
    assert_eq!(floor(&alone.share(), 328.5, 324.5), Some(0.0));
    assert!(!alone.took_live());
    let (swapped, old) = alone.edit_terrain(&edit).expect("it takes the cell");
    assert_eq!((swapped, old.is_none()), (1, true), "unshared: in place");
    assert!(alone.took_live());
    let world = alone.share();
    assert!((floor(&world, 328.5, 324.5).expect("ground") - metres(3)).abs() < 1e-3, "the new height");
    assert_eq!(floor(&world, 328.5, 328.5), None, "through the hole");
    assert_eq!(floor(&world, 340.5, 324.5), Some(0.0), "the other cell as it was");

    let mut shared = flat_terrain_ground();
    let held = shared.share();
    let (swapped, old) = shared.edit_terrain(&edit).expect("it takes the cell");
    assert_eq!(swapped, 1);
    assert!(Arc::ptr_eq(&old.expect("shared: a copy"), &held), "the world it let go of");
    assert_eq!(floor(&held, 328.5, 324.5), Some(0.0), "the old world as it was");
    let copy = shared.share();
    assert_eq!(copy.statics_digest(), world.statics_digest(), "a copy edited as the world in place");
    assert_eq!(floor(&copy, 328.5, 328.5), None);
    assert_eq!(shared.underfoot().world.statics_digest(), copy.statics_digest(), "footsteps' rays meet it");

    let past = shared.edit_terrain(&[raised([5, 5], 3, None)]).expect("passed over");
    assert_eq!((past.0, past.1.is_none()), (0, true), "nothing found, nothing copied");
    assert!(Arc::ptr_eq(&shared.share(), &copy));
    let torn = TerrainCellEdit { heights: vec![0; 3], ..raised([21, 20], 3, None) };
    assert!(shared.edit_terrain(&[torn]).is_err());
    assert!(Arc::ptr_eq(&shared.share(), &copy), "a refusal changes nothing");
    assert_eq!(floor(&copy, 340.5, 324.5), Some(0.0));
}

/// IK on `ground` for a driver posed as `pose`, with no bones: what holds a world, as a fighter's IK does.
fn ik_on(pose: &sapphire_anim::CharacterPose, ground: &Arc<PhysicsWorld>) -> IkDriver {
    let rig = IkRig::new(pose, &[], Vec3::ZERO, None, 0.0);
    IkDriver::new(
        rig,
        Arc::clone(ground),
        IkControls::default(),
        CharacterMotion::shipped(),
        BodyTuning::shipped(),
    )
}

#[test]
fn replacing_the_ground_reaches_a_hidden_spare_and_the_next_warrior_before_either_poses() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut staged, _, _) = fighting(&table);
    let Staged { scene, show, .. } = &mut staged;
    let old = flat_terrain_ground().share();
    let mut destination = flat_terrain_ground();
    destination.edit_terrain(&[raised([20, 20], 3, None)]).expect("raised");
    let ground = destination.share();
    let stock = &mut show.stocks[0];
    let driver = stock.driver.take().expect("stock");
    let ik = ik_on(driver.pose_to_fit(), &old);
    stock.driver = Some(driver.with_ik(ik));
    let spare = stand_warrior(scene.world_mut(), stock, 0);
    undraw(scene.world_mut(), spare);
    show.spares.push(spare);

    show.replace_ik_ground(scene, &old, &ground);
    let arrival = stand_warrior(scene.world_mut(), &show.stocks[0], 0);
    for body in [spare.body, arrival.body] {
        let ik = scene.world().get::<GraphDriver>(body).and_then(GraphDriver::ik).expect("IK");
        assert!((floor(ik.ground(), 328.5, 324.5).expect("ground") - metres(3)).abs() < 1e-3);
    }
    assert_eq!(Arc::strong_count(&old), 1);
}

/// A fight's arena on terrain, its warriors' falls stocked on its world, takes a push by a copy and hands the copy to
/// every holder of the old world: the falls (a ragdoll gathers its ground from it), the scene's IK (the stage's
/// record and the posed enemy's graph driver's), the stocked warrior's driver's IK, and the camera director and
/// footsteps, which read the arena's own. Nothing holds the old world after.
#[test]
fn a_push_hands_the_arenas_new_world_to_everything_that_read_the_old() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut staged, _, _) = fighting(&table);
    *staged.show.arena.as_deref_mut().expect("built").ground_mut() = flat_terrain_ground();
    stock(&mut staged);
    let Staged { scene, show, .. } = &mut staged;
    let old = show.arena.as_ref().expect("built").ground();
    scene.stand_on(Arc::clone(&old));
    assert!(show.falls.worlds().count() > 0);
    assert!(show.falls.worlds().all(|world| Arc::ptr_eq(world, &old)));
    // The posed enemy's graph driver and the stocked warrior's driver, each with IK on the old world.
    let before = Arc::strong_count(&old);
    let enemy = show.arena.as_ref().expect("built").entity(1);
    let posed = scene.world_mut().entity_mut(enemy).take::<GraphDriver>().expect("posed");
    let pose = posed.pose_to_fit().clone();
    scene.world_mut().entity_mut(enemy).insert(posed.with_ik(ik_on(&pose, &old)));
    let stocked = show.stocks[0].driver.take().expect("a stocked driver");
    show.stocks[0].driver = Some(stocked.with_ik(ik_on(&pose, &old)));
    assert_eq!(Arc::strong_count(&old), before + 2, "the two drivers' IK hold it too");

    let swapped = show.edit_arena_ground(scene, &[raised([20, 20], 3, None)]).expect("it takes the cell");
    assert_eq!(swapped, 1);
    let arena = show.arena.as_ref().expect("built");
    let new = arena.ground();
    assert!(!Arc::ptr_eq(&new, &old), "shared, so a copy");
    assert!(show.falls.worlds().all(|world| Arc::ptr_eq(world, &new)), "every fall gathers from the new one");
    let posed = scene.world().get::<GraphDriver>(enemy).and_then(GraphDriver::ik).expect("its IK");
    assert!(Arc::ptr_eq(posed.ground(), &new), "the posed enemy's IK casts in the new one");
    let stocked = show.stocks[0].driver.as_ref().and_then(GraphDriver::ik).expect("its IK");
    assert!(Arc::ptr_eq(stocked.ground(), &new), "the stocked driver's IK casts in the new one");
    assert!((floor(arena.underfoot().world, 328.5, 324.5).expect("ground") - metres(3)).abs() < 1e-3);
    assert_eq!(Arc::strong_count(&old), 1, "nothing but this test holds the old world");
}

/// The benchmark nature zone's fight, a game's run kept nowhere (a `dev` build's zones code builds), after
/// `steps` steps.
fn nature_fight(steps: u32) -> Combat {
    let option = CombatOption::Run {
        scenario: "nature-encounter".to_owned(),
        start: RunStart::default(),
        script: None,
        keep: None,
    };
    let mut combat = Combat::new(&option).expect("it starts");
    for _ in 0..steps {
        combat.step(&mut no_bindings);
    }
    combat
}

/// The nature zone's cell under the player, its field's as cooked, the player's place, and the sample's spacing.
fn players_cell(combat: &Combat) -> (TerrainCellEdit, Vec3, f32) {
    let simulation = combat.simulation();
    let player = simulation.actor(combat.cast()[0]).expect("the player stands").position;
    let field = land::terrain_field();
    let size = (field.side - 1) as f32 * field.spacing;
    let coord = [(player.x / size).floor() as i32, (player.z / size).floor() as i32];
    let cell =
        field.cells.into_iter().find(|cell| cell.coord == coord).expect("the player stands on terrain");
    (TerrainCellEdit { cell: coord, heights: cell.heights, holes: cell.holes }, player, field.spacing)
}

/// Full stick toward +X for the player, nothing for anyone else.
fn walk_east(_tick: u64, cast: &[ActorId]) -> TickActions {
    let mut actions = TickActions::NEUTRAL;
    let east = ActorActions { stick: Stick::new(127, 0), ..ActorActions::NEUTRAL };
    actions.set(cast[0], east).expect("room");
    actions
}

/// Where the fight's player stands.
fn players_feet(combat: &Combat) -> Vec3 {
    combat.simulation().actor(combat.cast()[0]).expect("the player stands").position
}

/// The nature-encounter player's cell raised `metres` under it, between steps: the fight swaps one collider (none
/// of the arena's, as it has none here), and the step after the player stands on the new ground, which a query
/// meets there, and walks east over it more than 5 m in 120 steps, its feet on the new ground. Returns the fight,
/// its scene, the edit and the samples' spacing, for more.
fn raised_under_the_player(metres: f32) -> (Fight, Scene, TerrainCellEdit, f32) {
    let mut fight = Fight::default();
    fight.attach_combat(Some(nature_fight(30)));
    let mut scene =
        Scene::with_character(MeshHandle::from_raw(0), [[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]], false);
    let combat = fight.combat.as_ref().expect("attached");
    let (mut edit, player, spacing) = players_cell(combat);
    let ground = combat.simulation().physics().floor_below(player + Vec3::Y * 10.0, 20.0).expect("ground");
    assert!((player.y - ground).abs() < 0.05, "the player stands at {player} on {ground}");
    let range = land::HEIGHTS.max - land::HEIGHTS.min;
    let lift = (f32::from(u16::MAX) / range * metres) as u16;
    edit.heights.iter_mut().for_each(|height| *height = height.saturating_add(lift));
    let (swapped, arena) = fight.edit_terrain(&mut scene, std::slice::from_ref(&edit)).expect("it takes it");
    assert_eq!((swapped, arena), (1, 0), "the simulation's collider; no arena here");

    let combat = fight.combat.as_mut().expect("attached");
    combat.step(&mut no_bindings);
    let feet = players_feet(combat);
    let raised = combat.simulation().physics().floor_below(feet + Vec3::Y * 10.0, 20.0).expect("ground");
    assert!(raised > ground + metres - 0.1, "the new ground: {raised} against {ground}");
    assert!(
        (feet.y - raised).abs() < 0.05,
        "the player stands on the new ground the step after: {feet} on {raised}"
    );
    for _ in 0..120 {
        combat.step(&mut walk_east);
    }
    let walked = players_feet(combat);
    let under = combat.simulation().physics().floor_below(walked + Vec3::Y * 10.0, 20.0).expect("ground");
    assert!(walked.x - feet.x > 5.0, "the player walks over it: {feet} to {walked}");
    assert!((walked.y - under).abs() < 0.05, "on the new ground: {walked} on {under}");
    assert!(under > ground + metres - 0.1, "still the raised cell: {under}");
    (fight, scene, edit, spacing)
}

/// A fight on the nature zone's terrain takes a push the step after (M6 W14d, the row's test): the player's cell
/// raised a metre swaps a collider, and the player, which the controller's sweep alone would leave stuck in it,
/// stands on the new height the step after and walks over it; a hole cut there is met by nothing.
#[test]
fn a_fight_on_terrain_meets_a_pushed_height_and_hole_the_step_after() {
    let (mut fight, mut scene, mut edit, spacing) = raised_under_the_player(1.0);
    let player = players_feet(fight.combat.as_ref().expect("attached"));

    // A hole a metre square under a place in the cell the player doesn't stand at.
    let side = (edit.heights.len() as f64).sqrt() as u32;
    let size = (side - 1) as f32 * spacing;
    let corner = Vec3::new(edit.cell[0] as f32 * size, 0.0, edit.cell[1] as f32 * size);
    let far = |along: f32| if along > size / 2.0 { 2 } else { side - 4 };
    let (i, j) = (far(player.x - corner.x), far(player.z - corner.z));
    let square = j * (side - 1) + i;
    edit.holes[(square / 32) as usize] |= 1 << (square % 32);
    let over = corner + Vec3::new((i as f32 + 0.5) * spacing, 40.0, (j as f32 + 0.5) * spacing);
    let before = fight.combat.as_ref().expect("attached").simulation().physics().floor_below(over, 80.0);
    assert!(before.is_some());
    fight.edit_terrain(&mut scene, std::slice::from_ref(&edit)).expect("it takes it");
    let combat = fight.combat.as_mut().expect("attached");
    combat.step(&mut no_bindings);
    assert_ne!(combat.simulation().physics().floor_below(over, 80.0), before, "through the hole");
}

/// M6 W14d (a fix after its first review): a raise of 3 m under the player, past any step, stands it on the hill the
/// step after, rather than leaving it walking inside it.
#[test]
fn a_fighter_under_a_three_metre_raise_stands_on_it_and_walks() {
    raised_under_the_player(3.0);
}

/// Light pressed for the player, nothing for anyone else.
fn press_light(_tick: u64, cast: &[ActorId]) -> TickActions {
    let mut actions = TickActions::NEUTRAL;
    let pressed = ActorActions { buttons: Buttons::LIGHT, ..ActorActions::NEUTRAL };
    actions.set(cast[0], pressed).expect("room");
    actions
}

/// The nature-encounter player's cell raised `metres`, between steps, through the fight.
fn raise_players_cell(fight: &mut Fight, scene: &mut Scene, metres: f32) -> f32 {
    let combat = fight.combat.as_ref().expect("attached");
    let (mut edit, player, _) = players_cell(combat);
    let range = land::HEIGHTS.max - land::HEIGHTS.min;
    let lift = (f32::from(u16::MAX) / range * metres) as u16;
    edit.heights.iter_mut().for_each(|height| *height = height.saturating_add(lift));
    fight.edit_terrain(scene, std::slice::from_ref(&edit)).expect("it takes it");
    let physics = fight.combat.as_ref().expect("attached").simulation().physics();
    physics.floor_below(player + Vec3::Y * 10.0, 20.0).expect("ground")
}

/// M6 W14d (a fix after its second review): a lift isn't a teleport. A 10 cm raise under the player mid light attack
/// stands it on the new ground and keeps its move: the same move, started as many times, and no teleport counted.
#[test]
fn a_raise_under_a_fighter_mid_attack_keeps_its_move() {
    let mut fight = Fight::default();
    fight.attach_combat(Some(nature_fight(30)));
    let mut scene =
        Scene::with_character(MeshHandle::from_raw(0), [[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]], false);
    let combat = fight.combat.as_mut().expect("attached");
    for _ in 0..3 {
        combat.step(&mut press_light);
    }
    let view = |combat: &Combat| combat.simulation().actor(combat.cast()[0]).expect("the player stands");
    let before = view(combat);
    let swinging = before.moves.current.expect("a light attack under way");
    let raised = raise_players_cell(&mut fight, &mut scene, 0.1);
    let combat = fight.combat.as_ref().expect("attached");
    let lifted = view(combat);
    assert!((lifted.position.y - raised).abs() < 1e-3, "lifted at once: {} on {raised}", lifted.position);
    assert_eq!(lifted.moves.current, Some(swinging), "the same move, where it was");
    assert_eq!(lifted.moves.started, before.moves.started);
    assert_eq!(lifted.teleports, before.teleports, "no teleport");
    let combat = fight.combat.as_mut().expect("attached");
    combat.step(&mut press_light);
    let after = view(combat);
    assert!(after.moves.current.is_some(), "it swings on");
    assert!((after.position.y - raised).abs() < 0.05, "on the new ground: {} on {raised}", after.position);
}

/// Full stick toward the clearing's middle (−Z) for the player, nothing for anyone else.
fn walk_north(_tick: u64, cast: &[ActorId]) -> TickActions {
    let mut actions = TickActions::NEUTRAL;
    let north = ActorActions { stick: Stick::new(0, -127), ..ActorActions::NEUTRAL };
    actions.set(cast[0], north).expect("room");
    actions
}

/// M6 W14d (a fix after its third review): the nature zone's clearing raised a metre before its wave comes, the wave
/// spawned at the cook's heights stands on the raised ground, through the one placement path, not inside it; and
/// the player, lifted as the push lands, walks into the clearing on it.
#[test]
fn a_wave_spawned_after_a_raise_stands_on_it() {
    let mut fight = Fight::default();
    fight.attach_combat(Some(nature_fight(0)));
    let mut scene =
        Scene::with_character(MeshHandle::from_raw(0), [[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]], false);
    let range = land::HEIGHTS.max - land::HEIGHTS.min;
    let lift = (f32::from(u16::MAX) / range) as u16;
    let clearing: Vec<TerrainCellEdit> = land::terrain_field()
        .cells
        .into_iter()
        .filter(|cell| (4..=5).contains(&cell.coord[0]) && (4..=5).contains(&cell.coord[1]))
        .map(|cell| {
            let heights = cell.heights.iter().map(|height| height.saturating_add(lift)).collect();
            TerrainCellEdit { cell: cell.coord, heights, holes: cell.holes }
        })
        .collect();
    assert_eq!(clearing.len(), 4);
    let (swapped, _) = fight.edit_terrain(&mut scene, &clearing).expect("it takes them");
    assert_eq!(swapped, 4);
    let combat = fight.combat.as_mut().expect("attached");
    let player = combat.cast()[0];
    for _ in 0..300 {
        combat.step(&mut walk_north);
    }
    let physics = combat.simulation().physics();
    let standing = |position: Vec3| {
        let under = physics.floor_below(position + Vec3::Y * 10.0, 20.0).expect("ground");
        (position.y - under).abs() < 0.05 && under > 0.9
    };
    let side = combat.simulation().actor(player).expect("the player stands").fighter.faction();
    let enemies: Vec<_> = combat
        .simulation()
        .actors()
        .filter(|actor| actor.id != player && !actor.off_field && actor.fighter.faction() != side)
        .collect();
    assert!(!enemies.is_empty(), "the wave came");
    for enemy in &enemies {
        assert!(standing(enemy.position), "{:?} stands on the raised clearing: {}", enemy.id, enemy.position);
    }
    let walked = combat.simulation().actor(player).expect("the player stands").position;
    assert!(standing(walked), "the player too: {walked}");
}

/// The stage's held tiles reach a fight that starts over them, and an arena built from the cook (M6 W14d): each
/// takes them once, a new simulation again, and a fight that has them already, or a frame with none held, takes
/// nothing.
#[test]
fn a_fight_started_over_held_tiles_stands_on_them() {
    let zone = AssetId::from_bytes([7; 16]);
    let mut scene =
        Scene::with_character(MeshHandle::from_raw(0), [[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]], false);
    let mut fight = Fight::default();
    fight.attach_combat(Some(nature_fight(1)));
    let (mut edit, player, _) = players_cell(fight.combat.as_ref().expect("attached"));
    let range = land::HEIGHTS.max - land::HEIGHTS.min;
    let metre = (f32::from(u16::MAX) / range) as u16;
    edit.heights.iter_mut().for_each(|height| *height = height.saturating_add(metre));
    let held = vec![edit];
    let ground = |fight: &Fight| {
        let physics = fight.combat.as_ref().expect("attached").simulation().physics();
        physics.floor_below(player + Vec3::Y * 10.0, 20.0).expect("ground")
    };
    let cook = ground(&fight);

    fight.take_live_terrain(&mut scene, None, || panic!("nothing held is read"));
    assert_eq!(ground(&fight), cook, "nothing held");
    fight.attach_combat(Some(nature_fight(1)));
    fight.take_live_terrain(&mut scene, Some(zone), || held.clone());
    assert!(ground(&fight) > cook + 0.9, "a fight started over held tiles stands on them");
    assert_eq!(fight.live_terrain_stats().held_taken, 1);
    fight.take_live_terrain(&mut scene, Some(zone), || panic!("taken already"));
    fight.attach_combat(Some(nature_fight(1)));
    assert_eq!(ground(&fight), cook, "a new simulation is the cook's");
    fight.take_live_terrain(&mut scene, Some(zone), || held.clone());
    assert!(ground(&fight) > cook + 0.9, "and takes them too");

    // An arena built from the cook takes them once.
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (staged, _, _) = fighting(&table);
    let Staged { mut scene, show, .. } = staged;
    fight.show = show;
    *fight.show.arena.as_deref_mut().expect("built").ground_mut() = flat_terrain_ground();
    fight.take_live_terrain(&mut scene, Some(zone), || vec![raised([20, 20], 3, None)]);
    let arena = fight.show.arena.as_ref().expect("built");
    assert!((floor(&arena.ground(), 328.5, 324.5).expect("ground") - metres(3)).abs() < 1e-3);
    assert_eq!(fight.live_terrain_stats(), LiveTerrainStats { arena_colliders: 1, held_taken: 3 });
    fight.take_live_terrain(&mut scene, Some(zone), || panic!("taken already"));
}
