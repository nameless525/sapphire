//! One character geometry pass for both prepasses (M6 F4): where the scene prepass runs, the listed
//! characters draw once, first in it, into its targets and the character prepass's, and that pass's
//! targets hold what the two passes apart wrote, byte for byte. Two renderers given the same frames,
//! one with the shared pass (the default) and one with the two passes before it
//! (`RenderSettings::measure_separate_prepasses`, the sandbox's `--character-prepass separate`), on every
//! shipped tier's settings, on Mobile-High's with a key asking for light shafts (since M6 F3 the scene
//! prepass's one reader there, so its shared frames ship as shaft frames) and on Mobile-High's with GTAO asked
//! (`--ao full`, a reader every frame), in `render::runs`'s scene: a listed party of static and skinned characters
//! with hulls, one in four fading (cut out of both prepasses by the dither), environment instances in
//! front of some of them (so the characters' depth is theirs alone where an occluder hides them), an
//! eye under a strand of hair (the IDs' hair rule), transparent surfaces, foliage, every shadow view and
//! an inset. Each frame compares the target, the character prepass's depth and IDs and the scene
//! prepass's depth, normals, outline mask and velocity; the counts say the characters drew once.
//!
//! The one thing that isn't the same is an exact tie in depth in the scene prepass's targets (the
//! character prepass's are the same to the byte) where a listed character's surface takes part: apart,
//! the scene prepass's own order broke it (a plain pipeline's surfaces before a masked one's, so an
//! unlisted surface before a fading character's); shared, the character section draws first and keeps
//! it against another instance, and its own order breaks ties among the listed characters' surfaces.
//! Ties come from coincident geometry and from where surfaces cross (a planted foot, cloth through a
//! body), on isolated texels; the untied test finds no other difference in this scene. The scene places
//! some instances twice at one place (`runs`' twins), and two fading listed characters have an
//! unlisted twin of their own mesh, so the exactness test moves those two 1 cm off their twins
//! (`Side::untie_fading_twins`), and the tie test draws them tied and pins the rule: on the texels
//! the dither keeps, the outline mask holds the fading code (the character's) where the two passes
//! left 0 (the twin's), and nothing else differs. Every target compares all four bytes of a texel.
//! Run alone with `cargo test -p sapphire_render --test gpu render::one_prepass:: -- --ignored`.

use sapphire_core::target::FormFactor;
use sapphire_render::quality::{OcclusionSetting, TierId, TierTable};

use super::runs::{SIZE, Side, scene_meshes};
use super::*;

/// `OUTLINE_MASK_FADING` (frame.wgsl) as the `R8Unorm` mask stores it.
const FADING_CODE: u8 = 64;
/// The targets each frame compares, in [`Side::frame`]'s order.
const NAMES: [&str; 7] =
    ["target", "character depth", "character IDs", "depth", "normals", "outline mask", "velocity"];
/// Where the outline mask is in [`NAMES`].
const OUTLINE_MASK: usize = 5;

/// What one tier's frame differed in between the arms: each target's differing texels (bytes for the
/// outline mask, whose texels are one byte), and of the outline mask's how many hold the fading code
/// shared where the two passes left 0.
struct Frame {
    id: String,
    differing: [usize; NAMES.len()],
    fading_ties: usize,
    shares: bool,
}

/// Draws five frames of the scene through both arms on every shipped tier, with the fading characters'
/// twins `tied` or not, checking the counts, and returns what each frame's targets differed in.
fn compare(tied: bool) -> Vec<Frame> {
    let meshes = scene_meshes();
    let mut frames = Vec::new();
    let table = TierTable::shipped();
    let mut tiers: Vec<_> =
        table.tiers().iter().map(|tier| (tier.id.to_string(), tier.render_settings())).collect();
    let mobile_high = table.get(TierId::MobileHigh).render_settings();
    let full = OcclusionSetting::Full.resolve(mobile_high.ambient_occlusion, FormFactor::Mobile);
    tiers.push((
        "Mobile-High with GTAO".to_owned(),
        RenderSettings { ambient_occlusion: full, ..mobile_high },
    ));
    let mut tiers: Vec<_> = tiers.into_iter().map(|(tier, settings)| (tier, settings, false)).collect();
    tiers.push(("Mobile-High on a shaft frame".to_owned(), mobile_high, true));
    for (tier, settings, shafts) in tiers {
        let gpu = gpu();
        let texture = target(&gpu, FORMAT, SIZE);
        let view = texture.create_view(&Default::default());
        assert!(!settings.measure_separate_prepasses, "{tier}: no tier measures");
        let separate = RenderSettings { measure_separate_prepasses: true, ..settings };
        let side = |settings| {
            let side = Side::new(&gpu, settings, settings.draw_runs, &meshes);
            let side = if shafts { side.ask_for_shafts() } else { side };
            if tied { side } else { side.untie_fading_twins() }
        };
        let (mut shared, mut apart) = (side(settings), side(separate));
        // The settings whose frames here read the scene prepass: the desktops', Mobile-High's with GTAO and
        // Mobile-High's on a shaft frame.
        let shares = settings.temporal || settings.ambient_occlusion.gtao.is_some() || shafts;
        for frame in 0..5 {
            let id = format!("{tier} frame {frame}");
            let (images, stats) = shared.frame(&gpu, (&texture, &view), frame);
            let (old_images, old_stats) = apart.frame(&gpu, (&texture, &view), frame);
            assert_eq!(images.len(), old_images.len(), "{id}");
            let mut differing = [0; NAMES.len()];
            for (index, (new, old)) in images.iter().zip(&old_images).enumerate() {
                differing[index] = if index == OUTLINE_MASK {
                    new.iter().flatten().zip(old.iter().flatten()).filter(|(new, old)| new != old).count()
                } else {
                    difference(new, old, 0).1
                };
            }
            let (new, old) = (&images[OUTLINE_MASK], &old_images[OUTLINE_MASK]);
            let fading_ties = new
                .iter()
                .flatten()
                .zip(old.iter().flatten())
                .filter(|&(&new, &old)| new == FADING_CODE && old == 0)
                .count();
            assert!(images[0].iter().any(|texel| *texel != images[0][0]), "{id} draws");
            assert_eq!(stats.post.shafts, shafts && settings.shafts, "{id}: the shafts asked draw");
            // The characters' draws are the character prepass's either way; the scene prepass draws
            // them again only apart.
            let (new, old) = (stats.passes, old_stats.passes);
            assert_eq!(new.character_prepass, old.character_prepass, "{id}: the characters' draws");
            assert!(new.character_prepass.triangles > 0, "{id}: characters are drawn");
            // The unpacking triangle, counted apart: one call where the characters share the pass.
            assert_eq!(old.character_unpack, Default::default(), "{id}: no triangle apart");
            assert_eq!(
                (new.character_unpack.draws, new.character_unpack.triangles),
                if shares { (1, 1) } else { (0, 0) },
                "{id}: the triangle"
            );
            if shares {
                let again = new.scene_prepass.triangles + new.character_prepass.triangles;
                assert_eq!(again, old.scene_prepass.triangles, "{id}: the characters once");
                assert_eq!(
                    new.scene_prepass.instances + new.character_prepass.instances,
                    old.scene_prepass.instances,
                    "{id}"
                );
            } else {
                assert_eq!(new.scene_prepass, old.scene_prepass, "{id}: two passes either way");
            }
            assert_eq!(new.main, old.main, "{id}: the main pass is the same");
            frames.push(Frame { id, differing, fading_ties, shares });
        }
    }
    frames
}

/// The differing targets of `frame`, by name.
fn differing(frame: &Frame) -> Vec<(&'static str, usize)> {
    NAMES.iter().copied().zip(frame.differing).filter(|&(_, texels)| texels > 0).collect()
}

#[test]
#[ignore = "needs a GPU"]
fn the_shared_pass_writes_what_the_two_passes_wrote_on_every_tier() {
    let failures: Vec<_> = compare(false)
        .iter()
        .filter(|frame| frame.differing.iter().any(|&texels| texels > 0))
        .map(|frame| format!("{}: {:?}", frame.id, differing(frame)))
        .collect();
    assert!(failures.is_empty(), "every target byte for byte: {failures:#?}");
}

#[test]
#[ignore = "needs a GPU"]
fn an_exact_tie_goes_to_the_character_drawn_first() {
    let frames = compare(true);
    let mut failures = Vec::new();
    for frame in &frames {
        // Only the outline mask, and there only the fading code where the twin's 0 was.
        let others = differing(frame).into_iter().filter(|&(name, _)| name != "outline mask").count();
        let outline = frame.differing[OUTLINE_MASK];
        if others > 0 || outline != frame.fading_ties || (!frame.shares && outline > 0) {
            failures.push(format!("{}: {:?}, {} fading ties", frame.id, differing(frame), frame.fading_ties));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
    // The rule shows on every tier that shares the pass, on every frame.
    for frame in frames.iter().filter(|frame| frame.shares) {
        assert!(frame.fading_ties > 0, "{}: the fading character keeps its ties", frame.id);
    }
}
