//! A zone's props as they're drawn (M7 D3b): each its kind's mesh, at the place the [`Ground`] has the prop this frame, so
//! the mesh and the foot on it can't be apart.
//!
//! **The streamer places the meshes** as it does an instance's, for as long as the zone is on stage
//! ([`CellHost::place_prop`](sapphire_world::streaming::CellHost::place_prop)). From then on each is an instance like any
//! other, with its shadow and its outline, and culled as one. It's sent again only when it moves, and it moves with a
//! motion vector.
//!
//! **Where it is comes from the ground, by its name's hash** ([`GroundProp::named`]), each frame once the props are on it.
//! One that isn't there any more isn't drawn, and leaves no shadow behind. One that has another number ([`PropNumber`]) didn't
//! get there by moving. It's taken out and put in again, which the renderer takes for a new instance: nothing of it is
//! smeared over the way between.
//!
//! **With nobody to simulate them,** as in a look at a zone, they lie where its document puts them, and on the ground too.
//!
//! A stage whose zones have none does nothing here, not even in the ECS.

use sapphire_ecs::prelude::*;
use sapphire_ground::{Ground, GroundProp, Placing, PropNumber};
use sapphire_math::Mat4;
use sapphire_render::MeshHandle;

use crate::extract::{RenderMesh, RenderTransform};

/// A mesh that a prop is drawn by. It has a [`RenderMesh`] while the prop is there.
#[derive(Component, Clone, Copy, Debug)]
pub(crate) struct PropMesh {
    /// `None` if the renderer has none, which was warned of as it was placed.
    pub(crate) mesh: Option<MeshHandle>,
    /// The prop where the zone's document stands it, with its name's hash.
    pub(crate) lies: GroundProp,
    /// Which prop it was drawn as last.
    pub(crate) drawn: PropNumber,
}

type Drawn = (Entity, &'static mut PropMesh, &'static mut RenderTransform, Has<RenderMesh>);

/// What the stage keeps to draw props: not which there are, which the ground and the entities say.
#[derive(Default)]
pub(crate) struct PropMeshes {
    /// Made with the first one, so that a world without any never has the component.
    query: Option<QueryState<Drawn>>,
    /// Those to come in or go out this frame, with what they're to be drawn by.
    changed: Vec<(Entity, Option<MeshHandle>)>,
}

impl PropMeshes {
    fn query(&mut self, world: &mut World) -> Option<&mut QueryState<Drawn>> {
        if self.query.is_none() && world.components().component_id::<PropMesh>().is_some() {
            self.query = Some(world.query());
        }
        self.query.as_mut()
    }

    /// Puts each where its zone's document stands it.
    pub(crate) fn lie(&mut self, world: &mut World, props: &mut Placing<'_>) {
        let Some(query) = self.query(world) else { return };
        for (_, prop, ..) in query.iter_mut(world) {
            // The ground counts those it refuses.
            let _ = props.put(&prop.lies);
        }
    }

    /// Draws each where the ground has it. Allocates nothing but for one that comes in or goes out.
    pub(crate) fn follow(&mut self, world: &mut World, ground: &Ground) {
        if self.query(world).is_none() {
            return;
        }
        let Self { query: Some(query), changed } = self else { return };
        let mut near = 0;
        for (entity, mut prop, mut transform, drawn) in query.iter_mut(world) {
            let Some(placed) = prop.lies.named.and_then(|name| ground.prop_named(name, &mut near)) else {
                if drawn {
                    changed.push((entity, None));
                }
                continue;
            };
            let place = Mat4::from_rotation_translation(placed.pose.rotation, placed.pose.position);
            let another = std::mem::replace(&mut prop.drawn, placed.number) != placed.number;
            let jumped = transform.set_if_neq(RenderTransform(place)) && another;
            if prop.mesh.is_some() && (jumped || !drawn) {
                changed.push((entity, prop.mesh));
            }
        }
        for (entity, mesh) in changed.drain(..) {
            let mut entity = world.entity_mut(entity);
            entity.remove::<RenderMesh>();
            if let Some(mesh) = mesh {
                entity.insert(RenderMesh(mesh));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use sapphire_ground::{Pose, Shape, Weight};
    use sapphire_math::Vec3;
    use sapphire_render::InstanceDeltas;

    use super::*;
    use crate::extract::{RenderExtract, extract_instances, instance_id};

    fn prop(name: u64, x: f32) -> GroundProp {
        GroundProp {
            number: PropNumber(name + 100),
            named: Some(name),
            shape: Shape::Box { half_extents: Vec3::splat(0.4) },
            pose: Pose::at(Vec3::new(x, 0.4, 0.0)),
            velocity: Vec3::ZERO,
            spin: Vec3::ZERO,
            weight: Weight::Heavy,
        }
    }

    /// A stage with nothing in it but these, which the streamer has placed.
    struct Stage {
        ecs: Ecs,
        ground: Ground,
        meshes: PropMeshes,
        entities: Vec<Entity>,
    }

    impl Stage {
        fn new(props: &[GroundProp]) -> Self {
            let mut ecs = Ecs::new();
            ecs.world_mut().insert_resource(RenderExtract::default());
            ecs.add_systems(Extract, extract_instances);
            ecs.startup();
            let place = |lies: &GroundProp| {
                let mesh = MeshHandle::from_raw(lies.named.unwrap_or_default() as u32);
                let at = RenderTransform(Mat4::from_translation(lies.pose.position));
                (RenderMesh(mesh), at, PropMesh { mesh: Some(mesh), lies: *lies, drawn: lies.number })
            };
            let entities = props.iter().map(|prop| ecs.world_mut().spawn(place(prop)).id()).collect();
            Self { ecs, ground: Ground::default(), meshes: PropMeshes::default(), entities }
        }

        /// A frame with these where they are, or with nobody to say.
        fn frame(&mut self, there: Option<&[GroundProp]>) -> InstanceDeltas {
            let Self { ecs, ground, meshes, .. } = self;
            ground.place_props(|props| match there {
                Some(there) => there.iter().for_each(|prop| props.put(prop).expect("there's room")),
                None => meshes.lie(ecs.world_mut(), props),
            });
            meshes.follow(ecs.world_mut(), ground);
            ecs.world_mut().resource_mut::<RenderExtract>().begin();
            ecs.extract();
            let deltas = ecs.world().resource::<RenderExtract>().packet().instances.clone();
            ecs.cleanup();
            deltas
        }
    }

    fn sent(deltas: &InstanceDeltas) -> Vec<(u32, f32)> {
        let name = |mesh| (0..9).find(|&name| MeshHandle::from_raw(name) == mesh).expect("a prop's");
        let mut sent: Vec<_> = deltas
            .changed
            .iter()
            .map(|instance| (name(instance.mesh), instance.transform.w_axis.x))
            .collect();
        sent.sort_by_key(|&(mesh, _)| mesh);
        sent
    }

    #[test]
    fn a_mesh_goes_where_the_ground_has_its_prop_and_isnt_sent_while_that_stays() {
        let (a, b) = (prop(1, 0.0), prop(2, 3.0));
        let mut stage = Stage::new(&[a, b]);
        assert_eq!(sent(&stage.frame(Some(&[a, b]))), [(1, 0.0), (2, 3.0)]);
        assert!(stage.frame(Some(&[a, b])).is_empty());
        // In another order, and one of them moved. It's the same instance, so it moves with a motion vector.
        let moved = GroundProp { pose: Pose::at(Vec3::new(3.5, 0.4, 0.0)), ..b };
        let deltas = stage.frame(Some(&[moved, a]));
        assert_eq!((sent(&deltas), deltas.removed.len()), (vec![(2, 3.5)], 0));
        // A blend of a prop at rest that comes out a hair off isn't sent.
        let hair = GroundProp { pose: Pose::at(Vec3::new(3.500_01, 0.4, 0.0)), ..b };
        assert!(stage.frame(Some(&[hair, a])).is_empty());
    }

    /// The renderer takes an ID that's removed and added in one packet for a new instance.
    #[test]
    fn one_put_somewhere_goes_out_and_comes_in_there() {
        let a = prop(1, 0.0);
        let mut stage = Stage::new(&[a]);
        stage.frame(Some(&[a]));
        let back = GroundProp { pose: Pose::at(Vec3::new(-7.0, 0.4, 0.0)), number: PropNumber(8), ..a };
        let deltas = stage.frame(Some(&[back]));
        assert_eq!((sent(&deltas), deltas.removed), (vec![(1, -7.0)], vec![instance_id(stage.entities[0])]));
        assert!(stage.frame(Some(&[back])).is_empty(), "once");
        // From there it moves as before.
        let on = GroundProp { pose: Pose::at(Vec3::new(-6.9, 0.4, 0.0)), ..back };
        let deltas = stage.frame(Some(&[on]));
        assert_eq!((sent(&deltas), deltas.removed.len()), (vec![(1, -6.9)], 0));
        // Put where it lay, there's nothing to see.
        assert!(stage.frame(Some(&[GroundProp { number: PropNumber(9), ..on }])).is_empty());
    }

    #[test]
    fn one_that_has_gone_isnt_drawn_until_its_back() {
        let (a, b) = (prop(1, 0.0), prop(2, 3.0));
        let mut stage = Stage::new(&[a, b]);
        stage.frame(Some(&[a, b]));
        let deltas = stage.frame(Some(&[b]));
        assert_eq!((sent(&deltas), deltas.removed), (vec![], vec![instance_id(stage.entities[0])]));
        assert!(stage.frame(Some(&[b])).is_empty(), "it went once");
        let deltas = stage.frame(Some(&[a, b]));
        assert_eq!((sent(&deltas), deltas.removed.len()), (vec![(1, 0.0)], 0));
    }

    /// A renderer made again after the GPU's device is lost hears of each where it is by then, and not of one that's gone.
    #[test]
    fn a_new_renderer_hears_of_those_at_rest_too() {
        let (a, b) = (prop(1, 0.0), prop(2, 3.0));
        let mut stage = Stage::new(&[a, b]);
        let moved = GroundProp { pose: Pose::at(Vec3::new(3.5, 0.4, 0.0)), ..b };
        stage.frame(Some(&[a, b]));
        stage.frame(Some(&[moved]));
        assert!(stage.frame(Some(&[moved])).is_empty());
        stage.ecs.world_mut().resource_mut::<RenderExtract>().resend_all();
        assert_eq!(sent(&stage.frame(Some(&[moved]))), [(2, 3.5)]);
    }

    /// With nobody to say where they are, they lie as the document has them, on the ground too.
    #[test]
    fn without_a_simulation_they_lie_where_the_document_puts_them() {
        let a = prop(1, 2.0);
        let mut stage = Stage::new(&[a]);
        stage.frame(None);
        assert_eq!(stage.ground.prop(a.number).expect("it's there").pose, a.pose);
        assert!(stage.frame(None).is_empty());
        // Until there's someone who says, and once there isn't any more.
        let on = GroundProp { pose: Pose::at(Vec3::new(5.0, 0.4, 0.0)), number: PropNumber(3), ..a };
        assert_eq!(sent(&stage.frame(Some(&[on]))), [(1, 5.0)]);
        assert_eq!(sent(&stage.frame(None)), [(1, 2.0)]);
    }

    /// As many as a world may have, at rest and all moving: placed, followed and sent on without a heap.
    #[test]
    fn every_prop_in_a_frame_allocates_nothing() {
        let row = |at: f32| -> Vec<GroundProp> {
            (0..sapphire_zone::MAX_PROPS as u64).map(|name| prop(name, name as f32 * 2.0 + at)).collect()
        };
        let places = [0.0, 0.1, 0.2].map(row);
        let mut stage = Stage::new(&places[0]);
        for there in &places {
            stage.frame(Some(there));
        }
        for there in [&places[2], &places[0], &places[1]] {
            let Stage { ecs, ground, meshes, .. } = &mut stage;
            let ((), counts) = sapphire_core::alloc::count_in_scope(|| {
                ground.place_props(|props| {
                    there.iter().for_each(|prop| props.put(prop).expect("there's room"))
                });
                meshes.follow(ecs.world_mut(), ground);
                ecs.world_mut().resource_mut::<RenderExtract>().begin();
                ecs.extract();
            });
            ecs.cleanup();
            assert_eq!(counts.allocations, 0);
        }
    }

    /// Not even the components are in the ECS, whose IDs the order of everything else drawn goes by.
    #[test]
    fn a_stage_without_any_does_nothing() {
        let mut stage = Stage::new(&[]);
        for there in [None, Some(&[][..])] {
            assert!(stage.frame(there).is_empty());
        }
        assert!(stage.ecs.world().components().component_id::<PropMesh>().is_none());
        assert!(stage.meshes.query.is_none());
    }
}
