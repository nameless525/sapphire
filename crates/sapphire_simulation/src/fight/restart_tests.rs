//! What tells one run of a fight from the next.

use crate::{SimConfig, Simulation, TickActions};

/// Whoever follows a run tells another by its key alone: one that started over in place, at whatever tick, or another
/// simulation in its place. A step is the same run.
#[test]
fn a_run_has_a_key_of_its_own() {
    let mut sim = Simulation::new(SimConfig::default());
    let run = sim.run();
    sim.step(&TickActions::NEUTRAL);
    assert_eq!(sim.run(), run);
    sim.restart_builtin_fight(SimConfig::default());
    assert_ne!(sim.run(), run, "it started over");
    assert_ne!(Simulation::new(SimConfig::default()).run(), run, "at the same tick as the first");
}
