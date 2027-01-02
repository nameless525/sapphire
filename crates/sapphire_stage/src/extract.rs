//! The simulation's side of the extract boundary (spec §4.6): render proxies as ECS data, and
//! the `Extract` systems that copy what changed into the frame's [`FramePacket`].
//!
//! - **Render proxies:** an entity draws while it has a [`RenderMesh`], and lights while it has
//!   a [`RenderLight`]. Its [`RenderTransform`] (required, identity by default) is where it draws
//!   or lights from this frame; whatever poses the entity writes it, only when it moves. An
//!   entity drawing a skinned or morphed mesh also has a [`RenderPose`], its skinning palette and
//!   morph weights, which animation writes only when they change. A zone cell's mesh and instances also
//!   have a `RenderCell`, sent with the instance, which the renderer's far line takes as one (M6 J7b).
//! - **[`RenderExtract`]** holds the packet ring, and whether the next extraction resends
//!   everything, or every pose.
//! - **[`extract_instances`]** writes instance deltas with bevy change detection: `Changed`
//!   (which includes additions) for added, re-meshed or moved instances, and
//!   `RemovedComponents` for ones that stopped drawing. An entity that didn't change adds
//!   nothing to the packet.
//! - **[`extract_lights`]** writes every light, every frame: a frame has a few dozen at most, and
//!   the renderer culls and lists them per frame anyway, so deltas would buy nothing.
//! - **[`extract_poses`]** writes the poses that changed, and those of entities that were added
//!   or changed mesh (whose outputs the renderer starts over in the bind pose). A mesh replaced
//!   in place under its handle starts its instances over too, with nothing here changing, so
//!   whoever replaces one asks for every pose again ([`RenderExtract::resend_poses`]). Their
//!   palettes and weights are copied into the packet's flat arrays, whose capacity the packet
//!   ring keeps, so a warm frame allocates nothing for them.
//!
//! Extraction must run every frame, drawn or not: `RemovedComponents` keeps removals only until
//! the second `Cleanup` after them, and the renderer must see every packet's deltas.

use std::collections::HashSet;

use sapphire_ecs::prelude::*;
use sapphire_math::{Mat4, Vec3};
use sapphire_render::{
    Beam, CellPart, FramePacket, FramePacketRing, InstanceId, LightKind, LocalLight, MeshHandle, MeshInstance,
};

use crate::bodies::RenderPose;

/// The mesh an entity draws. Adding it starts drawing; removing it (or despawning the entity)
/// stops.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
#[require(RenderTransform)]
pub struct RenderMesh(pub MeshHandle);

/// The zone cell a [`RenderMesh`] draws as part of (M6 J7b), which the renderer's far line takes as one: a
/// streamed cell's merged mesh and its instances have it, nothing else does.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RenderCell(pub CellPart);

/// A light an entity casts. Its position and spot direction are in the entity's space, placed by
/// its [`RenderTransform`]; its range is in world meters, whatever the transform's scale.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
#[require(RenderTransform)]
pub(crate) struct RenderLight(pub LocalLight);

/// A [`RenderLight`] the renderer's cap on lights never drops (M6 V3: the party's carried light): extraction writes
/// these first, and the packet's `priority_lights` counts them.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PriorityLight;

/// The beam a [`RenderLight`]'s light hangs in the air (M6 V10, `sapphire_render::beams`): its cone in the entity's
/// space, lit by the light as it is this frame (a lamp's by night) times its `strength`.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub(crate) struct RenderBeam {
    /// Along what it reaches, in the entity's space.
    pub direction: Vec3,
    /// Its half angle, radians.
    pub half_angle: f32,
    /// How wide at its light, and how far it reaches, metres.
    pub radius: f32,
    pub length: f32,
    /// How far in from its edge it fades, 0 to 1.
    pub softness: f32,
    /// Its light over its light's.
    pub strength: f32,
}

/// Where an entity draws this frame: object to world, interpolated between the last two fixed
/// steps. Written before [`extract_instances`] runs, through `set_if_neq` so an entity that
/// holds still isn't extracted again.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq)]
pub struct RenderTransform(pub Mat4);

/// The packets extraction fills, and whether the next one resends everything, or every pose.
#[derive(Resource, Debug, Default)]
pub(crate) struct RenderExtract {
    packets: FramePacketRing,
    /// Send every instance and pose on the next extraction, changed or not.
    resend: bool,
    /// The packet being extracted resends everything.
    resending: bool,
    /// Send every pose on the next extraction, changed or not.
    resend_poses: bool,
    /// The packet being extracted resends every pose.
    resending_poses: bool,
    /// The entities that never fade near the eye ([`Self::never_fades`]). Not a component: one would move them to an
    /// archetype of their own, so instances would be sent in another order and take other slots, and a glow breathes
    /// at a phase by its slot.
    unfading: HashSet<Entity>,
}

impl RenderExtract {
    /// Starts the next frame's packet, empty.
    pub(crate) fn begin(&mut self) -> &mut FramePacket {
        self.resending = std::mem::take(&mut self.resend);
        self.resending_poses = std::mem::take(&mut self.resend_poses) || self.resending;
        self.packets.begin()
    }

    /// Has the renderer never fade `entity` near the eye
    /// ([`InstanceDeltas::unfading`](sapphire_render::InstanceDeltas::unfading)), for as long as it lives: a zone's
    /// backdrop, which stands round the whole zone, its ground among it. Said before its mesh is extracted.
    pub(crate) fn never_fades(&mut self, entity: Entity) {
        self.unfading.insert(entity);
    }

    /// The packet being extracted (after [`Self::begin`]) or last extracted.
    pub(crate) fn packet(&self) -> &FramePacket {
        self.packets.current()
    }

    pub(crate) fn packet_mut(&mut self) -> &mut FramePacket {
        self.packets.current_mut()
    }

    /// Makes the next extraction send every instance: for a renderer that starts empty, such
    /// as one rebuilt after GPU device loss.
    pub(crate) fn resend_all(&mut self) {
        self.resend = true;
    }

    /// Makes the next extraction send every pose, and no instance that didn't change: for a mesh
    /// replaced in place, whose instances the renderer keeps and starts over in their bind pose
    /// (`Renderer::update_mesh`).
    pub(crate) fn resend_poses(&mut self) {
        self.resend_poses = true;
    }
}

/// The packet's instance ID for an entity: its bits, unique among live entities.
pub(crate) fn instance_id(entity: Entity) -> InstanceId {
    InstanceId(entity.to_bits())
}

/// A render proxy as extraction reads it.
type Proxy<'a> = (Entity, &'a RenderMesh, &'a RenderTransform, Option<&'a RenderCell>);

/// Proxies added since extraction last ran, or whose mesh, transform or cell changed.
type Touched = Or<(Changed<RenderMesh>, Changed<RenderTransform>, Changed<RenderCell>)>;

/// Writes this frame's instance deltas. Runs in `Extract`.
pub(crate) fn extract_instances(
    mut extract: ResMut<'_, RenderExtract>,
    changed: Query<'_, '_, Proxy<'_>, Touched>,
    all: Query<'_, '_, Proxy<'_>>,
    meshes: Query<'_, '_, (), With<RenderMesh>>,
    entities: Query<'_, '_, ()>,
    mut removed_meshes: RemovedComponents<'_, '_, RenderMesh>,
    mut removed_transforms: RemovedComponents<'_, '_, RenderTransform>,
) {
    let resend = extract.resending;
    let RenderExtract { packets, unfading, .. } = &mut *extract;
    let deltas = &mut packets.current_mut().instances;
    // An entity that lost only its transform stops drawing too. Despawns remove both
    // components, so the mesh's removal alone reports them.
    let lost_transform = removed_transforms.read().filter(|&entity| meshes.contains(entity));
    deltas.removed.extend(removed_meshes.read().chain(lost_transform).map(instance_id));
    if !deltas.removed.is_empty() {
        unfading.retain(|&entity| entities.contains(entity));
    }

    // An instance's cell, and that it never fades, go with it each time it's sent: those hold still, so that's once.
    let mut send = |(entity, mesh, transform, cell): Proxy<'_>| {
        let id = instance_id(entity);
        deltas.changed.push(MeshInstance { id, mesh: mesh.0, transform: transform.0 });
        if let Some(cell) = cell {
            deltas.cells.push((id, cell.0));
        }
        if unfading.contains(&entity) {
            deltas.unfading.push(id);
        }
    };
    if resend {
        all.iter().for_each(&mut send);
    } else {
        changed.iter().for_each(&mut send);
    }
}

/// Writes this frame's lights, the priority lights first ([`PriorityLight`]), and the beams of those that have one
/// (M6 V10), each part in query order. Runs in `Extract`.
pub(crate) fn extract_lights(
    mut extract: ResMut<'_, RenderExtract>,
    priority: Query<'_, '_, (&RenderLight, &RenderTransform), With<PriorityLight>>,
    lights: Query<'_, '_, (&RenderLight, &RenderTransform, Option<&RenderBeam>), Without<PriorityLight>>,
) {
    let packet = extract.packet_mut();
    // Only what this query adds, ahead of any light written before extraction, which the cap may drop.
    let before = packet.lights.len();
    packet.lights.extend(priority.iter().map(|(light, transform)| place(light.0, transform.0)));
    let added = packet.lights.len() - before;
    packet.lights.rotate_right(added);
    packet.priority_lights = added as u32;
    for (light, transform, beam) in &lights {
        let light = place(light.0, transform.0);
        packet.lights.push(light);
        if let Some(beam) = beam {
            packet.beams.push(Beam {
                position: light.position,
                direction: transform.0.transform_vector3(beam.direction),
                half_angle: beam.half_angle,
                radius: beam.radius,
                length: beam.length,
                softness: beam.softness,
                light: light.color.max(Vec3::ZERO) * light.intensity * beam.strength,
            });
        }
    }
}

/// A posed render proxy as extraction reads it.
type Posed<'a> = (Entity, &'a RenderPose);

/// Poses that changed, or whose entity was added, changed mesh or got its transform back: the
/// renderer starts a new instance, or a new mesh, in its bind pose.
type Reposed = (
    With<RenderMesh>,
    With<RenderTransform>,
    Or<(Changed<RenderPose>, Changed<RenderMesh>, Added<RenderTransform>)>,
);

/// Writes this frame's poses. Runs in `Extract`, after the poses are written.
pub(crate) fn extract_poses(
    mut extract: ResMut<'_, RenderExtract>,
    changed: Query<'_, '_, Posed<'_>, Reposed>,
    all: Query<'_, '_, Posed<'_>, (With<RenderMesh>, With<RenderTransform>)>,
) {
    let resend = extract.resending_poses;
    let packet = extract.packet_mut();
    let mut push = |(entity, pose): Posed<'_>| {
        packet.push_skinned(
            instance_id(entity),
            pose.palette().iter().copied(),
            pose.morph_weights().iter().copied(),
        );
    };
    if resend {
        all.iter().for_each(&mut push);
    } else {
        changed.iter().for_each(&mut push);
    }
}

/// `light` from an entity at `transform`.
fn place(light: LocalLight, transform: Mat4) -> LocalLight {
    let kind = match light.kind {
        LightKind::Point => LightKind::Point,
        LightKind::Spot { direction, inner_angle, outer_angle, shadow } => LightKind::Spot {
            direction: transform.transform_vector3(direction),
            inner_angle,
            outer_angle,
            shadow,
        },
    };
    LocalLight { position: transform.transform_point3(light.position), kind, ..light }
}

#[cfg(test)]
mod tests {
    use sapphire_math::Vec3;
    use sapphire_render::InstanceDeltas;

    use sapphire_math::Affine3A;

    use super::*;

    fn mesh(index: u32) -> RenderMesh {
        RenderMesh(MeshHandle::from_raw(index))
    }

    fn at(x: f32) -> RenderTransform {
        RenderTransform(Mat4::from_translation(Vec3::new(x, 0.0, 0.0)))
    }

    /// An ECS with just extraction, as the scene runs it each frame.
    fn ecs() -> Ecs {
        let mut ecs = Ecs::new();
        ecs.world_mut().insert_resource(RenderExtract::default());
        ecs.add_systems(Extract, (extract_instances, extract_lights, extract_poses).chain());
        ecs.startup();
        ecs
    }

    /// Runs one frame's extraction and returns its deltas.
    fn frame(ecs: &mut Ecs) -> InstanceDeltas {
        ecs.world_mut().resource_mut::<RenderExtract>().begin();
        ecs.extract();
        let deltas = ecs.world().resource::<RenderExtract>().packet().instances.clone();
        ecs.cleanup();
        deltas
    }

    /// The changed instances' IDs, sorted.
    fn ids(deltas: &InstanceDeltas) -> Vec<InstanceId> {
        sorted(deltas.changed.iter().map(|instance| instance.id))
    }

    fn sorted(ids: impl IntoIterator<Item = InstanceId>) -> Vec<InstanceId> {
        let mut ids: Vec<_> = ids.into_iter().collect();
        ids.sort();
        ids
    }

    fn find(deltas: &InstanceDeltas, id: InstanceId) -> MeshInstance {
        *deltas.changed.iter().find(|instance| instance.id == id).expect("extracted")
    }

    /// A zone cell's instance sends its cell with it (M6 J7b), each time it's sent and only then; an entity of no
    /// cell sends none, and a cell given to one drawing already sends it again.
    #[test]
    fn a_cells_instances_send_their_cell_with_them() {
        let mut ecs = ecs();
        let world = ecs.world_mut();
        let part = |cell| RenderCell(CellPart { cell, proxy: false });
        let a = world.spawn((mesh(0), at(1.0), part(7))).id();
        let b = world.spawn((mesh(0), at(2.0))).id();
        let [a_id, b_id] = [a, b].map(instance_id);
        let added = frame(&mut ecs);
        assert_eq!(ids(&added), sorted([a_id, b_id]));
        assert_eq!(added.cells, [(a_id, CellPart { cell: 7, proxy: false })]);
        assert!(frame(&mut ecs).is_empty());
        ecs.world_mut().entity_mut(b).insert(part(3));
        let joined = frame(&mut ecs);
        assert_eq!(
            (ids(&joined), joined.cells),
            (vec![b_id], vec![(b_id, CellPart { cell: 3, proxy: false })])
        );
        ecs.world_mut().resource_mut::<RenderExtract>().resend_all();
        assert_eq!(frame(&mut ecs).cells.len(), 2, "a resend sends every cell");
    }

    /// A backdrop's instance says it never fades each time it's sent, and nothing else does; it's sent where it would
    /// be if it did fade, since a glow breathes by its slot.
    #[test]
    fn a_backdrops_instances_never_fade() {
        let mut ecs = ecs();
        let world = ecs.world_mut();
        let all = [1.0, 2.0, 3.0].map(|x| world.spawn((mesh(0), at(x))).id());
        world.resource_mut::<RenderExtract>().never_fades(all[1]);
        let (sent, ground) = (frame(&mut ecs), instance_id(all[1]));
        assert_eq!(sent.unfading, [ground]);
        let order: Vec<InstanceId> = sent.changed.iter().map(|instance| instance.id).collect();
        assert_eq!(order, all.map(instance_id));
        assert!(frame(&mut ecs).is_empty());
        ecs.world_mut().resource_mut::<RenderExtract>().resend_all();
        assert_eq!(frame(&mut ecs).unfading, [ground], "a renderer made again hears it too");
        ecs.world_mut().despawn(all[1]);
        let _ = frame(&mut ecs);
        assert!(ecs.world().resource::<RenderExtract>().unfading.is_empty(), "nothing's kept of what's gone");
    }

    #[test]
    fn change_detection_extracts_only_what_changed() {
        let mut ecs = ecs();
        let world = ecs.world_mut();
        let a = world.spawn((mesh(0), at(1.0))).id();
        let b = world.spawn(mesh(0)).id();
        let c = world.spawn((mesh(1), at(3.0))).id();
        // Never drawn: a transform alone is not a render proxy.
        world.spawn(at(9.0));
        let [a_id, b_id, c_id] = [a, b, c].map(instance_id);

        let added = frame(&mut ecs);
        assert_eq!(ids(&added), sorted([a_id, b_id, c_id]));
        assert_eq!(
            find(&added, b_id).transform,
            Mat4::IDENTITY,
            "the transform is required, identity by default"
        );
        assert_eq!(find(&added, c_id).mesh, MeshHandle::from_raw(1));
        assert!(added.removed.is_empty());

        assert!(frame(&mut ecs).is_empty(), "unchanged entities produce nothing");

        // Moving one entity extracts only it; rewriting an equal value through set_if_neq
        // doesn't count as a change.
        ecs.world_mut().get_mut::<RenderTransform>(a).expect("a").set_if_neq(at(2.0));
        ecs.world_mut().get_mut::<RenderTransform>(c).expect("c").set_if_neq(at(3.0));
        let moved = frame(&mut ecs);
        assert_eq!(ids(&moved), [a_id]);
        assert_eq!(moved.changed[0].transform, at(2.0).0);

        // A new mesh is a change too.
        ecs.world_mut().entity_mut(c).insert(mesh(2));
        let remeshed = frame(&mut ecs);
        assert_eq!(ids(&remeshed), [c_id]);
        assert_eq!(remeshed.changed[0].mesh, MeshHandle::from_raw(2));

        // Despawning reports one removal; so does losing either proxy component.
        ecs.world_mut().despawn(b);
        ecs.world_mut().entity_mut(c).remove::<RenderTransform>();
        let removed = frame(&mut ecs);
        assert!(removed.changed.is_empty());
        assert_eq!(removed.removed, [b_id, c_id]);
        ecs.world_mut().entity_mut(a).remove::<RenderMesh>();
        assert_eq!(frame(&mut ecs).removed, [a_id]);
        assert!(frame(&mut ecs).is_empty(), "removals are reported once");

        // Drawing again is an addition.
        ecs.world_mut().entity_mut(a).insert(mesh(0));
        assert_eq!(ids(&frame(&mut ecs)), [a_id]);
    }

    #[test]
    fn lights_are_placed_by_their_transform_every_frame() {
        let mut ecs = ecs();
        let spot = LocalLight {
            position: Vec3::new(0.0, 1.0, 0.0),
            color: Vec3::new(1.0, 0.5, 0.2),
            intensity: 2.0,
            range: 3.0,
            kind: LightKind::Spot {
                direction: Vec3::NEG_Y,
                inner_angle: 0.2,
                outer_angle: 0.4,
                shadow: false,
            },
        };
        let point = LocalLight { kind: LightKind::Point, ..spot };
        let world = ecs.world_mut();
        // Turned a quarter around Z and moved: the spot then points along +X.
        let turned = Mat4::from_rotation_translation(
            sapphire_math::Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            Vec3::new(5.0, 0.0, 0.0),
        );
        world.spawn((RenderLight(spot), RenderTransform(turned)));
        world.spawn(RenderLight(point));

        let lights = |ecs: &mut Ecs| {
            ecs.world_mut().resource_mut::<RenderExtract>().begin();
            ecs.extract();
            let lights = ecs.world().resource::<RenderExtract>().packet().lights.clone();
            ecs.cleanup();
            lights
        };
        let first = lights(&mut ecs);
        assert_eq!(first.len(), 2);
        assert_eq!(first[1], point, "an identity transform by default");
        let LightKind::Spot { direction, .. } = first[0].kind else { panic!("a spot") };
        assert!((first[0].position - Vec3::new(4.0, 0.0, 0.0)).length() < 1e-5);
        assert!((direction - Vec3::X).length() < 1e-5);
        assert_eq!((first[0].range, first[0].intensity, first[0].color), (3.0, 2.0, spot.color));
        assert_eq!(lights(&mut ecs), first, "unchanged lights are still sent every frame");
        // A priority light (M6 V3) comes first, counted, whenever it was spawned.
        let carried = LocalLight { position: Vec3::new(9.0, 1.0, 0.0), ..point };
        ecs.world_mut().spawn((RenderLight(carried), PriorityLight));
        ecs.world_mut().resource_mut::<RenderExtract>().begin();
        ecs.extract();
        let packet = ecs.world().resource::<RenderExtract>().packet();
        assert_eq!((packet.lights.len(), packet.priority_lights, packet.lights[0]), (3, 1, carried));
        ecs.cleanup();
        // A light written before extraction is no priority one, and goes after them.
        ecs.world_mut().resource_mut::<RenderExtract>().begin();
        ecs.world_mut().resource_mut::<RenderExtract>().packet_mut().lights.push(point);
        ecs.extract();
        let packet = ecs.world().resource::<RenderExtract>().packet();
        assert_eq!((packet.lights.len(), packet.priority_lights), (4, 1));
        assert_eq!((packet.lights[0], packet.lights[1]), (carried, point));
        ecs.cleanup();
    }

    /// A light's beam (M6 V10) goes into the frame placed as its light and lit as it is this frame, its strength
    /// over the light's colour and intensity; a light without one adds none.
    #[test]
    fn a_beam_is_placed_and_lit_as_its_light() {
        let mut ecs = ecs();
        let spot = LocalLight {
            position: Vec3::ZERO,
            color: Vec3::new(1.0, 0.5, 0.25),
            intensity: 4.0,
            range: 6.0,
            kind: LightKind::Spot {
                direction: Vec3::NEG_Y,
                inner_angle: 0.3,
                outer_angle: 0.5,
                shadow: false,
            },
        };
        let beam = RenderBeam {
            direction: Vec3::NEG_Y,
            half_angle: 0.5,
            radius: 0.1,
            length: 4.0,
            softness: 0.6,
            strength: 0.5,
        };
        let turned = Mat4::from_rotation_translation(
            sapphire_math::Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            Vec3::new(5.0, 3.0, 0.0),
        );
        let world = ecs.world_mut();
        world.spawn((RenderLight(spot), RenderTransform(turned), beam));
        world.spawn(RenderLight(LocalLight { kind: LightKind::Point, ..spot }));
        ecs.world_mut().resource_mut::<RenderExtract>().begin();
        ecs.extract();
        let packet = ecs.world().resource::<RenderExtract>().packet();
        assert_eq!(packet.lights.len(), 2);
        let [drawn] = packet.beams.as_slice() else { panic!("one beam: {:?}", packet.beams) };
        assert!((drawn.position - Vec3::new(5.0, 3.0, 0.0)).length() < 1e-5);
        assert!((drawn.direction - Vec3::X).length() < 1e-5, "turned with its light");
        assert_eq!(drawn.light, Vec3::new(2.0, 1.0, 0.5), "colour × intensity × strength");
        assert_eq!((drawn.half_angle, drawn.radius, drawn.length, drawn.softness), (0.5, 0.1, 4.0, 0.6));
    }

    /// Runs one frame's extraction and returns its poses: instance, palette and weights.
    fn poses(ecs: &mut Ecs) -> Vec<(InstanceId, Vec<Affine3A>, Vec<f32>)> {
        ecs.world_mut().resource_mut::<RenderExtract>().begin();
        ecs.extract();
        let packet = ecs.world().resource::<RenderExtract>().packet();
        let poses = packet
            .skinned
            .iter()
            .map(|skinned| {
                let palette = packet.palette(skinned).expect("in range").to_vec();
                (skinned.id, palette, packet.morph_weights(skinned).expect("in range").to_vec())
            })
            .collect();
        ecs.cleanup();
        poses
    }

    #[test]
    fn poses_are_extracted_when_they_change_or_their_instance_starts_over() {
        let mut ecs = ecs();
        let lifted = Affine3A::from_translation(Vec3::Y);
        let pose = RenderPose::new(vec![Affine3A::IDENTITY, lifted], vec![0.25]);
        let posed = ecs.world_mut().spawn((mesh(0), RenderTransform::default(), pose.clone())).id();
        // Not drawn: a pose alone is not a render proxy.
        ecs.world_mut().spawn(pose.clone());
        let id = instance_id(posed);

        assert_eq!(poses(&mut ecs), [(id, pose.palette().to_vec(), vec![0.25])], "added");
        assert!(poses(&mut ecs).is_empty(), "a pose that holds still is sent once");

        ecs.world_mut().get_mut::<RenderPose>(posed).expect("posed").copy_from(pose.palette(), &[0.5]);
        assert_eq!(poses(&mut ecs)[0].2, [0.5]);
        // A new mesh starts its outputs over, so the pose is sent again.
        ecs.world_mut().entity_mut(posed).insert(mesh(1));
        assert_eq!(poses(&mut ecs).len(), 1);
        assert!(poses(&mut ecs).is_empty());

        ecs.world_mut().resource_mut::<RenderExtract>().resend_all();
        assert_eq!(poses(&mut ecs).len(), 1, "resent to a renderer that starts over");
        assert!(poses(&mut ecs).is_empty());

        // Losing the transform stops the instance; getting it back starts it over.
        ecs.world_mut().entity_mut(posed).remove::<RenderTransform>();
        assert!(poses(&mut ecs).is_empty());
        ecs.world_mut().resource_mut::<RenderExtract>().resend_all();
        assert!(poses(&mut ecs).is_empty(), "no pose for an absent instance, even on full resend");
        ecs.world_mut().resource_mut::<RenderExtract>().resend_poses();
        assert!(poses(&mut ecs).is_empty(), "or on pose resend");
        ecs.world_mut().get_mut::<RenderPose>(posed).expect("posed").copy_from(pose.palette(), &[0.75]);
        assert!(poses(&mut ecs).is_empty(), "changing a rootless pose cannot draw it");
        ecs.world_mut().entity_mut(posed).insert(RenderTransform::default());
        assert_eq!(poses(&mut ecs).len(), 1);
    }

    /// Review RC-1: a mesh replaced in place keeps its entity and handle, so nothing changes here,
    /// yet the renderer starts its instances over in their bind pose.
    #[test]
    fn a_pose_resend_sends_each_pose_once_and_no_instance() {
        let mut ecs = ecs();
        let pose = RenderPose::new(vec![Affine3A::IDENTITY], vec![0.25]);
        let posed = instance_id(ecs.world_mut().spawn((mesh(0), at(1.0), pose.clone())).id());
        let still = ecs.world_mut().spawn((mesh(1), at(2.0))).id();
        // Not drawn: a pose alone is not a render proxy, whatever is resent.
        ecs.world_mut().spawn(pose.clone());
        assert_eq!(poses(&mut ecs).len(), 1);
        assert!(poses(&mut ecs).is_empty(), "a pose that holds still is sent once");

        ecs.world_mut().resource_mut::<RenderExtract>().resend_poses();
        ecs.world_mut().resource_mut::<RenderExtract>().begin();
        ecs.extract();
        let packet = ecs.world().resource::<RenderExtract>().packet();
        let sent: Vec<_> = packet.skinned.iter().map(|skinned| skinned.id).collect();
        assert_eq!(sent, [posed], "the pose is sent again");
        assert!(packet.instances.is_empty(), "and no instance");
        ecs.cleanup();
        assert!(poses(&mut ecs).is_empty(), "then back to changes only");

        // A resend takes in what changed in the frame it goes out in, once.
        ecs.world_mut().get_mut::<RenderTransform>(still).expect("still").set_if_neq(at(3.0));
        ecs.world_mut().resource_mut::<RenderExtract>().resend_poses();
        assert_eq!(ids(&frame(&mut ecs)), [instance_id(still)]);
    }

    #[test]
    fn resend_extracts_every_instance_once() {
        let mut ecs = ecs();
        let world = ecs.world_mut();
        let all: Vec<_> = (0..3).map(|i| instance_id(world.spawn((mesh(0), at(i as f32))).id())).collect();
        frame(&mut ecs);
        assert!(frame(&mut ecs).is_empty());

        ecs.world_mut().resource_mut::<RenderExtract>().resend_all();
        assert_eq!(ids(&frame(&mut ecs)), sorted(all));
        assert!(frame(&mut ecs).is_empty(), "then back to changes only");
    }
}
