//! The studio (the sandbox's `--stage floor|pillar|plinth`, M1 R4): a floor under the character and an
//! environment caster beside it, generated in code like the swatches and the stalk, so the sandbox
//! has shadows to look at in a controlled frame: a character's contact shadow on the ground, an
//! environment shadow across a character and over faces. The courtyard (`--environment`, W4)
//! shows them in a world.
//!
//! - **The pedestal splits off.** The sample mannequin stands on a pedestal that is part of its
//!   own mesh, and a character never receives its own shadow, so its feet's contact shadow
//!   couldn't fall on it. In the studio the character draws the mannequin without its pedestal
//!   (its `Pedestal` material slot's submeshes left out, the streams as cooked, so the figure
//!   draws exactly as before), and the pedestal is an environment instance of its own, at rest
//!   while the figure turns: it receives the character's contact shadow, and casts its own.
//! - **The floor**, [`FLOOR_SIZE`] meters square, at the pedestal's foot.
//! - **A plinth** (`plinth`, M1 W5) in place of the pedestal: a box of the pedestal's size in the
//!   pillar's stone, an environment material, so the character stands on the world's ground and
//!   the environment's capsule AO gathers around its feet, as it does where characters walk.
//! - **A pillar** (`pillar`), a square stone post standing on the floor toward the key light
//!   from the subject (the character, or the face rig with `--faces`), sized so its shadow falls
//!   across it: on the character from its feet to its chest, so the edge crosses its body; over
//!   every head of the face rig, from far enough away to stay out of the rig's view.
//! - **Placed once,** for the key light at the hour the scene starts (`--time-of-day`): a running
//!   day moves the sun, and the shadows with it. A new version of the character (hot reload) replaces
//!   the figure and the pedestal under their handles ([`CharacterCopies`]) and stands the pieces where
//!   its bounds now say, for that same key light.
//! - **Materials:** the environment family (W4), a warm floor and grey stone with a soft wrap and
//!   no highlight, so shadows on them keep time of day's tint. The pedestal keeps the
//!   mannequin's anime character material: an environment instance drawn with that family.

use sapphire_assets::material::{EnvironmentMaterial, Material, Terminator};
use sapphire_assets::mesh::{
    Bounds, MaterialSlot, Mesh, PositionFormat, Submesh, VERTEX_COLOR_NEUTRAL, Vertex, VertexFlags,
};
use sapphire_assets::texture::Swizzle;
use sapphire_assets::{AssetId, UploadError};
use sapphire_math::{Mat4, Quat, Vec3};
use sapphire_platform::AppInitError;
use sapphire_render::{MaterialHandle, MeshHandle, Renderer};

/// The floor's side, in meters: long sunset shadows stay on it.
pub(crate) const FLOOR_SIZE: f32 = 64.0;
/// The material slot of the sample mannequin's pedestal (`sapphire_pipeline`'s samples).
const PEDESTAL_SLOT: &str = "Pedestal";

/// What the studio holds besides the floor and the pedestal (`--stage`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StudioLayout {
    Floor,
    Pillar,
    /// The floor, with the pedestal in stone (M1 W5).
    Plinth,
}

impl StudioLayout {
    /// The layout `--stage` names.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "floor" => Some(Self::Floor),
            "pillar" => Some(Self::Pillar),
            "plinth" => Some(Self::Plinth),
            _ => None,
        }
    }
}

/// A studio piece's mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Piece {
    Floor,
    Pillar,
    Pedestal,
    /// The pillar's box, sized and placed as the pedestal.
    Plinth,
}

/// The studio's meshes on a renderer: its own, and the character split from its pedestal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StudioMeshes {
    pub(crate) floor: MeshHandle,
    pub(crate) pillar: MeshHandle,
    /// The character without its pedestal, which the turntable draws in the studio.
    pub(crate) figure: MeshHandle,
    /// The pedestal alone, and its object-space bounds; `None` for a character without one.
    pub(crate) pedestal: Option<(MeshHandle, Bounds)>,
}

impl StudioMeshes {
    /// The mesh `piece` draws; a pedestal piece exists only with a pedestal mesh.
    pub(crate) fn get(&self, piece: Piece) -> MeshHandle {
        match piece {
            Piece::Floor => self.floor,
            Piece::Pillar | Piece::Plinth => self.pillar,
            Piece::Pedestal => self.pedestal.expect("a pedestal piece is placed only with a pedestal").0,
        }
    }
}

/// What a renderer draws that was made from the character's mesh, and so doesn't follow a new version
/// of it by itself, where the character's own handle does. Kept per renderer, as what it holds is.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CharacterCopies {
    /// The studio's figure and pedestal, with `--stage`.
    pub(crate) studio: Option<StudioMeshes>,
    /// The rim rig's figure, with `--rim-rig`.
    pub(crate) rim_figure: Option<MeshHandle>,
}

/// A replacement owns temporary meshes until the caller adopts all of them together.
pub(crate) struct PreparedCopies {
    copies: CharacterCopies,
    meshes: Vec<(Option<MeshHandle>, MeshHandle)>,
    retire: Option<MeshHandle>,
}

impl PreparedCopies {
    pub(crate) fn discard(self, renderer: &mut Renderer) {
        for (_, mesh) in self.meshes {
            renderer.free_mesh(mesh);
        }
    }

    pub(crate) fn adoptions(&self) -> impl Iterator<Item = (MeshHandle, MeshHandle)> + '_ {
        self.meshes.iter().filter_map(|&(target, prepared)| target.map(|target| (target, prepared)))
    }

    /// All adoptions have succeeded, so the temporary handles now hold retired old records.
    pub(crate) fn commit(self, copies: &mut CharacterCopies, renderer: &mut Renderer) {
        if let Some(mesh) = self.retire {
            renderer.free_mesh(mesh);
        }
        *copies = self.copies;
    }
}

impl CharacterCopies {
    /// Prepares every derived copy without changing its current handles or records. Conversion
    /// and upload failures discard the temporary copies; publication is one renderer adoption.
    pub(crate) fn prepare_character(
        &self,
        character: &mut Mesh,
        materials: impl Fn(AssetId) -> Option<MaterialHandle> + Copy,
        renderer: &mut Renderer,
    ) -> Result<PreparedCopies, UploadError> {
        let mut prepared = PreparedCopies { copies: *self, meshes: Vec::new(), retire: None };
        if self.studio.is_none() && self.rim_figure.is_none() {
            return Ok(prepared);
        }
        let (figure, pedestal) = split_pedestal(character, self.studio.is_some(), Mesh::to_cooked)?;
        let figure = Mesh::read(&figure)?;
        let pedestal = pedestal
            .as_ref()
            .map(|(bytes, bounds)| Ok::<_, UploadError>((Mesh::read(bytes)?, *bounds)))
            .transpose()?;
        let result = (|| {
            if let Some(target) = self.rim_figure {
                let mesh = renderer.upload_mesh_with_slots(figure, materials)?;
                prepared.meshes.push((Some(target), mesh));
            }
            if let Some(studio) = &mut prepared.copies.studio {
                let mesh = renderer.upload_mesh_with_slots(figure, materials)?;
                prepared.meshes.push((Some(studio.figure), mesh));
                studio.pedestal = match (studio.pedestal, pedestal) {
                    (old, Some((mesh, bounds))) => {
                        let uploaded = renderer.upload_mesh_with_slots(mesh, materials)?;
                        let target = old.map(|(target, _)| target);
                        prepared.meshes.push((target, uploaded));
                        let handle = target.unwrap_or(uploaded);
                        Some((handle, bounds))
                    }
                    (Some((old, _)), None) => {
                        prepared.retire = Some(old);
                        None
                    }
                    (None, None) => None,
                };
            }
            Ok::<_, UploadError>(())
        })();
        match result {
            Ok(()) => Ok(prepared),
            Err(error) => {
                prepared.discard(renderer);
                Err(error)
            }
        }
    }
}

/// What the studio is built around: where its subject stands, and how the pillar's shadow covers
/// it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Subject {
    /// The point on the floor below the subject's middle.
    pub(crate) base: Vec3,
    /// The height (world space) the pillar's shadow covers the subject up to.
    pub(crate) shade_height: f32,
    /// How far from the subject the pillar stands.
    pub(crate) pillar_distance: f32,
    pub(crate) pillar_width: f32,
}

/// Uploads the floor and the pillar, each with its embedded material, and the `character`
/// split from its pedestal (see the module docs).
pub(crate) fn upload_studio(
    renderer: &mut Renderer,
    character: &mut Mesh,
) -> Result<StudioMeshes, AppInitError> {
    let floor = upload(renderer, &floor_mesh())?;
    let pillar = upload(renderer, &pillar_mesh())?;
    let (figure, pedestal) = split_pedestal(character, true, |part| upload(renderer, part))?;
    Ok(StudioMeshes { floor, pillar, figure, pedestal })
}

/// Uploads the `character` without its pedestal: the studio's figure, and the rim rig's
/// (`crate::rims`).
pub(crate) fn upload_figure(
    renderer: &mut Renderer,
    character: &mut Mesh,
) -> Result<MeshHandle, AppInitError> {
    Ok(split_pedestal(character, false, |part| upload(renderer, part))?.0)
}

/// Uploads the pillar's stone box alone, for whatever else wants a block of the studio's stone
/// (`crate::ik`).
pub fn upload_block(renderer: &mut Renderer) -> Result<MeshHandle, AppInitError> {
    upload(renderer, &pillar_mesh())
}

/// Uploads `mesh` with its embedded materials, as cooked.
pub(crate) fn upload(renderer: &mut Renderer, mesh: &Mesh) -> Result<MeshHandle, AppInitError> {
    let bytes = mesh.to_cooked().map_err(AppInitError::msg)?;
    let mesh = Mesh::read(&bytes)?;
    let materials = renderer.upload_embedded_materials(mesh)?;
    Ok(renderer.upload_mesh(mesh, &materials)?)
}

/// The object-space bounds of the vertices `mesh`'s first LOD draws: a part split by
/// [`split_pedestal`] keeps the whole mesh's streams, and with them their bounds.
fn drawn_bounds(mesh: &Mesh) -> Bounds {
    let drawn = mesh.lods[0].submeshes.iter().flat_map(|submesh| {
        let first = submesh.first_index as usize;
        mesh.indices[first..first + submesh.index_count as usize].iter()
    });
    Bounds::enclosing(drawn.filter_map(|&index| Some(mesh.streams.vertex(index as usize)?.position)))
}

/// The figure and its optional pedestal with the bounds used to place it.
type StudioParts<T> = (T, Option<(T, Bounds)>);

/// Visit the figure and, if wanted, its pedestal. Both use the original geometry. Only the draw
/// lists are copied, and the complete lists go back even when cooking or uploading fails.
fn split_pedestal<T, E>(
    mesh: &mut Mesh,
    include_pedestal: bool,
    mut visit: impl FnMut(&Mesh) -> Result<T, E>,
) -> Result<StudioParts<T>, E> {
    let Some(slot) = mesh.materials.iter().position(|slot| slot.name == PEDESTAL_SLOT) else {
        return Ok((visit(mesh)?, None));
    };
    let slot = slot as u32;
    let scratch = mesh.lods.clone();
    let original = std::mem::replace(&mut mesh.lods, scratch);
    for lod in &mut mesh.lods {
        lod.submeshes.retain(|submesh| submesh.material != slot);
    }
    let result = visit(mesh).and_then(|figure| {
        if !include_pedestal {
            return Ok((figure, None));
        }
        for (lod, all) in mesh.lods.iter_mut().zip(&original) {
            lod.submeshes.clear();
            lod.submeshes.extend(all.submeshes.iter().filter(|submesh| submesh.material == slot));
        }
        Ok((figure, Some((visit(mesh)?, drawn_bounds(mesh)))))
    });
    mesh.lods = original;
    result
}

/// Where each piece of `layout` stands around `subject`, for a key light toward `toward_light`:
/// the floor first, then the pedestal or the plinth (with `pedestal`, the pedestal's bounds),
/// then the pillar.
pub(crate) fn placements(
    layout: StudioLayout,
    subject: &Subject,
    pedestal: Option<Bounds>,
    toward_light: Vec3,
) -> Vec<(Piece, Mat4)> {
    let floor = subject.base.y;
    let mut pieces = vec![(
        Piece::Floor,
        Mat4::from_scale_rotation_translation(
            Vec3::new(FLOOR_SIZE, 1.0, FLOOR_SIZE),
            Quat::IDENTITY,
            Vec3::new(subject.base.x, floor, subject.base.z),
        ),
    )];
    match (pedestal, layout) {
        (Some(bounds), StudioLayout::Plinth) => {
            // The pillar's unit box stands on its base's middle.
            let (min, max) = (Vec3::from(bounds.min), Vec3::from(bounds.max));
            let base = Vec3::new(0.5 * (min.x + max.x), min.y, 0.5 * (min.z + max.z));
            pieces.push((
                Piece::Plinth,
                Mat4::from_scale_rotation_translation(max - min, Quat::IDENTITY, base),
            ));
        }
        (Some(_), _) => pieces.push((Piece::Pedestal, Mat4::IDENTITY)),
        (None, _) => {}
    }
    // The light's direction across the floor, and how fast its rays climb per meter across it.
    let toward = toward_light.normalize_or(Vec3::Y);
    let level = Vec3::new(toward.x, 0.0, toward.z);
    let across = level.normalize_or(Vec3::Z);
    let climb = (toward.y / level.length().max(1e-3)).max(0.0);
    if layout == StudioLayout::Pillar {
        // A ray from the subject at the shade height toward the light passes the pillar's top:
        // everything below it is in the pillar's shadow.
        let distance = subject.pillar_distance;
        let height = (subject.shade_height - floor + distance * climb).clamp(0.5, 24.0);
        let width = subject.pillar_width;
        let at = subject.base + across * distance;
        let place = Vec3::new(at.x, floor, at.z);
        let size = Vec3::new(width, height, width);
        pieces.push((Piece::Pillar, Mat4::from_scale_rotation_translation(size, Quat::IDENTITY, place)));
    }
    pieces
}

/// A square of side 1 at the origin, facing up: the floor before its placement's scale.
fn floor_geometry() -> (Vec<Vertex>, Vec<u32>) {
    let vertices = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)]
        .into_iter()
        .map(|(x, z)| vertex([x, 0.0, z], [0.0, 1.0, 0.0], [x + 0.5, z + 0.5]))
        .collect();
    (vertices, vec![0, 2, 1, 0, 3, 2])
}

/// The studio's stone in `base_color`: a soft wrap, a narrow terminator widening with distance,
/// and no highlight.
fn stone(base_color: [f32; 3]) -> EnvironmentMaterial {
    EnvironmentMaterial {
        base_color: [base_color[0], base_color[1], base_color[2], 1.0],
        roughness: 0.9,
        specular_clamp: 0.0,
        wrap: 0.3,
        terminator: Terminator { width: 0.04, growth: 0.006, band: None },
        ..EnvironmentMaterial::default()
    }
}

/// The floor's mesh: its geometry in a warm stone.
fn floor_mesh() -> Mesh {
    let (vertices, indices) = floor_geometry();
    mesh("floor", &vertices, indices, &stone([0.62, 0.58, 0.5]))
}

/// A box of 1 × 1 × 1 standing on the origin, with hard edges: a pillar before its placement's
/// scale.
fn pillar_geometry() -> (Vec<Vertex>, Vec<u32>) {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    // Each face: its normal and two axes spanning it, counter-clockwise seen from outside.
    let faces = [
        (Vec3::X, Vec3::NEG_Z, Vec3::Y),
        (Vec3::NEG_X, Vec3::Z, Vec3::Y),
        (Vec3::Y, Vec3::X, Vec3::NEG_Z),
        (Vec3::NEG_Y, Vec3::X, Vec3::Z),
        (Vec3::Z, Vec3::X, Vec3::Y),
        (Vec3::NEG_Z, Vec3::NEG_X, Vec3::Y),
    ];
    for (normal, u, v) in faces {
        let first = vertices.len() as u32;
        for (a, b) in [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
            let p = normal * 0.5 + u * a + v * b + Vec3::new(0.0, 0.5, 0.0);
            vertices.push(vertex(p.to_array(), normal.to_array(), [a + 0.5, 0.5 - b]));
        }
        indices.extend([first, first + 1, first + 2, first, first + 2, first + 3]);
    }
    (vertices, indices)
}

/// The pillar's mesh: its geometry in grey stone.
fn pillar_mesh() -> Mesh {
    let (vertices, indices) = pillar_geometry();
    mesh("pillar", &vertices, indices, &stone([0.55, 0.55, 0.58]))
}

fn vertex(position: [f32; 3], normal: [f32; 3], uv: [f32; 2]) -> Vertex {
    Vertex {
        position,
        normal,
        outline_normal: normal,
        uv,
        color: VERTEX_COLOR_NEUTRAL,
        flags: VertexFlags::NONE,
    }
}

/// `vertices` and `indices` as a mesh drawn with `material`, embedded.
fn mesh(name: &str, vertices: &[Vertex], indices: Vec<u32>, material: &EnvironmentMaterial) -> Mesh {
    let swizzles = [Swizzle::IDENTITY; EnvironmentMaterial::TEXTURE_SLOTS.len()];
    let material = Material::from_document(material, &swizzles).expect("the studio's materials are valid");
    let submeshes = vec![Submesh { first_index: 0, index_count: indices.len() as u32, material: 0 }];
    Mesh::from_vertices(
        vertices,
        indices,
        submeshes,
        vec![MaterialSlot::embedded(name, material)],
        PositionFormat::Unorm16,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sample mannequin's pedestal, roughly.
    const PEDESTAL: Bounds = Bounds { min: [-0.5, 0.0, -0.4], max: [0.5, 0.2, 0.4] };

    const SUBJECT: Subject = Subject {
        base: Vec3::new(0.0, 0.0, 0.0),
        shade_height: 1.4,
        pillar_distance: 1.4,
        pillar_width: 0.5,
    };

    #[test]
    fn meshes_cook_and_face_outward() {
        for mesh in [floor_mesh(), pillar_mesh()] {
            let bytes = mesh.to_cooked().expect("cook");
            Mesh::read(&bytes).expect("a valid mesh");
        }
        // Every triangle winds counter-clockwise around its vertices' normal: up for the floor,
        // out of the box for the pillar.
        for (vertices, indices) in [floor_geometry(), pillar_geometry()] {
            for triangle in indices.as_chunks::<3>().0 {
                let [a, b, c] = triangle.map(|index| &vertices[index as usize]);
                let (pa, pb, pc) = (Vec3::from(a.position), Vec3::from(b.position), Vec3::from(c.position));
                let face = (pb - pa).cross(pc - pa).normalize();
                assert!(face.abs_diff_eq(Vec3::from(a.normal), 1e-6), "{triangle:?}");
            }
        }
        assert!(floor_geometry().0.iter().all(|vertex| vertex.normal == [0.0, 1.0, 0.0]));
        let (vertices, indices) = pillar_geometry();
        assert_eq!(vertices.len(), 24);
        for triangle in indices.as_chunks::<3>().0 {
            let center =
                triangle.iter().map(|&index| Vec3::from(vertices[index as usize].position)).sum::<Vec3>()
                    / 3.0;
            let normal = Vec3::from(vertices[triangle[0] as usize].normal);
            assert!(normal.dot(center - Vec3::new(0.0, 0.5, 0.0)) > 0.0, "outward: {triangle:?}");
        }
    }

    #[test]
    fn the_pedestal_splits_off_by_its_material_slot() {
        // The pillar as a stand-in character: one slot, renamed the pedestal's, plus a figure's.
        let mut mesh = pillar_mesh();
        let figure_slot = MaterialSlot { name: "Outfit".into(), ..mesh.materials[0].clone() };
        mesh.materials[0].name = PEDESTAL_SLOT.into();
        mesh.materials.push(figure_slot);
        mesh.lods[0].submeshes = vec![
            Submesh { first_index: 0, index_count: 12, material: 1 },
            Submesh { first_index: 12, index_count: 24, material: 0 },
        ];
        mesh.lods.push(mesh.lods[0].clone());
        let original = mesh.lods.clone();
        mesh.indices.resize(100_000, 0);
        let indices = mesh.indices.as_ptr();
        let streams = mesh.streams.clone();
        let materials = mesh.materials.clone();
        let (((), pedestal), counts) = sapphire_core::alloc::count_in_scope(|| {
            let mut slot = 1_usize;
            split_pedestal(&mut mesh, true, |part| {
                assert_eq!(part.indices.as_ptr(), indices);
                assert_eq!(part.streams, streams);
                assert_eq!(part.materials, materials);
                for (lod, all) in part.lods.iter().zip(&original) {
                    assert_eq!(lod.submeshes, [all.submeshes[1 - slot]]);
                }
                slot = 0;
                Ok::<_, ()>(())
            })
            .unwrap()
        });
        assert_eq!(mesh.lods, original);
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert!(counts.bytes < 4096);
        }
        assert_eq!(pedestal.unwrap().1, Bounds { min: [-0.5, 0.0, -0.5], max: [0.5, 1.0, 0.5] });
        assert!(split_pedestal(&mut mesh, true, |_| Err::<(), _>(())).is_err());
        assert_eq!(mesh.lods, original);
        mesh.lods[0].submeshes = vec![Submesh { first_index: 0, index_count: 6, material: 0 }];
        assert_eq!(drawn_bounds(&mesh), Bounds { min: [0.5, 0.0, -0.5], max: [0.5, 1.0, 0.5] }, "+X alone");

        let mut floor = floor_mesh();
        let (result, counts) = sapphire_core::alloc::count_in_scope(|| {
            split_pedestal(&mut floor, true, |part| Ok::<_, ()>(part.indices.as_ptr()))
        });
        assert_eq!(result.unwrap(), (floor.indices.as_ptr(), None));
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(counts.allocations, 0);
        }
    }

    #[test]
    fn the_pillar_stands_toward_the_light_and_shades_the_subject_to_its_height() {
        let toward = Vec3::new(-0.55, 0.7, 0.45).normalize();
        let pieces = placements(StudioLayout::Pillar, &SUBJECT, Some(PEDESTAL), toward);
        assert_eq!(
            pieces.iter().map(|(piece, _)| *piece).collect::<Vec<_>>(),
            [Piece::Floor, Piece::Pedestal, Piece::Pillar]
        );
        let (scale, _, at) = pieces[2].1.to_scale_rotation_translation();
        assert!((at.y - SUBJECT.base.y).abs() < 1e-6, "on the floor");
        let toward_xz = Vec3::new(toward.x, 0.0, toward.z).normalize();
        assert!((at - SUBJECT.base).normalize().dot(toward_xz) > 0.999, "toward the light");
        // A ray from the subject at the shade height toward the light just clears the top.
        let ray = Vec3::new(SUBJECT.base.x, SUBJECT.shade_height, SUBJECT.base.z);
        let at_pillar =
            ray + toward * (SUBJECT.pillar_distance / Vec3::new(toward.x, 0.0, toward.z).length());
        assert!((at_pillar.y - (at.y + scale.y)).abs() < 1e-3);
        assert_eq!(placements(StudioLayout::Floor, &SUBJECT, None, toward).len(), 1);
    }

    #[test]
    fn the_plinth_takes_the_pedestals_place_and_size() {
        let toward = Vec3::new(-0.55, 0.7, 0.45).normalize();
        let pieces = placements(StudioLayout::Plinth, &SUBJECT, Some(PEDESTAL), toward);
        assert_eq!(pieces.iter().map(|(piece, _)| *piece).collect::<Vec<_>>(), [Piece::Floor, Piece::Plinth]);
        // The pillar's unit box, placed: it spans the pedestal's bounds exactly.
        let place = pieces[1].1;
        let (min, max) = (
            place.transform_point3(Vec3::new(-0.5, 0.0, -0.5)),
            place.transform_point3(Vec3::new(0.5, 1.0, 0.5)),
        );
        assert!(
            min.abs_diff_eq(Vec3::from(PEDESTAL.min), 1e-6)
                && max.abs_diff_eq(Vec3::from(PEDESTAL.max), 1e-6)
        );
        assert_eq!(
            placements(StudioLayout::Plinth, &SUBJECT, None, toward).len(),
            1,
            "no pedestal, no plinth"
        );
    }

    #[test]
    fn layouts_are_named_as_the_command_line_spells_them() {
        assert_eq!(StudioLayout::from_name("floor"), Some(StudioLayout::Floor));
        assert_eq!(StudioLayout::from_name("pillar"), Some(StudioLayout::Pillar));
        assert_eq!(StudioLayout::from_name("plinth"), Some(StudioLayout::Plinth));
        assert_eq!(StudioLayout::from_name("arena"), None);
    }
}
