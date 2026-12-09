//! A cue's beams reach the blow's other end (M6 N6): an effect a hit plays carries the striker's middle as its
//! target, so the shipped `arc_beam` played where a blow lands draws its arcs back to who struck it.

mod support;

use sapphire_cues::CueTable;
use sapphire_look::VfxFrame;
use support::Fight;

/// The shipped table with every spark a blow lands replaced by the shipped arc.
fn arcs_for_sparks() -> CueTable {
    let text = include_str!("../default_cues.ron")
        .replace(r#"(effect: "cut_spark")"#, r#"(effect: "arc_beam")"#)
        .replace(r#"(effect: "heavy_spark")"#, r#"(effect: "arc_beam")"#);
    CueTable::from_ron(&text).expect("the shipped table, its sparks arcs")
}

/// Over the arena's recording, the hits' arcs draw: each arc's two ends apart and every beam ending, which an effect
/// with no target never draws.
#[test]
fn a_hits_arc_reaches_back_to_its_striker() {
    let mut fight = Fight::with_table("arena-fight-still", &arcs_for_sparks());
    let mut frame = VfxFrame::default();
    let (mut frames_with_arcs, mut most) = (0, 0);
    while fight.step().is_some() {
        fight.vfx.write_frame(&mut frame, 1.0);
        if frame.stats.strips == 0 {
            continue;
        }
        frames_with_arcs += 1;
        most = most.max(frame.stats.strips);
        // The strips come after any trail's points.
        let strips = &frame.ribbon_points[frame.ribbon_points.len() - frame.stats.strip_points as usize..];
        for beam in strips.split_inclusive(|point| point.ends) {
            let (from, to) = (beam[0].base, beam[beam.len() - 1].base);
            assert!(beam.len() == 17 || beam.len() == 13, "{}", beam.len());
            assert!(from.distance(to) > 0.05, "a blow's point to its striker's middle: {from} to {to}");
        }
    }
    assert!(frames_with_arcs > 10 && most >= 1, "{frames_with_arcs} frames, at most {most}");
}
