use glam::{Mat4, Vec3};
use sapphire_assets::material::{MaterialFamily, MaterialFlags};
use sapphire_assets::mesh::PositionFormat;

use super::super::tests::deltas;
use super::super::{
    DrawLimits, DrawList, DrawListChange, DrawListRebuild, InstanceSlots, ListChanges, Unsent,
};
use super::PATCH_SHARE;
use crate::bounds::Sphere;
use crate::gpu_types::{Dequantize, DrawData};
use crate::materials::MaterialHandle;
use crate::mesh_pool::{DeformSource, MeshRecord, MeshStreams, Placement, SubmeshDraw, SubmeshMaterial};
use crate::{InstanceDeltas, InstanceId, MeshHandle, MeshInstance};

/// A mesh index no record has: an instance of a stale handle, which draws nothing (`InstanceSlots::disown`).
const NO_MESH: u32 = 99;

/// A submesh of `count` indices from `first`, drawn with material `slot` (handle `slot + 10`).
fn submesh(first: u32, count: u32, slot: u32) -> SubmeshDraw {
    SubmeshDraw {
        first_index: first,
        index_count: count,
        mesh_slot: slot,
        material: SubmeshMaterial { handle: MaterialHandle::from_raw(slot + 10), slot },
    }
}

fn record(streams: MeshStreams, lods: Vec<Vec<SubmeshDraw>>, foliage: Option<u32>) -> MeshRecord {
    let levels = lods.len();
    MeshRecord {
        streams,
        dequantize: Dequantize { position_scale: [1.0; 3], ..Dequantize::default() },
        lods,
        texel_density: Default::default(),
        lod_vertices: vec![4; levels],
        lod_errors: vec![0.0; levels],
        placement: Placement::default(),
        slots: Vec::new(),
        bounds: Sphere { center: Vec3::ZERO, radius: 1.0 },
        half: Vec3::ONE,
        palette_reach: Vec::new(),
        joint_sets: Default::default(),
        morph_reach: Vec::new(),
        foliage,
        proxy: None,
    }
}

/// Meshes of every kind a list groups: both formats, deformed, every family meshes draw with, eyes' layers out of
/// their order, foliage, fog cards, a mesh with two levels, and meshes sharing materials, so ranks tie across them.
fn meshes() -> Vec<MeshRecord> {
    let slab = |format, first_vertex| MeshStreams::Slab { format, first_vertex };
    let deformable = |surface| MeshStreams::Deformable(DeformSource { surface, ..DeformSource::default() });
    vec![
        record(slab(PositionFormat::Unorm16, 0), vec![vec![submesh(0, 6, 0)]], None),
        record(
            slab(PositionFormat::Unorm16, 8),
            vec![vec![submesh(6, 3, 0), submesh(9, 3, 1), submesh(12, 3, 2)]],
            None,
        ),
        record(slab(PositionFormat::Float32, 0), vec![vec![submesh(15, 3, 2), submesh(18, 6, 3)]], None),
        record(deformable(40), vec![vec![submesh(24, 3, 2), submesh(27, 3, 5), submesh(30, 3, 4)]], None),
        record(
            slab(PositionFormat::Unorm16, 16),
            vec![vec![submesh(33, 3, 5), submesh(36, 3, 6), submesh(39, 3, 7), submesh(42, 3, 8)]],
            None,
        ),
        record(slab(PositionFormat::Unorm16, 24), vec![vec![submesh(45, 3, 9), submesh(48, 3, 10)]], Some(4)),
        record(slab(PositionFormat::Float32, 8), vec![vec![submesh(51, 3, 11), submesh(54, 3, 0)]], None),
        record(
            slab(PositionFormat::Unorm16, 32),
            vec![vec![submesh(57, 6, 0), submesh(63, 6, 12)], vec![submesh(69, 3, 0), submesh(72, 0, 12)]],
            None,
        ),
        record(slab(PositionFormat::Float32, 16), vec![vec![submesh(75, 3, 1), submesh(78, 3, 12)]], None),
    ]
}

/// The materials by handle: environment opaque and alpha-tested, anime character body, face, hair and eyes (one
/// opaque, three layers), foliage opaque and alpha-tested, a fog card, and an alpha-tested body; and each eye layer's
/// layer, listed out of their meshes' order.
fn material_kind(handle: MaterialHandle) -> (MaterialFamily, MaterialFlags) {
    let character = |flags| (MaterialFamily::AnimeCharacter, flags | MaterialFlags::OUTLINE);
    let layer = MaterialFlags::EYE | MaterialFlags::TRANSPARENT;
    match handle.index() - 10 {
        0 => (MaterialFamily::Environment, MaterialFlags::empty()),
        1 => (MaterialFamily::Environment, MaterialFlags::ALPHA_TEST),
        2 => character(MaterialFlags::empty()),
        3 => character(MaterialFlags::FACE),
        4 => character(MaterialFlags::HAIR),
        5..=7 => (MaterialFamily::AnimeCharacter, layer),
        8 => character(MaterialFlags::EYE),
        9 => (MaterialFamily::Foliage, MaterialFlags::empty()),
        10 => (MaterialFamily::Foliage, MaterialFlags::ALPHA_TEST),
        11 => (MaterialFamily::FogCard, MaterialFlags::TRANSPARENT),
        _ => character(MaterialFlags::ALPHA_TEST),
    }
}

fn layer(handle: MaterialHandle) -> u32 {
    match handle.index() - 10 {
        5 => 2,
        6 => 0,
        7 => 1,
        _ => 0,
    }
}

/// A fixed-seed generator (xorshift64*), so the steps are the same every run.
struct Steps(u64);

impl Steps {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// One of `0..n`.
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    /// True one time in `n`.
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

fn instance(id: u64, mesh: u32) -> MeshInstance {
    MeshInstance { id: InstanceId(id), mesh: MeshHandle::from_raw(mesh), transform: Mat4::IDENTITY }
}

/// Every field of a patched list against a rebuilt one's.
fn assert_same(patched: &DrawList, rebuilt: &DrawList, step: usize) {
    assert_eq!(patched.draws, rebuilt.draws, "step {step}: records");
    assert_eq!(patched.commands, rebuilt.commands, "step {step}: commands");
    assert_eq!(patched.deformed, rebuilt.deformed, "step {step}: deformed draws");
    assert_eq!(patched.cullable, rebuilt.cullable, "step {step}: cull candidates");
    assert_eq!(patched.cut_draws, rebuilt.cut_draws, "step {step}: cut draws");
    assert!(patched.orders.same_as(&rebuilt.orders), "step {step}: orders");
    let counts = |list: &DrawList| (list.foliage_instances, list.faded, list.over_limit);
    assert_eq!(
        counts(patched),
        counts(rebuilt),
        "step {step}: foliage instances, faded draws, over the limit"
    );
}

/// The records buffer as the GPU holds it: grown as `GrowableBuffer::reserve` grows, keeping what it's told to.
#[derive(Default)]
struct Records(Vec<DrawData>);

impl Records {
    fn reserve(&mut self, len: u32, kept: u32) -> bool {
        if len as usize <= self.0.len() {
            return false;
        }
        let capacity = (len as usize).max(self.0.len() * 2).next_power_of_two();
        let mut grown = vec![bytemuck::Zeroable::zeroed(); capacity];
        grown[..kept as usize].copy_from_slice(&self.0[..kept as usize]);
        self.0 = grown;
        true
    }
}

/// What one sequence did: frames that kept, patched and rebuilt the list.
#[derive(Debug, Default)]
struct Tally {
    kept: u32,
    patched: u32,
    rebuilt: u32,
}

/// Runs `steps` random frames under `limits` on a patched list kept as `GpuScene` keeps it (the changes it
/// follows, the records it sends, the frames held and lost), and on a list rebuilt every frame from the same slots,
/// comparing them each frame it builds; and the records buffer, after each frame that runs, against the list.
fn run(seed: u64, steps: usize, limits: DrawLimits) -> Tally {
    let meshes = meshes();
    let mut random = Steps(seed);
    let mut slots = InstanceSlots::default();
    let (mut patched, mut rebuilt) = (DrawList::default(), DrawList::default());
    let (mut changes, mut unsent, mut gpu) = (ListChanges::default(), Unsent::default(), Records::default());
    let mut tally = Tally::default();
    let mut live: Vec<u64> = Vec::new();
    let mut next_id = 1;
    // An instance that flips between drawing and not every frame, as a far cell's proxy the view cull turns on
    // and off would (M6 J7b), here by its mesh: one that draws, and a stale handle.
    let flipper = 1_000_000;
    for step in 0..steps {
        let mut deltas = InstanceDeltas::default();
        let mesh = |random: &mut Steps| {
            if random.one_in(20) { NO_MESH } else { random.below(meshes.len()) as u32 }
        };
        // A crowd's arrival on the first frame, and now and then a cell's (more than a patch takes).
        let arrivals = if step == 0 || random.one_in(40) { 40 + random.below(40) } else { random.below(3) };
        for _ in 0..arrivals {
            deltas.changed.push(instance(next_id, mesh(&mut random)));
            live.push(next_id);
            next_id += 1;
        }
        // Departures, now and then a cell's.
        let departures = if random.one_in(40) { live.len() / 3 } else { random.below(3) };
        for _ in 0..departures.min(live.len()) {
            let id = live.swap_remove(random.below(live.len()));
            deltas.removed.push(InstanceId(id));
        }
        // Mesh changes, and moves, which change nothing listed.
        for _ in 0..random.below(3) {
            if let Some(&id) = live.get(random.below(live.len().max(1))) {
                let current = slots.slot(InstanceId(id)).and_then(|slot| slots.mesh(slot));
                let current = current.map_or(NO_MESH, |mesh| mesh.index() as u32);
                let mesh = if random.one_in(2) { mesh(&mut random) } else { current };
                deltas.changed.push(instance(id, mesh));
            }
        }
        deltas.changed.push(instance(flipper, if step % 2 == 0 { 7 } else { NO_MESH }));
        if slots.apply(&deltas) {
            changes.slots_changed(&slots);
        }
        // A character starting or stopping its fade: its records move between variants, a patch since M6 J6b's
        // review, as `Renderer::prepare` hands them on.
        if random.one_in(6) && !live.is_empty() {
            let slot = slots.slot(InstanceId(live[random.below(live.len())])).expect("live");
            let fade = if slots.cut(slot) { 0.0 } else { 0.5 };
            if slots.set_cut(slot, fade, 0.0) {
                changes.slots_cut(&[slot], slots.len());
            }
        }
        // A material changing its variant, eye layer or reflection: whole.
        if random.one_in(30) {
            changes.rebuild_whole(DrawListRebuild::Material);
        }
        // A mesh uploaded, and one replaced in place, whose instances the next packet lists.
        if random.one_in(10) {
            changes.mesh_seen();
        }
        if random.one_in(25) {
            slots.remesh(MeshHandle::from_raw(random.below(meshes.len()) as u32));
            changes.mesh_seen();
        }
        // A held frame (M6 F7) applies its packet and builds nothing.
        if random.one_in(12) {
            continue;
        }
        let built = changes.follow(&mut patched, &meshes, material_kind, layer, &slots, limits, true);
        rebuilt.build(&meshes, material_kind, layer, &slots, limits);
        assert_same(&patched, &rebuilt, step);
        let len = patched.draws.len() as u32;
        match built {
            None => tally.kept += 1,
            Some((change, written)) => {
                match change {
                    DrawListChange::Patched => tally.patched += 1,
                    DrawListChange::Rebuilt(_) => tally.rebuilt += 1,
                    DrawListChange::Kept => unreachable!("a build"),
                }
                unsent.built(written, len, |kept| gpu.reserve(len, kept));
            }
        }
        // A lost frame (never recorded) writes nothing, and what it would have stays unsent.
        if random.one_in(10) {
            continue;
        }
        if let Some(written) = unsent.take(len) {
            let range = written.start as usize..written.end as usize;
            gpu.0[range.clone()].copy_from_slice(&patched.draws[range]);
        }
        assert_eq!(&gpu.0[..len as usize], &patched.draws[..], "step {step}: the records the GPU holds");
    }
    tally
}

/// A patched list is the list a rebuild makes, record for record (M6 J6b): the same adds, removes, mesh changes
/// (into and out of stale handles, every frame for one instance), fades, uploads, meshes replaced in place, held and
/// lost frames, applied to a list kept and patched and to one rebuilt every frame, give the same records, commands,
/// deformed draws, cull candidates, orders and counts, and the records buffer holds the list after every frame
/// that runs, though only changed records were sent. Without limits, at the records' limit, and with slots past
/// the instances'.
#[test]
fn a_patched_list_is_the_list_a_rebuild_makes() {
    for (seed, limits) in [
        (0x5EED_0001, DrawLimits::NONE),
        (0x5EED_0002, DrawLimits::NONE),
        (0x5EED_0003, DrawLimits { slots: u32::MAX, draws: 220 }),
        (0x5EED_0004, DrawLimits { slots: 60, draws: usize::MAX }),
    ] {
        let tally = run(seed, 400, limits);
        // The flipping instance changes the list every frame, so none keeps it; a list at its limits rebuilds
        // more often than it patches.
        assert!(tally.patched > 50 && tally.rebuilt > 10 && tally.kept == 0, "seed {seed:#x}: {tally:?}");
    }
}

/// What a patch writes, and where it gives way to a rebuild: a change of a quarter of the list's records or less
/// patches and writes from its first change, to the last where no record moved and to the list's end where they
/// did; more than a quarter rebuilds, as the first list of a load does; and on the patching arm a frame that only
/// saw a mesh uploaded keeps the list, which the arm that rebuilds rebuilds.
#[test]
fn a_patch_writes_from_its_first_change_and_past_a_quarter_rebuilds() {
    use DrawListChange::{Patched, Rebuilt};
    use DrawListRebuild::{Arm, First, Share};
    let meshes = meshes();
    let mut slots = InstanceSlots::default();
    let (mut list, mut changes) = (DrawList::default(), ListChanges::default());
    let mut frame = |changes: &mut ListChanges, changed: &[MeshInstance], removed: &[u64], patch: bool| {
        if slots.apply(&deltas(changed, removed)) {
            changes.slots_changed(&slots);
        }
        let built = changes.follow(&mut list, &meshes, material_kind, layer, &slots, DrawLimits::NONE, patch);
        (built, list.draws.len())
    };
    // Forty instances of one record each (mesh 0), slots and records 0 to 39: every record put in, a rebuild.
    let crowd: Vec<_> = (0..40).map(|id| instance(id, 0)).collect();
    assert_eq!(frame(&mut changes, &crowd, &[], true), (Some((Rebuilt(First), 0..40)), 40));
    assert_eq!(frame(&mut changes, &[], &[], true), (None, 40), "nothing changed");
    // One leaves: every record after it moves down one.
    assert_eq!(frame(&mut changes, &[], &[30], true), (Some((Patched, 30..39)), 39));
    // One comes, into slot 30, and takes three records (mesh 1): the records after it move up three.
    assert_eq!(frame(&mut changes, &[instance(100, 1)], &[], true), (Some((Patched, 30..42)), 42));
    // Slot 5 takes two records (mesh 6), then two others (mesh 8): the second moves nothing.
    assert_eq!(frame(&mut changes, &[instance(5, 6)], &[], true), (Some((Patched, 5..43)), 43));
    assert_eq!(frame(&mut changes, &[instance(5, 8)], &[], true), (Some((Patched, 5..7)), 43));
    // Eleven leave: more than a quarter of 43.
    let leaving: Vec<u64> = (11..22).collect();
    assert!(leaving.len() * PATCH_SHARE > 43);
    assert_eq!(frame(&mut changes, &[], &leaving, true), (Some((Rebuilt(Share), 0..32)), 32));
    // A mesh uploaded changes nothing listed: the patching arm keeps the list, the other rebuilds it.
    changes.mesh_seen();
    assert_eq!(frame(&mut changes, &[], &[], true), (None, 32));
    changes.mesh_seen();
    assert_eq!(frame(&mut changes, &[], &[], false), (Some((Rebuilt(Arm), 0..32)), 32));
}
