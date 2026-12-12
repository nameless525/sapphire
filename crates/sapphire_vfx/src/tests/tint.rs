//! An effect's tint (M6 N15, [`VfxWorld::set_tint`]): it reaches every coloured layer that takes one, sprites,
//! strips, beams, mesh particles, mesh layers and a trail's glow, never a core, and white changes no bit.

use super::*;

const RED: Vec3 = Vec3::new(1.0, 0.25, 0.125);

/// The shipped effect `name` at its sixth step, tinted by `tint` if one is given, its trail swung and its beam's
/// target 3 m off.
fn shown(library: &EffectLibrary, name: &str, tint: Option<Vec3>) -> VfxFrame {
    let mut world = VfxWorld::new(library.clone(), VfxBudget::DESKTOP_HIGH, 7);
    let placement = Placement::at(Vec3::Y).with_target(Vec3::new(3.0, 1.0, 0.0));
    let handle = world.spawn(library.find(name).expect("shipped"), OwnerId(1), placement).expect("room");
    if let Some(tint) = tint {
        world.set_tint(handle, tint);
    }
    for step in 0..6 {
        world.advance(&ALL_RUN);
        let x = step as f32 * 0.2;
        world.sample_trail(handle, Vec3::new(x, 1.0, 0.0), Vec3::new(x, 2.0, 0.0), 0.0);
    }
    frame_of(&mut world)
}

/// Everything a frame draws, to the bit: `Debug` writes each float so it reads back as itself.
fn bits(frame: &VfxFrame) -> String {
    format!("{:?} {:?} {:?} {:?}", frame.sprites, frame.ribbon_points, frame.meshes, frame.mesh_particles)
}

#[test]
fn a_white_tint_changes_no_bit_of_any_shipped_effect() {
    let library = EffectLibrary::default_effects();
    for name in library.names() {
        let (untold, white) = (shown(&library, name, None), shown(&library, name, Some(Vec3::ONE)));
        assert_eq!(bits(&untold), bits(&white), "{name}");
    }
}

/// Each kind of layer by a shipped effect that draws it: what's tinted is its colour times the tint, and what isn't
/// is as it was. A core, a strip's, a trail's or a burning edge's, is never tinted.
#[test]
fn a_tint_colours_the_layers_that_take_it_and_no_core() {
    let library = EffectLibrary::default_effects();
    let (mut sprites, mut points, mut layers, mut particles) = ([0; 2], 0, [0; 2], 0);
    let told = |plain: Vec3, red: Vec3, what: &str| {
        let tinted = red == plain * RED;
        assert!(tinted || red == plain, "{what}: {plain} became {red}");
        usize::from(!tinted)
    };
    for name in ["impact_spark", "slash_crescent", "crit_burst", "dash_streak", "beam_lance", "blade_trail"] {
        let (plain, red) = (shown(&library, name, None), shown(&library, name, Some(RED)));
        assert_eq!(plain.sprites.len(), red.sprites.len());
        for (a, b) in plain.sprites.iter().zip(&red.sprites) {
            sprites[told(a.color, b.color, name)] += 1;
        }
        for (a, b) in plain.ribbon_points.iter().zip(&red.ribbon_points) {
            assert_eq!(b.color, a.color * RED, "{name}'s glow");
            assert_eq!(b.core, a.core, "{name}'s core");
            points += 1;
        }
        for (a, b) in plain.meshes.iter().zip(&red.meshes) {
            layers[told(a.color, b.color, name)] += 1;
            assert_eq!(a.erosion.map(|e| e.edge_color), b.erosion.map(|e| e.edge_color), "{name}'s edge");
        }
        for (a, b) in plain.mesh_particles.iter().zip(&red.mesh_particles) {
            assert_eq!(b.color, a.color * RED, "{name}'s shards");
            particles += 1;
        }
    }
    assert!(sprites[0] > 0 && sprites[1] > 0, "streaks take it and white stars don't: {sprites:?}");
    assert!(layers[0] > 0 && layers[1] > 0, "a crescent takes it and its line doesn't: {layers:?}");
    assert!(points > 0 && particles > 0, "{points} points, {particles} shards");
}

/// `tinted` is written only where it's off, so a library that says nothing of it writes as it did.
#[test]
fn tinted_is_written_only_where_its_off() {
    let mut effect = burst(1);
    let text =
        |effect: &Effect| EffectLibrary::new(vec![effect.clone()]).expect("valid").to_ron().expect("writes");
    assert!(!text(&effect).contains("tinted"));
    effect.emitters[0].tinted = false;
    let written = text(&effect);
    assert!(written.contains("tinted: false"), "{written}");
    assert!(!EffectLibrary::from_ron(&written).expect("reads").effects()[0].emitters[0].tinted);
}
