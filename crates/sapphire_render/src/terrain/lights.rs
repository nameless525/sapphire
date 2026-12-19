//! Terrain's local lights on the per-object path (M6 W13d): terrain is one instanced draw with no instance slot,
//! so each quarter the main view draws takes its own list, in the list buffer's room after the foliage field's
//! (`lights::ListRoom`), a quarter each in draw order, so its pixels find it at the room's base plus their
//! `instance_index` (`terrain_draw.wgsl`'s `TERRAIN_OBJECT_LIGHTS`). A list is chosen as an object's is
//! (`lights::objects::choose`: at most four, by influence, or fewer by
//! `TerrainSettings::object_light_cap`, M6 W13e) over the quarter's bound, its square and the heights its
//! node spans, and chosen again only for a quarter not drawn the frame before, or for all of them when the frame's
//! lights change. Shadow cascades, the scene prepass and the insets take none. The walk is compiled only into a
//! second set of the main pass's pipelines (`pipelines::TerrainMain::lit`), which a frame draws through only when
//! one of its quarters' lists holds a light, so a frame that lights no ground is drawn exactly as before.

use std::collections::HashMap;

use glam::Vec3;

use super::TerrainFrame;
use super::draw::QuarterInstance;
use crate::bounds::Sphere;
use crate::lights::{GpuLight, ObjectLightList, RoomLights, choose_most_lights};

/// The main view's quarters' lists, kept from frame to frame (so a frame allocates only as they grow).
#[derive(Clone, Debug, Default)]
pub(super) struct QuarterLights {
    /// The lights the kept lists were chosen by.
    chosen_by: Vec<GpuLight>,
    /// Each quarter's list by its instance: the last frame's, and this frame's as it's made.
    kept: HashMap<QuarterInstance, ObjectLightList>,
    next: HashMap<QuarterInstance, ObjectLightList>,
    /// This frame's lists, a quarter each in draw order, and the first's index in the list buffer.
    lists: Vec<ObjectLightList>,
    base: u32,
}

impl QuarterLights {
    /// Forgets the kept lists, so every quarter's is chosen again: the heights a quarter spans changed (an edit,
    /// M6 W14b), and with them its bound.
    pub(super) fn forget(&mut self) {
        self.kept.clear();
        self.chosen_by.clear();
    }

    /// The lists' place in the list buffer, for the uniforms: the first's index and how many.
    pub(super) fn range(&self) -> [u32; 2] {
        [self.base, self.lists.len() as u32]
    }
}

impl TerrainFrame {
    /// The main view's quarters this frame, after [`Self::prepare`]: the first of them is the frame's first
    /// instance.
    #[must_use]
    pub(crate) fn main_quarters(&self) -> u32 {
        self.main_range().holes.end
    }

    /// Chooses the main view's quarters' light lists for the last prepared frame (M6 W13d), by `lights` (the
    /// frame's on the per-object path, and the room it has in the list buffer), as many quarters as the room
    /// holds in draw order, each at most the tier's
    /// [`TerrainSettings::object_light_cap`](super::TerrainSettings::object_light_cap) (M6 W13e); with none
    /// (`None`: the clustered path, no lights, or the tier's
    /// [`TerrainSettings::object_lights`](super::TerrainSettings::object_lights) off), no quarter has a list.
    /// Counts the lists chosen and the quarters lit in the frame's stats.
    pub(crate) fn choose_lights(&mut self, lights: Option<RoomLights<'_>>) {
        let quarters = self.main_quarters() as usize;
        let most = self.tree().settings().object_light_cap;
        let mut chosen = 0;
        let mut lit = 0;
        let mut taken = std::mem::take(&mut self.lights);
        taken.lists.clear();
        taken.base = 0;
        if let Some(RoomLights { lights, base, room, .. }) = lights {
            // Compared, not told: a frame prepared but never recorded leaves its lights' change unseen here.
            if taken.chosen_by != lights {
                taken.kept.clear();
                taken.chosen_by.clear();
                taken.chosen_by.extend_from_slice(lights);
            }
            taken.base = base;
            for &instance in &self.instances()[..quarters.min(room as usize)] {
                let list = match taken.kept.get(&instance) {
                    Some(&list) => list,
                    None => {
                        chosen += 1;
                        choose_most_lights(lights, &self.quarter_sphere(instance), most)
                    }
                };
                lit += u32::from(!list.is_empty());
                taken.next.insert(instance, list);
                taken.lists.push(list);
            }
            std::mem::swap(&mut taken.kept, &mut taken.next);
            taken.next.clear();
        }
        self.lights = taken;
        self.stats.light_lists = chosen;
        self.stats.patches_lit = lit;
    }

    /// The last chosen lists, a quarter each in draw order ([`Self::choose_lights`]).
    #[must_use]
    pub(crate) fn light_lists(&self) -> &[ObjectLightList] {
        &self.lights.lists
    }

    /// The sphere about a quarter's ground: its square, to the terrain's last sample, and the heights its node
    /// spans, every vertex of it standing within them however it morphs.
    pub(crate) fn quarter_sphere(&self, [x, z, level, quarter]: QuarterInstance) -> Sphere {
        let shape = self.shape();
        let span = self.quarter_squares() << level;
        let last = shape.samples().map(|samples| samples - 1);
        let from = [x + (quarter & 1) * span, z + (quarter >> 1) * span];
        let to = [(from[0] + span).min(last[0]), (from[1] + span).min(last[1])];
        let corner = shape.corner();
        let at = |axis: usize, sample: u32| corner[axis] + sample as f32 * shape.spacing;
        let [low, high] = self.tree().heights(level, [x, z]).unwrap_or([shape.height_min, shape.height_max]);
        let min = Vec3::new(at(0, from[0]), low, at(1, from[1]));
        let max = Vec3::new(at(0, to[0]), high, at(1, to[1]));
        Sphere { center: (min + max) * 0.5, radius: (max - min).length() * 0.5 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lights::choose_lights;
    use crate::terrain::TerrainSettings;
    use crate::terrain::draw_tests::tile;
    use crate::terrain::tests::{SETTINGS, SHAPE, raw, tiles};
    use crate::terrain::{TerrainLook, TerrainTiles};
    use crate::{LightKind, LocalLight};

    fn frame() -> TerrainFrame {
        frame_with(SETTINGS)
    }

    fn frame_with(settings: TerrainSettings) -> TerrainFrame {
        let tiles = tiles(&SHAPE, raw).into_iter().map(|heights| tile(heights, 0)).collect();
        let tiles = TerrainTiles { shape: SHAPE, tiles, look: TerrainLook::plain(&[[90, 140, 60]]) };
        TerrainFrame::new(tiles, settings).expect("the test terrain draws")
    }

    /// A lamp of `range` metres hung 2 m over the ground at sample `[x, z]`.
    fn lamp(frame: &TerrainFrame, [x, z]: [u32; 2], range: f32) -> GpuLight {
        let corner = SHAPE.corner();
        let ground = frame.tree().metres(raw([x, z]));
        let position = Vec3::new(corner[0] + x as f32, ground + 2.0, corner[1] + z as f32);
        let light = LocalLight { position, color: Vec3::ONE, intensity: 1.0, range, kind: LightKind::Point };
        GpuLight::new(&light).expect("a lamp lights")
    }

    fn room(lights: &[GpuLight], room: u32) -> Option<RoomLights<'_>> {
        Some(RoomLights { lights, changed: false, base: 100, room })
    }

    /// The horizontal gap from `at` (`[x, z]` in metres) to a quarter's square.
    fn gap(frame: &TerrainFrame, [x, z, level, quarter]: QuarterInstance, at: [f32; 2]) -> f32 {
        let span = frame.quarter_squares() << level;
        let corner = SHAPE.corner();
        let low =
            [corner[0] + (x + (quarter & 1) * span) as f32, corner[1] + (z + (quarter >> 1) * span) as f32];
        let gap = |axis: usize| (low[axis] - at[axis]).max(at[axis] - low[axis] - span as f32).max(0.0);
        gap(0).hypot(gap(1))
    }

    #[test]
    fn a_quarters_list_holds_the_lamp_over_it_and_none_where_none_reaches() {
        let eye = [0.0, 40.0, 0.0];
        let mut frame = frame();
        frame.prepare(eye, None);
        let quarters = frame.main_quarters();
        assert!(quarters > 8, "{quarters}");
        let lamps = [lamp(&frame, [64, 32], 6.0)];
        let at = [lamps[0].position[0], lamps[0].position[2]];
        frame.choose_lights(room(&lamps, 1000));
        let lists = frame.light_lists().to_vec();
        assert_eq!(lists.len() as u32, quarters, "a list a quarter, in draw order");
        let (mut under, mut far) = (0, 0);
        for (&instance, list) in frame.instances().iter().zip(&lists) {
            assert_eq!(
                *list,
                choose_lights(&lamps, &frame.quarter_sphere(instance)),
                "chosen as an object's"
            );
            let gap = gap(&frame, instance, at);
            if gap == 0.0 {
                assert_eq!(list.lights(), [0], "the quarter under the lamp holds it: {instance:?}");
                under += 1;
            } else if gap > 6.0 + 2.0 * (frame.quarter_squares() << instance[2]) as f32 {
                assert!(list.is_empty(), "no lamp reaches {instance:?}");
                far += 1;
            }
        }
        assert!(under >= 1 && far > 0, "{under} under, {far} far");
        let stats = frame.stats();
        let lit = lists.iter().filter(|list| !list.is_empty()).count() as u32;
        assert_eq!((stats.light_lists, stats.patches_lit), (quarters, lit));
        assert!(lit >= 1 && lit < quarters);
        assert_eq!(frame.uniforms().terrain.lists, [100, quarters]);

        // The same lights and quarters: every list kept, none chosen again.
        frame.prepare(eye, None);
        frame.choose_lights(room(&lamps, 1000));
        assert_eq!((frame.stats().light_lists, frame.light_lists()), (0, &lists[..]));
        // The lamp moved: every list chosen again.
        let moved = [lamp(&frame, [20, 20], 6.0)];
        frame.prepare(eye, None);
        frame.choose_lights(room(&moved, 1000));
        assert_eq!(frame.stats().light_lists, quarters);
        assert_ne!(frame.light_lists(), &lists[..]);
        // An edit changes the heights a quarter spans: every list chosen again, though the lights didn't change.
        frame.prepare(eye, None);
        frame.choose_lights(room(&moved, 1000));
        assert_eq!(frame.stats().light_lists, 0);
        let edited = tile(tiles(&SHAPE, raw).swap_remove(0), 0);
        frame.replace_tiles(vec![([0, 0], edited)]).expect("its own tile");
        frame.prepare(eye, None);
        frame.choose_lights(room(&moved, 1000));
        assert_eq!(frame.stats().light_lists, quarters);

        // A room short of the quarters lists the first in draw order; the rest read none.
        frame.prepare(eye, None);
        frame.choose_lights(room(&lamps, 3));
        assert_eq!(frame.light_lists(), &lists[..3]);
        assert_eq!(frame.uniforms().terrain.lists, [100, 3]);
        // No lists (the clustered path, a frame without lights, or the tier's switch off): no quarter has one.
        frame.prepare(eye, None);
        frame.choose_lights(None);
        assert!(frame.light_lists().is_empty());
        assert_eq!((frame.stats().light_lists, frame.stats().patches_lit), (0, 0));
        assert_eq!(frame.uniforms().terrain.lists, [0, 0]);
    }

    #[test]
    fn a_capped_quarter_holds_the_lamp_that_leads_its_four() {
        // M6 W13e: a cap of one takes the light a list of four would lead.
        let eye = [0.0, 40.0, 0.0];
        let mut four = frame();
        let mut one = frame_with(TerrainSettings { object_light_cap: 1, ..SETTINGS });
        four.prepare(eye, None);
        one.prepare(eye, None);
        // Six lamps close together, so several reach each quarter near them.
        let lamps: Vec<GpuLight> = [[60, 30], [64, 32], [66, 36], [70, 30], [62, 40], [68, 28]]
            .map(|at| lamp(&four, at, 12.0))
            .to_vec();
        four.choose_lights(room(&lamps, 1000));
        one.choose_lights(room(&lamps, 1000));
        assert_eq!(one.light_lists().len(), four.light_lists().len());
        let mut crowded = 0;
        for (&instance, (capped, whole)) in
            one.instances().iter().zip(one.light_lists().iter().zip(four.light_lists()))
        {
            assert_eq!(*capped, choose_most_lights(&lamps, &one.quarter_sphere(instance), 1));
            assert_eq!(capped.is_empty(), whole.is_empty(), "lit where four would light it: {instance:?}");
            assert!(capped.lights().len() <= 1);
            if let Some(&led) = capped.lights().first() {
                assert!(whole.lights().contains(&led), "{instance:?}: {led} among {:?}", whole.lights());
            }
            crowded += usize::from(whole.lights().len() > 1);
        }
        assert!(crowded > 0, "some quarter has more than one lamp to choose from");
        assert_eq!(one.stats().patches_lit, four.stats().patches_lit);
    }
}
