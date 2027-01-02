//! The heroine's clearance beside whoever holds her, on every tier: what's drawn of her hair, by each of its vertices. The ball at
//! a tail's end, which the springs go by, is up to 32 mm thick there, and more than the hair is: a strand that's clear may have
//! its ball 15 mm in.
//!
//! **What it came to** (12 pairings on each tier, the phones also at 60 frames a second): with the clearance told of nobody her
//! hair hangs in the other by up to 58 mm, in five or six pairings of twelve all the time. Told, it's out to within 4.1 mm over
//! ten seconds of the hold. What's left is in motion, where a strand doesn't solve every tick: as the arms come round up to 15
//! mm for some ticks on the desktops, 17 on the phones and 22 on Mobile-High at 60 frames a second, and 7 as the other reels
//! from a blow towards her. In the first frames of a scene that begins in the hold it's up to 34.

use sapphire_assets::rig::CharacterRig;
use sapphire_body::Blow;
use sapphire_ragdoll::RagdollReactions;

use super::*;

/// The tiers as they ship, how far off the camera is, in metres, and how many ticks a frame has.
const TIERS: [(&str, SpringQuality, f32, u32); 5] = [
    ("Desktop-High up close", SpringQuality::DESKTOP_HIGH, 2.0, 1),
    ("Desktop-High", SpringQuality::DESKTOP_HIGH, 6.0, 1),
    ("Desktop-Low", SpringQuality::DESKTOP_LOW, 6.0, 1),
    ("Mobile-High", SpringQuality::MOBILE, 6.0, 2),
    ("Mobile-Low", SpringQuality::MOBILE_LOW, 6.0, 2),
];

/// Every vertex of the heroine's strands, by the joints that it goes with: where it is in each, and how much.
fn vertices() -> &'static [Vec<(usize, Vec3, f32)>] {
    static VERTICES: OnceLock<Vec<Vec<(usize, Vec3, f32)>>> = OnceLock::new();
    VERTICES.get_or_init(|| {
        let made = &made()[0];
        let (mesh, rig) = (&made.mesh, CharacterRig::read(&made.rig).expect("a rig"));
        let skin = mesh.skin.as_ref().expect("skinned");
        let binds = Bind::from_skin(&skin.binds);
        let hair = mesh.materials.iter().position(|slot| slot.name == "Hair_00_HAIR").expect("hair");
        let lod = &mesh.lods[0];
        let parts = lod.submeshes.iter().filter(|part| part.material as usize == hair);
        let mut indices: Vec<u32> = (parts
            .flat_map(|part| &mesh.indices[part.first_index as usize..][..part.index_count as usize]))
        .copied()
        .collect();
        indices.sort_unstable();
        indices.dedup();
        let strands: BTreeSet<usize> = (rig.springs.iter().filter(|spring| spring.name.as_str() == "Hair"))
            .flat_map(|spring| spring.joints.iter().map(|joint| usize::from(joint.joint.to_native())))
            .collect();
        let mut seen = BTreeSet::new();
        let vertex = |index: u32| {
            let at = Vec3::from_array(mesh.streams.vertex(index as usize)?.position);
            let of = skin.influences.get(index as usize)?;
            let parts: Vec<_> = (of.binds.iter().zip(of.weights))
                .filter(|&(_, weight)| weight > 0)
                .map(|(&bind, weight)| {
                    let bind = &binds[usize::from(bind)];
                    (
                        usize::from(bind.joint),
                        bind.inverse_bind.transform_point3(at),
                        f32::from(weight) / 255.0,
                    )
                })
                .collect();
            let held: f32 = parts.iter().filter(|part| strands.contains(&part.0)).map(|part| part.2).sum();
            (held > 0.6 && seen.insert(at.to_array().map(f32::to_bits))).then_some(parts)
        };
        let all: Vec<_> = indices.into_iter().filter_map(vertex).collect();
        assert!(all.len() > 5_000, "{} vertices", all.len());
        all
    })
}

/// How deep the hair that `who` is drawn with lies in the other, in metres.
fn hair_depth(scene: &mut Scene, who: usize) -> f32 {
    let others = scene.outside(who);
    let model = scene.who[who].pose.model();
    let at = |parts: &Vec<(usize, Vec3, f32)>| -> Vec3 {
        parts.iter().map(|&(joint, at, weight)| model[joint].transform_point3(at) * weight).sum()
    };
    let points: Vec<Vec3> = vertices().iter().map(at).collect();
    let (low, high) = points.iter().fold((Vec3::MAX, Vec3::MIN), |(a, b), p| (a.min(*p), b.max(*p)));
    let (middle, half) = ((low + high) * 0.5, (high - low).length() * 0.5);
    let others = others.iter().filter(|one| one.distance(middle) < half);
    -others.flat_map(|one| points.iter().map(|&at| one.distance(at))).fold(0.0, f32::min)
}

/// The deepest she's drawn in the other as the hold comes in, as it stands and as the other reels from a heavy blow towards her.
fn while_held(
    mut scene: Scene,
    her: usize,
    (_, tier, far, step): (&str, SpringQuality, f32, u32),
) -> [f32; 3] {
    scene.step = step;
    for one in &mut scene.who {
        one.springs.set_substeps(tier.substeps);
        one.springs.set_entry(tier.entry);
        one.springs.set_clearance_interval(tier.clearance.interval_at(far));
        one.springs.set_clearance_schedule(tier.clearance.schedule);
        one.springs.set_cloth_iterations(tier.cloth.iterations_at(far, true));
    }
    let toward = (scene.who[her].at.translation - scene.who[1 - her].at.translation).normalize();
    let mut deepest = [0.0_f32; 3];
    for tick in (0..300).step_by(step as usize) {
        if tick == 210 {
            let who = Who { number: 1 - her as u64, body: 0 };
            let blow = Blow { velocity: toward * RagdollReactions::shipped().strike[2], spin: Vec3::ZERO };
            assert!(scene.groups.strike(who, blow));
        }
        scene.frame();
        let deepest = &mut deepest[usize::from(tick >= 120) + usize::from(tick >= 210)];
        *deepest = deepest.max(hair_depth(&mut scene, her));
    }
    deepest
}

/// On every tier her hair is out of whoever holds her, as the hold stands and nearly so as they reel. With nobody told it hangs
/// over a centimetre deep in each of these.
///
/// As the hold comes in the most in these is 16.9 mm, on both phones, side by side with the sides changed. The bound leaves half as
/// much again: where the first strand that they've come into solves early and not the deepest, or where an entry isn't told of them,
/// it's about 40.
#[test]
fn her_hair_is_drawn_out_of_whoever_holds_her() {
    let pairings = [(ROWS[0], [0, 0], 0), (ROWS[1], [0, 1], 0), (ROWS[2], [0, 1], 0), (ROWS[2], [1, 0], 1)];
    for ((name, make), who, her) in pairings {
        let untold = while_held(Scene { is_told: false, ..make(who) }, her, TIERS[0]);
        assert!(untold[0] > 0.012 && untold[1] > 0.012, "{name}, {who:?}: {untold:.4?} untold");
        for tier in TIERS {
            let [comes, held, reels] = while_held(make(who), her, tier);
            assert!(
                comes < 0.025 && held < 0.004 && reels < 0.01,
                "{}, {name}, {who:?}: {comes:.4}, {held:.4}, {reels:.4}",
                tier.0
            );
        }
    }
}
