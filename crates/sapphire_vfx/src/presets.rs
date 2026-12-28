//! The anime preset library (M6 N11): the shipped library's last effects, in three sets an artist copies from,
//! each drawing on the systems the reference games' effects are made of. **Combat**: a blow's sparks with
//! sub-emitters, a slash's crescent, a dash's ribbon, a critical blow's shards, a shield's shards, a parry, and the
//! dust of a step and a landing in banded light on threes. **Magic**: a charge and its release (a ribbon wound up, a
//! ring that bends the picture), a lance and a chain to a target (beams), a fireball whose embers leave banded smoke as
//! they die, heat shimmer (sprites that bend the picture), an aura of ribbons and a rune circle (a decal, stateless
//! motes). **The world**: a campfire, a torch, a chimney's smoke, a bank of mist (stateless), water splashing
//! (collisions' events), petals drifting, breath in the cold and a dust devil (mesh particles).
//!
//! **Combat's read as drawn lines, not haze** (M6 N15): a white core a few pixels wide that no tint reaches, and a
//! narrow coloured edge written near white, which whoever plays it tints to its fighter's element
//! ([`VfxWorld::set_tint`](crate::VfxWorld::set_tint)).
//!
//! Combat's and magic's end by themselves, so a cue row can play them (rows refuse an endless effect); the world's
//! play until they're stopped, as a zone's placed effects loop. Every shape is generated: a game lays painted sheets
//! over a copy in its own library (m6-handoff.md, "How to add", "An effect"), as the shipped library names none. Each
//! preset alone draws whole within every tier's caps, its set's world's rows (combat's for combat and magic, the
//! world's for the world's): nothing it spawns, joins, admits or fires is dropped
//! (`every_preset_draws_whole_within_each_tiers_caps`). `--vfx library-combat`, `library-magic` and `library-world`
//! show each set, the `vfx-library-*` goldens.

/// Which world a preset plays in, and the stage's show that shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetSet {
    /// Combat's world, played by a fight's cues on a fighter's clock.
    Combat,
    /// Combat's world too: a skill's and a spell's.
    Magic,
    /// The world's own (M6 N9), placed in a zone and looped.
    World,
}

/// The presets by name, in the order the shipped library lists them, at its end.
pub const PRESETS: [(&str, PresetSet); 24] = [
    ("impact_spark", PresetSet::Combat),
    ("slash_crescent", PresetSet::Combat),
    ("dash_streak", PresetSet::Combat),
    ("crit_burst", PresetSet::Combat),
    ("guard_shards", PresetSet::Combat),
    ("parry_flash", PresetSet::Combat),
    ("step_dust", PresetSet::Combat),
    ("land_dust", PresetSet::Combat),
    ("charge_up", PresetSet::Magic),
    ("charge_release", PresetSet::Magic),
    ("beam_lance", PresetSet::Magic),
    ("chain_tether", PresetSet::Magic),
    ("fire_burst", PresetSet::Magic),
    ("heat_shimmer", PresetSet::Magic),
    ("spirit_orbit", PresetSet::Magic),
    ("rune_circle", PresetSet::Magic),
    ("campfire", PresetSet::World),
    ("torch_flame", PresetSet::World),
    ("chimney_smoke", PresetSet::World),
    ("mist_bank", PresetSet::World),
    ("water_splash", PresetSet::World),
    ("petal_drift", PresetSet::World),
    ("cold_breath", PresetSet::World),
    ("dust_devil", PresetSet::World),
];

/// The presets of `set`, in the library's order.
pub fn of(set: PresetSet) -> impl Iterator<Item = &'static str> {
    PRESETS.iter().filter(move |(_, of)| *of == set).map(|(name, _)| *name)
}

/// The most stateless particles a frame draws on the least tier, Mobile-Low (`QualityTier::stateless_particles`):
/// a preset's stateless emitters together keep no more alive, so every tier draws one whole.
pub const LEAST_STATELESS_PARTICLES: u64 = 3_000;

#[cfg(test)]
mod tests {
    use glam::Vec3;
    use sapphire_look::VfxFrame;

    use super::*;
    use crate::{EffectLibrary, OwnerId, OwnerSteps, Placement, Sim, VfxBudget, VfxWorld};

    const TICK: f32 = 1.0 / 60.0;

    /// Each tier's rows for the world a set plays in.
    fn budgets(set: PresetSet) -> [VfxBudget; 4] {
        match set {
            PresetSet::Combat | PresetSet::Magic => [
                VfxBudget::DESKTOP_HIGH,
                VfxBudget::DESKTOP_LOW,
                VfxBudget::MOBILE_HIGH,
                VfxBudget::MOBILE_LOW,
            ],
            PresetSet::World => [
                VfxBudget::WORLD_DESKTOP_HIGH,
                VfxBudget::WORLD_DESKTOP_LOW,
                VfxBudget::WORLD_MOBILE_HIGH,
                VfxBudget::WORLD_MOBILE_LOW,
            ],
        }
    }

    /// The presets are the shipped library's last effects, in order, and its every other effect is older: so their
    /// IDs, and the older effects', hold; and none of it names a painted sheet.
    #[test]
    fn the_presets_are_the_shipped_librarys_last_effects() {
        let library = EffectLibrary::default_effects();
        let names: Vec<&str> = library.names().collect();
        let last = &names[names.len() - PRESETS.len()..];
        assert_eq!(last, PRESETS.map(|(name, _)| name));
        assert_eq!(
            of(PresetSet::Combat).count() + of(PresetSet::Magic).count() + of(PresetSet::World).count(),
            24
        );
        // No preset names a painted sheet: the fight that plays them loads no sheets, and a game lays its own over
        // its copy.
        assert!(!library.has_sheets(), "the shipped library names no sheet");
    }

    /// Combat's and magic's end by themselves, so a cue row can play them; the world's loop until stopped.
    #[test]
    fn combat_and_magic_end_by_themselves_and_the_worlds_loop() {
        let library = EffectLibrary::default_effects();
        for (name, set) in PRESETS {
            let effect = library.effect(library.find(name).expect("shipped")).expect("an effect");
            assert_eq!(effect.is_endless(), set == PresetSet::World, "{name}");
        }
    }

    /// The world's stats hold the last frame's mesh particles and ribbon points (M6 N11, what the heavy fight load
    /// stops at), each as that frame wrote it, and a start over clears both.
    #[test]
    fn the_stats_hold_the_last_frames_mesh_particles_and_ribbon_points() {
        let library = EffectLibrary::default_effects();
        let mut world = VfxWorld::new(library.clone(), VfxBudget::DESKTOP_HIGH, 11);
        let placement = Placement::at(Vec3::ZERO).with_target(Vec3::new(3.0, 1.0, 0.0));
        for (name, _) in PRESETS.iter().filter(|(_, set)| *set != PresetSet::World) {
            world.spawn(library.find(name).expect("shipped"), OwnerId::WORLD, placement).expect("room");
        }
        let (steps, mut frame, mut drew) =
            (OwnerSteps { world: TICK, owners: &[] }, VfxFrame::default(), (0, 0));
        for _ in 0..60 {
            world.advance(&steps);
            world.write_frame(&mut frame, 1.0);
            let stats = world.stats();
            assert_eq!(
                (stats.mesh_particles, stats.ribbon_points),
                (frame.stats.mesh_particles, frame.stats.ribbon_points)
            );
            drew = (drew.0.max(stats.mesh_particles), drew.1.max(stats.ribbon_points));
        }
        assert!(drew.0 > 0 && drew.1 > 0, "the presets draw both: {drew:?}");
        world.start_over();
        let stats = world.stats();
        assert_eq!((stats.mesh_particles, stats.ribbon_points), (0, 0));
    }

    /// Each preset played alone, on each tier's rows for its world, draws whole: nothing it spawns, joins into a
    /// strip, admits as mesh particles, lays, bends (where the tier draws bends at all) or fires as an event is
    /// dropped, and its stateless emitters keep no more alive than Mobile-Low draws. A finite one plays to its end;
    /// one that loops plays ten seconds and is stopped, and plays out. A beam's target stands 3 m off.
    #[test]
    fn every_preset_draws_whole_within_each_tiers_caps() {
        let library = EffectLibrary::default_effects();
        let mut frame = VfxFrame::default();
        for (name, set) in PRESETS {
            let id = library.find(name).expect("shipped");
            let effect = library.effect(id).expect("an effect");
            let stateless: u64 = effect
                .emitters
                .iter()
                .filter(|emitter| emitter.sim == Sim::Stateless)
                .map(|emitter| emitter.most_alive().expect("counted"))
                .sum();
            assert!(stateless <= LEAST_STATELESS_PARTICLES, "{name}: {stateless} stateless particles");
            for budget in budgets(set) {
                let mut world = VfxWorld::new(library.clone(), budget, 11);
                let placement = Placement::at(Vec3::ZERO).with_target(Vec3::new(3.0, 1.0, 0.0));
                let handle = world.spawn(id, OwnerId::WORLD, placement).expect("room for one");
                let steps = OwnerSteps { world: TICK, owners: &[] };
                let mut ticks = 0;
                let (mut particles, mut meshes, mut strips) = (0, 0, 0);
                while world.is_playing(handle) {
                    world.advance(&steps);
                    world.write_frame(&mut frame, 1.0);
                    particles = particles.max(frame.stats.particles);
                    meshes = meshes.max(frame.stats.mesh_particles);
                    strips = strips.max(frame.stats.strip_points);
                    ticks += 1;
                    if ticks == 600 {
                        world.stop(handle);
                    }
                    assert!(ticks < 1200, "{name} plays out");
                }
                let stats = world.stats();
                let drops = [
                    ("particles", stats.dropped_particles),
                    ("ribbon points", stats.dropped_ribbon_points),
                    ("effects", stats.dropped_effects),
                    ("trails", stats.dropped_trails),
                    ("meshes", stats.dropped_meshes),
                    ("mesh particles", stats.dropped_mesh_particles),
                    ("decals", stats.dropped_decals),
                    ("bends", if budget.max_distortions == 0 { 0 } else { stats.dropped_distortions }),
                    ("events", stats.dropped_events),
                    ("stateless instances", stats.dropped_stateless),
                ];
                for (what, dropped) in drops {
                    assert_eq!(dropped, 0, "{name} at {budget:?}: {what} dropped");
                }
                assert!(particles > 0 || meshes > 0 || strips > 0 || stateless > 0, "{name} drew nothing");
                assert!(particles <= budget.max_particles && meshes <= budget.max_mesh_particles, "{name}");
            }
        }
    }
}
