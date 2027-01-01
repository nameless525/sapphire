//! Each view's own draw list (M5 D1, spec §5.12 "Scene and draws"): the draws one view's passes
//! draw, in the order they draw them, so a pass records by walking its list and tests nothing.
//!
//! - **The order is one seam,** [`ViewKind::key`], worked out when the draw list is rebuilt
//!   ([`Orders`]). Draws already come grouped by pipeline: per position format (or deformed),
//!   surface variant and set ([`DrawSet`]), each group drawn through one pipeline in a fixed order
//!   a pass's code walks. Within a group, the views that write depth alone (each cascade, the
//!   character maps, the spot tiles) draw the static depth-writing surfaces by [`DrawKey`]: mesh,
//!   then level, then the submesh's place, then the draw's record, since there an exact tie in depth
//!   writes the same depth whichever draws first. **The views that write colour sort the world's
//!   surfaces too** (M5 D2's second change): the main view, each inset (and the debug views'
//!   replays, which walk the main view's kind) and the scene prepass draw the environment's and
//!   foliage's opaque and cut-out surfaces by mesh, level, the submesh's place, material and record
//!   (meshes and materials placed by the first record that draws each, [`Rank`], never by handle),
//!   so equal draws are neighbours, one instanced run, whatever order their instances took their
//!   slots in, which for a streamed world is the order its cells arrived in. Their pass keeps the
//!   first-drawn surface at an exact tie in depth (reverse-Z, `Greater`), so at a tie between two
//!   objects the mesh whose first record comes first shows, as in the record's order before, whichever
//!   was uploaded first (`an_exact_tie_between_two_objects_follows_the_records_not_the_handles`), and
//!   runs or none draw the same order. The anime characters' surfaces keep the record's order in every view but
//!   the shadow views, as does the character prepass, which writes their IDs. Groups whose order
//!   shows in any view keep it everywhere: transparent surfaces and eyes' layers blend in it, eyes
//!   through hair and outline hulls draw at depths that tie, and skinned or morphed instances bind
//!   by instance.
//! - **A view's list** ([`ViewList`]) walks its groups in key order when compacted. It
//!   keeps the draws that stand in the view and pass its tests (its instance's culling verdict, M5
//!   D3's `view_cull`; an outline hull's cutoff, a cascade's casters, a character map's character,
//!   the listed characters) and counts the rest by the test that left them out, as the passes
//!   counted them before. The lists keep their capacity. The shadow views compact in one walk
//!   beside the world's other views ([`ViewLists::compact_world`]). When the draw list and all
//!   its tests agree, [`ViewLists::start_world`] can reuse the lists and runs together.
//! - **Then it forms its runs** (M5 D2, the `runs` module), if its view runs ([`DrawRuns`]: by
//!   default every view, each in the groups it sorts, but the opaque surfaces in the main view and
//!   the insets and opaque foliage in the scene prepass, a Metal finding the `runs` module gives): neighbours in a sorted group that draw the
//!   same mesh, level, submesh and material draw as one instanced call, their records listed side
//!   by side in the frame's run records ([`ViewLists::records`]). The world's views form theirs once
//!   all are compacted, on the calling thread in a fixed order, so the records are the same whether
//!   the lists compacted in parallel or not.
//! - **An entry is a position in its group** of the draw list (`DrawList::commands` or
//!   `DrawList::deformed`), whose command carries what later work reads: its instance's slot (whose
//!   bounds `InstanceSlots::world_bounds` gives), its mesh, its material and its record, **and the
//!   level of detail the view draws it at** ([`Entry`], M5 D4, the `levels` module): the main
//!   view's family's from its culling ([`ViewTests::levels`]), each cascade's from its plan
//!   (`SlotCaster::levels`), a character map's from its texel (`SlotCaster::map_level`, M5 D5), 0
//!   for an inset and for anything that stays whole (`view_cull`'s `whole`). A submesh its
//!   level simplified away is left out unlisted and uncounted, as a draw outside the group's set
//!   is. A sorted group's order is built at level 0, and a group whose instances of one mesh draw at
//!   more than one level groups them stably by level within each mesh as it's compacted.

use sapphire_assets::material::MaterialFlags;
use sapphire_assets::mesh::PositionFormat;

use super::DrawSet;
use super::runs::{DrawRuns, Run, RunStats, RunView, Runs};
use crate::counts::PassCounts;
use crate::inset::MAX_INSETS;
use crate::levels::MAX_LEVELS;
use crate::materials::{MaterialHandle, MaterialRecord};
use crate::pipelines::{Shading, SurfaceVariant, format_index};
use crate::scene::{DeformedDraw, DrawCommand, DrawList};
use crate::shadows::plan::SlotCaster;
use crate::shadows::{MAX_CASCADES, MAX_CHARACTER_MAPS, MAX_SPOT_SHADOWS};
use crate::view_cull::{Culled, Verdict};

/// The variants whose static surfaces can sort: the depth-writing ones, which come first in
/// [`SurfaceVariant::ALL`].
const SORTED: usize = SurfaceVariant::DEPTH_WRITING.len();
const FORMATS: usize = PositionFormat::ALL.len();
/// The scene prepass shares the main order. The character prepass keeps record order.
const ORDERS: [ViewKind; 2] = [ViewKind::Main, ViewKind::Casters];
/// Static draws per format, then deformed ones.
const SOURCES: usize = PositionFormat::ALL.len() + 1;
const SETS: usize = 3;
const VARIANTS: usize = SurfaceVariant::ALL.len();
/// Every group a list can hold: per source, variant and set.
const GROUPS: usize = SOURCES * VARIANTS * SETS;

/// A sorted group's order: the key of one of its draws ([`ViewKind::key`]). Fields compare in
/// order (the derived `Ord`), as plain integers:
///
/// | field | what | why |
/// |---|---|---|
/// | (group) | the pipeline: format or deformed, surface variant, set | held apart, as the list's groups, which a pass walks in its own fixed order |
/// | `mesh` | the mesh's handle index in the shadow views; in the views that write colour, its [`Rank`] | the mesh's streams bind once |
/// | `level` | the level of detail the view draws it at (M5 D4) | a level is its own index ranges, so its own run (M5 D2); built at 0, and sorted again where a frame's levels differ ([`Entry`]) |
/// | `submesh` | the submesh's place: its first index at level 0 (`DrawCommand::indices`) | each submesh's draws of a level lie side by side, one instanced call (M5 D2), in the mesh's authored order |
/// | `material` | the material's [`Rank`], in the views that write colour (M5 D2's second change); 0 in the shadow views, which bind none | a submesh's material comes with it from the mesh, but an instance may override it: equal draws are neighbours still |
/// | `draw` | the draw's record (`DrawCommand::draw_id`) | unique in its group, so the order is total and the same whatever sorts it |
///
/// Mesh first, not material first (M5 D1 measured both): a mesh's submeshes carry different
/// materials, so a material-first key binds fewer materials but more than twice the stream buffers,
/// and scrambles a mesh's authored order; both form the same runs.
///
/// The views that write colour order meshes and materials by [`Rank`], not by handle: there the
/// first-drawn of two surfaces tied exactly in depth shows, and handles are numbered in the order
/// uploads finish, which differs run to run, so a key by handle drew such ties differently from one
/// run to the next (M5 D2's second change found it, as goldens that never captured the same twice).
/// The shadow views write depth alone, where a tie writes the same whichever draws first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct DrawKey {
    pub mesh: u32,
    pub level: u8,
    pub submesh: u32,
    pub material: u32,
    pub draw: u32,
}

/// Where the views that write colour place a static command's mesh and material in a group's order
/// (M5 D2): the first record in the group that draws each. Records follow the instances' slots,
/// which a scene places the same way every run, so the order of meshes, and of which first-drawn
/// surface shows at an exact tie, is the same every run too; and as every draw of a mesh shares its
/// rank, equal draws are still neighbours wherever their instances lie, so the runs and calls don't
/// follow the slots. Two meshes (or materials) never share a rank: each is a record of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Rank {
    pub mesh: u32,
    pub material: u32,
}

/// The sorted groups' orders: per [`ViewKind`] that sorts, format and depth-writing variant, the
/// positions of the variant's static commands in key order. Built with the draw list, so a frame
/// that only moves instances sorts nothing.
#[derive(Debug)]
pub(crate) struct Orders {
    sorted: [[[Vec<u32>; SORTED]; FORMATS]; ORDERS.len()],
    /// Largest group of a single mesh that can mix levels, per format and variant.
    largest: [[u32; SORTED]; FORMATS],
    /// Scratch for the sort, kept so a rebuild allocates nothing new.
    keys: Vec<(DrawKey, u32)>,
    /// Scratch for the ranks. Compaction needs only the order they gave the group.
    firsts: FirstRecords,
}

impl Default for Orders {
    fn default() -> Self {
        Self {
            sorted: std::array::from_fn(|_| std::array::from_fn(|_| std::array::from_fn(|_| Vec::new()))),
            largest: [[0; SORTED]; FORMATS],
            keys: Vec::new(),
            firsts: FirstRecords::default(),
        }
    }
}

impl Orders {
    /// Sorts every sortable group of `commands`, the draw list's static commands, for each view
    /// kind that keys them.
    pub(crate) fn build(&mut self, commands: &[[Vec<DrawCommand>; VARIANTS]; FORMATS]) {
        profiling::scope!("Orders::build");
        for (format, commands) in commands.iter().enumerate() {
            // The depth-writing variants alone, which come first: zip stops at the sorted ones.
            for (commands, variant) in commands.iter().zip(SurfaceVariant::DEPTH_WRITING) {
                self.build_group(format, variant, commands);
            }
        }
    }

    /// Sorts one group, `variant`'s static `commands` in format `format` (its index), for each view kind that keys
    /// them, as [`Self::build`] does every group: what a patched draw list (M6 J6b, the `scene` module) re-sorts
    /// where its changed records fall. Other variants have no order.
    pub(crate) fn build_group(&mut self, format: usize, variant: SurfaceVariant, commands: &[DrawCommand]) {
        let Self { sorted, largest, keys, firsts } = self;
        if variant.index() >= SORTED {
            return;
        }
        let colour = sorts_in_colour(variant);
        if colour {
            firsts.mark(commands);
        }
        for (kind, sorted) in ORDERS.into_iter().zip(sorted) {
            let sorted = &mut sorted[format][variant.index()];
            keys.clear();
            sorted.clear();
            let mut keyed = true;
            for (command, index) in commands.iter().zip(0..) {
                let rank =
                    if colour && kind == ViewKind::Main { firsts.rank(command) } else { Rank::default() };
                let Some(key) = kind.key(variant, command, rank) else {
                    // A kind that keeps the list's order keys nothing, and lists no order.
                    keyed = false;
                    break;
                };
                keys.push((key, index));
            }
            if !keyed {
                continue;
            }
            // Keys are unique (their records are), so unstable is stable.
            keys.sort_unstable();
            if kind == ViewKind::Casters {
                // Both orders group by mesh. Warm the level scratch for the first change of
                // level even when the first view draws the mesh at one level throughout.
                largest[format][variant.index()] = keys
                    .chunk_by(|a, b| a.0.mesh == b.0.mesh)
                    .filter(|mesh| {
                        mesh.len() > 1 && mesh.iter().any(|&(_, i)| commands[i as usize].levels > 1)
                    })
                    .map(|mesh| to_u32(mesh.len()))
                    .max()
                    .unwrap_or(0);
            }
            sorted.extend(keys.iter().map(|&(_, index)| index));
        }
        if colour {
            firsts.clear(commands);
        }
    }

    fn warm(&self, scratch: &mut Vec<Entry>) {
        scratch.clear();
        scratch.reserve(self.largest.iter().flatten().copied().max().unwrap_or(0) as usize);
    }

    /// Whether a patch left the same orders as a rebuild, their scratch aside (M6 J6b).
    #[cfg(test)]
    pub(crate) fn same_as(&self, other: &Self) -> bool {
        self.sorted == other.sorted && self.largest == other.largest
    }

    /// `variant`'s static commands in `format` in `kind`'s key order, if `kind` sorts them.
    pub(crate) fn sorted(
        &self,
        kind: ViewKind,
        format: PositionFormat,
        variant: SurfaceVariant,
    ) -> Option<&[u32]> {
        let order = match kind {
            ViewKind::Main | ViewKind::ScenePrepass => 0,
            ViewKind::Casters => 1,
            ViewKind::CharacterPrepass => return None,
        };
        let sorted = self.sorted[order][format_index(format)].get(variant.index())?;
        (!sorted.is_empty()).then_some(sorted.as_slice())
    }
}

/// The first record drawing each mesh and material, by handle index. A group restores just the
/// entries it touched to `u32::MAX` before the next one starts.
#[derive(Debug, Default)]
struct FirstRecords {
    meshes: Vec<u32>,
    materials: Vec<u32>,
}

impl FirstRecords {
    fn mark(&mut self, commands: &[DrawCommand]) {
        let mark = |firsts: &mut Vec<u32>, index: usize, draw: u32| {
            if firsts.len() <= index {
                firsts.resize(index + 1, u32::MAX);
            }
            firsts[index] = firsts[index].min(draw);
        };
        for command in commands {
            mark(&mut self.meshes, command.mesh.index(), command.draw_id);
            mark(&mut self.materials, command.material.index(), command.draw_id);
        }
    }

    fn rank(&self, command: &DrawCommand) -> Rank {
        Rank { mesh: self.meshes[command.mesh.index()], material: self.materials[command.material.index()] }
    }

    fn clear(&mut self, commands: &[DrawCommand]) {
        for command in commands {
            self.meshes[command.mesh.index()] = u32::MAX;
            self.materials[command.material.index()] = u32::MAX;
        }
    }
}

/// Where a group's draws come from: a format's static meshes, or skinned and morphed instances.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Static(PositionFormat),
    Deformed,
}

impl Source {
    fn index(self) -> usize {
        match self {
            Self::Static(format) => format_index(format),
            Self::Deformed => PositionFormat::ALL.len(),
        }
    }

    fn of(index: usize) -> Self {
        PositionFormat::ALL.get(index).map_or(Self::Deformed, |&format| Self::Static(format))
    }
}

fn set_index(set: DrawSet) -> usize {
    match set {
        DrawSet::Surfaces => 0,
        DrawSet::Outlines => 1,
        DrawSet::ThroughHair => 2,
    }
}

const SETS_BY_INDEX: [DrawSet; SETS] = [DrawSet::Surfaces, DrawSet::Outlines, DrawSet::ThroughHair];

/// A group's index among [`GROUPS`].
fn group(source: Source, variant: SurfaceVariant, set: DrawSet) -> usize {
    (source.index() * VARIANTS + variant.index()) * SETS + set_index(set)
}

/// The group at `index`.
fn group_of(index: usize) -> (Source, SurfaceVariant, DrawSet) {
    let (set, variant) = (index % SETS, index / SETS % VARIANTS);
    (Source::of(index / SETS / VARIANTS), SurfaceVariant::ALL[variant], SETS_BY_INDEX[set])
}

/// The kinds of view, by the groups their passes walk and the order they draw them in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ViewKind {
    /// The main pass (`draw_main_pass`), an inset's and the debug views' replays: every surface
    /// but fog cards (which draw in an order of the frame's own), the outline hulls, eyes through
    /// hair.
    Main,
    /// The scene prepass: the shared depth variants, foliage's (static alone), the outline hulls.
    ScenePrepass,
    /// The character prepass, the world's and an inset's: the anime character surfaces that
    /// write depth.
    CharacterPrepass,
    /// The shadow casters, every cascade and character map: as the scene prepass's surfaces.
    Casters,
}

impl ViewKind {
    const ALL: [Self; 4] = [Self::Main, Self::ScenePrepass, Self::CharacterPrepass, Self::Casters];

    /// **The order's one seam:** the key this kind of view draws `command`, of `variant`'s static
    /// depth-writing surfaces, by within its group, or `None` where it keeps the draw list's order,
    /// the record. A kind answers alike for every command of a variant: all keyed, or none.
    ///
    /// - The shadow views write depth alone, which an exact tie writes the same whichever draws
    ///   first: mesh, then level, then the submesh's place, then record ([`DrawKey`], material 0),
    ///   so a mesh's streams bind once and each of its submeshes at a level is one run (M5 D2).
    /// - The main view (and each inset, and the debug views' replays, which walk its kind) and the
    ///   scene prepass draw the world's surfaces, the environment's and foliage's, by mesh, level,
    ///   the submesh's place, material and record (M5 D2's second change), so equal draws are
    ///   neighbours, one run, whatever order their instances were placed or streamed in, and a
    ///   mesh's streams bind once. Both use one key, so the scene prepass
    ///   takes the main view's runs. At an exact tie in depth the first-drawn surface keeps the
    ///   pixel (reverse-Z, `Greater`), so this order, not the slot's, decides those pixels.
    /// - Anime character surfaces keep the record in every view but the shadow views: what is held
    ///   and drawn with a character is few draws, and the character prepass's IDs and the hulls
    ///   fall where they tie.
    pub(crate) fn key(self, variant: SurfaceVariant, command: &DrawCommand, rank: Rank) -> Option<DrawKey> {
        match self {
            Self::Casters => Some(caster_key(command, 0)),
            Self::Main | Self::ScenePrepass if sorts_in_colour(variant) => Some(colour_key(command, 0, rank)),
            Self::Main | Self::ScenePrepass | Self::CharacterPrepass => None,
        }
    }

    /// Whether this view's passes walk `set` of `variant`'s draws from `source`: what each pass's
    /// code draws, which a list must hold exactly, so it counts what the pass looked at.
    fn walks(self, source: Source, variant: SurfaceVariant, set: DrawSet) -> bool {
        let foliage = source != Source::Deformed && SurfaceVariant::FOLIAGE.contains(&variant);
        match (self, set) {
            (Self::Main, DrawSet::Surfaces) => variant != SurfaceVariant::FOG_CARD,
            (Self::Main | Self::ScenePrepass, DrawSet::Outlines) => {
                SurfaceVariant::OUTLINED.contains(&variant)
            }
            (Self::Main, DrawSet::ThroughHair) => SurfaceVariant::DRAWS_THROUGH_HAIR.contains(&variant),
            (Self::ScenePrepass | Self::Casters, DrawSet::Surfaces) => {
                SurfaceVariant::SHARED_DEPTH.contains(&variant) || foliage
            }
            (Self::CharacterPrepass, DrawSet::Surfaces) => {
                SurfaceVariant::CHARACTER_DEPTH_WRITING.contains(&variant)
            }
            _ => false,
        }
    }

    /// The groups this view's passes walk, by index.
    fn groups(self) -> Vec<u16> {
        (0..GROUPS)
            .filter(|&index| {
                let (source, variant, set) = group_of(index);
                self.walks(source, variant, set)
            })
            .map(|index| u16::try_from(index).expect("a few hundred groups"))
            .collect()
    }
}

/// Whether the views that write colour sort `variant`'s static surfaces ([`ViewKind::key`]): the
/// world's, the environment's and foliage's, opaque and cut out.
pub(crate) fn sorts_in_colour(variant: SurfaceVariant) -> bool {
    (variant.is_environment() || variant.shading == Shading::Foliage)
        && SurfaceVariant::DEPTH_WRITING.contains(&variant)
}

/// The colour views' key of `command` drawn at `level`.
fn colour_key(command: &DrawCommand, level: u8, rank: Rank) -> DrawKey {
    DrawKey { mesh: rank.mesh, material: rank.material, ..caster_key(command, level) }
}

/// The shadow views' key of `command` drawn at `level`.
fn caster_key(command: &DrawCommand, level: u8) -> DrawKey {
    DrawKey {
        material: 0,
        mesh: to_u32(command.mesh.index()),
        level,
        submesh: command.indices.start,
        draw: command.draw_id,
    }
}

/// A draw the list compacts: a static mesh's command or a deformed instance's.
trait Listed {
    fn slot(&self) -> u32;
    fn draw_id(&self) -> u32;
    fn material(&self) -> MaterialHandle;
    fn outline(&self) -> bool;
    /// The level it draws at where its instance's is `level`, or `None` if its submesh has no
    /// triangles there (M5 D4).
    fn at_level(&self, level: u8) -> Option<u8>;
}

impl Listed for DrawCommand {
    fn slot(&self) -> u32 {
        self.slot
    }
    fn draw_id(&self) -> u32 {
        self.draw_id
    }
    fn material(&self) -> MaterialHandle {
        self.material
    }
    fn outline(&self) -> bool {
        self.outline
    }
    fn at_level(&self, level: u8) -> Option<u8> {
        has_level(self.levels, level).then_some(level)
    }
}

impl Listed for DeformedDraw {
    fn slot(&self) -> u32 {
        self.slot
    }
    fn draw_id(&self) -> u32 {
        self.draw_id
    }
    fn material(&self) -> MaterialHandle {
        self.material
    }
    fn outline(&self) -> bool {
        self.outline
    }
    fn at_level(&self, level: u8) -> Option<u8> {
        has_level(self.levels, level).then_some(level)
    }
}

/// Whether a command whose submesh has triangles at the levels `levels` holds (bit `l`,
/// `DrawCommand::levels`) has them at `level`.
pub(crate) fn has_level(levels: u8, level: u8) -> bool {
    1u8.checked_shl(u32::from(level)).is_some_and(|bit| levels & bit != 0)
}

/// One draw a view lists (M5 D4): its position in its group of the draw list, and the level of
/// detail the view draws it at, whose index ranges it draws (`MeshRecord::lods`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Entry {
    pub at: u32,
    pub level: u8,
}

/// What a view's draws are tested by as its list is compacted: the tests its passes made as they
/// drew, in the same order.
pub(crate) struct ViewTests<'a, I> {
    /// Per instance slot, the view it stands in (M3 U6); slots past its end stand in the world's.
    pub stands: &'a [u16],
    /// The view: only the draws of instances that stand in it are listed, or looked at.
    pub stand: u16,
    /// Per draw record, whether the frame draws its outline hull (`outlines::OutlineCull`).
    pub hulls: &'a [bool],
    /// Every uploaded material, by handle: which draw eyes through hair.
    pub materials: &'a [MaterialRecord],
    /// Per instance slot, whether the view it stands in draws it, or by what test not
    /// (`view_cull`, M5 D3); `None` draws every one.
    pub view: Option<Culled<'a>>,
    /// Per instance slot, the level of detail the main view's family draws it at (M5 D4,
    /// [`Culled::level`]), whatever the culling mode: the main view's and the scene prepass's
    /// lists; `None` draws every one at level 0.
    pub levels: Option<Culled<'a>>,
    /// The pass's own test of an instance slot (the listed characters).
    pub instance: I,
}

/// Whether a set holds a draw, as `MeshDraws::includes` says.
enum Pick {
    In,
    Out,
    Cutoff,
}

impl<'a, I> ViewTests<'a, I> {
    /// These tests, with `instance` for the pass's own.
    pub(crate) fn with_instance<J>(&self, instance: J) -> ViewTests<'a, J> {
        let Self { stands, stand, hulls, materials, view, levels, .. } = *self;
        ViewTests { stands, stand, hulls, materials, view, levels, instance }
    }

    fn stands_here(&self, slot: u32) -> bool {
        self.stands.get(slot as usize).copied().unwrap_or(0) == self.stand
    }

    fn pick(&self, set: DrawSet, draw: &impl Listed) -> Pick {
        match set {
            DrawSet::Surfaces => Pick::In,
            DrawSet::Outlines if !draw.outline() => Pick::Out,
            DrawSet::Outlines if self.hulls.get(draw.draw_id() as usize).copied().unwrap_or(false) => {
                Pick::In
            }
            DrawSet::Outlines => Pick::Cutoff,
            DrawSet::ThroughHair => {
                let material = self.materials.get(draw.material().index());
                if material.is_some_and(|record| record.flags.contains(MaterialFlags::THROUGH_HAIR)) {
                    Pick::In
                } else {
                    Pick::Out
                }
            }
        }
    }

    fn verdict(&self, slot: u32) -> Verdict {
        self.view.map_or(Verdict::Drawn, |view| view.verdict(slot))
    }

    fn level(&self, slot: u32) -> u8 {
        self.levels.map_or(0, |levels| levels.level(slot))
    }
}

/// One view's draws this frame, group by group, each in its key's order.
#[derive(Debug, PartialEq)]
pub(crate) struct ViewList {
    /// Positions in their groups of the draw list and their levels, group after group.
    draws: Vec<Entry>,
    /// Per group ([`GROUPS`]), its draws' range in `draws`; empty for one the view doesn't walk.
    ranges: Box<[[u32; 2]; GROUPS]>,
    /// The draws the view's passes look at and don't draw, by the test that left them out: what
    /// each pass adds to its counts once (`MeshDraws::count_left_out`). Their draws count what
    /// they walk.
    left_out: PassCounts,
    /// Its static depth-writing surfaces' runs (M5 D2), formed after it's compacted: none while
    /// runs are off, when every draw is a call.
    runs: Runs,
}

impl Default for ViewList {
    fn default() -> Self {
        Self {
            draws: Vec::new(),
            ranges: Box::new([[0; 2]; GROUPS]),
            left_out: PassCounts::default(),
            runs: Runs::default(),
        }
    }
}

impl ViewList {
    /// Starts the frame's list over, keeping its capacity.
    fn clear(&mut self) {
        self.draws.clear();
        self.ranges.fill([0; 2]);
        self.left_out = PassCounts::default();
        self.runs.clear();
    }

    /// The runs of `variant`'s static surfaces in `format`, in order: each a call, its draws from
    /// its first in [`Self::group`]'s. None for a group that formed none (one whose order shows, or
    /// runs are off), whose draws are calls of one.
    pub(crate) fn runs(&self, format: PositionFormat, variant: SurfaceVariant) -> &[Run] {
        self.runs.of(format, variant)
    }

    /// Forms the runs of the static depth-writing surfaces `view` runs from `list`, listing their
    /// records in `records`; a group that `twin` formed and lists alike takes `twin`'s runs, if it
    /// formed them this frame.
    fn form_runs(
        &mut self,
        (view, mode): (RunView, DrawRuns),
        list: &DrawList,
        records: &mut Vec<u32>,
        twin: Option<&Self>,
    ) {
        let Self { draws, ranges, runs, .. } = self;
        let (draws, ranges): (&[Entry], &[[u32; 2]; GROUPS]) = (draws, ranges);
        let listed = move |format, variant| {
            let [start, end] = ranges[group(Source::Static(format), variant, DrawSet::Surfaces)];
            &draws[start as usize..end as usize]
        };
        let twin = twin.map(|twin| {
            (&twin.runs, move |format, variant| {
                twin.group(Source::Static(format), variant, DrawSet::Surfaces)
            })
        });
        runs.form(view, mode, listed, twin, list, records);
    }

    /// The listed draws of `set` of `variant`'s from `source`: positions in the draw list's group,
    /// and their levels.
    pub(crate) fn group(&self, source: Source, variant: SurfaceVariant, set: DrawSet) -> &[Entry] {
        let [start, end] = self.ranges[group(source, variant, set)];
        &self.draws[start as usize..end as usize]
    }

    /// Whether the view draws any of `variant`'s draws from `source`, of any set.
    pub(crate) fn has(&self, source: Source, variant: SurfaceVariant) -> bool {
        let first = group(source, variant, DrawSet::Surfaces);
        self.ranges[first..first + SETS].iter().any(|[start, end]| start != end)
    }

    /// What the view's passes look at and don't draw.
    pub(crate) fn left_out(&self) -> &PassCounts {
        &self.left_out
    }

    /// The draws listed.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.draws.len()
    }

    fn end(&self) -> u32 {
        to_u32(self.draws.len())
    }

    /// Lists the draws of `groups` (of `kind`'s) of `list` that pass `tests`.
    fn compact<I: Fn(u32) -> bool>(
        &mut self,
        kind: ViewKind,
        groups: &[u16],
        list: &DrawList,
        tests: &ViewTests<'_, I>,
        scratch: &mut Vec<Entry>,
    ) {
        self.compact_leaving(kind, groups, list, tests, None, scratch);
    }

    /// [`Self::compact`], leaving out, uncounted, the anime character surfaces that write depth of the
    /// instance slots `drawn` takes: a scene prepass's whose character section drew them (M6 F4).
    fn compact_leaving<I: Fn(u32) -> bool>(
        &mut self,
        kind: ViewKind,
        groups: &[u16],
        list: &DrawList,
        tests: &ViewTests<'_, I>,
        drawn: Option<&dyn Fn(u32) -> bool>,
        scratch: &mut Vec<Entry>,
    ) {
        self.clear();
        for &index in groups {
            let index = usize::from(index);
            let (source, variant, set) = group_of(index);
            let start = self.end();
            let drawn = drawn.filter(|_| {
                set == DrawSet::Surfaces && SurfaceVariant::CHARACTER_DEPTH_WRITING.contains(&variant)
            });
            match source {
                Source::Static(format) => {
                    let commands = &list.commands[format_index(format)][variant.index()];
                    let sorted = (set == DrawSet::Surfaces)
                        .then(|| list.orders.sorted(kind, format, variant))
                        .flatten();
                    self.compact_group(commands, sorted, set, tests, drawn);
                    if sorted.is_some() {
                        // Sorted at level 0: in the key's order at the frame's levels (M5 D4).
                        sort_by_level(&mut self.draws[start as usize..], commands, scratch);
                    }
                }
                Source::Deformed => {
                    self.compact_group(&list.deformed[variant.index()], None, set, tests, drawn);
                }
            }
            self.ranges[index] = [start, self.end()];
        }
    }

    /// Lists the draws of `set` of `draws` that pass `tests`, in `sorted`'s order if the group
    /// sorts and in theirs if not, but those of the slots `drawn` takes.
    fn compact_group<D: Listed, I: Fn(u32) -> bool>(
        &mut self,
        draws: &[D],
        sorted: Option<&[u32]>,
        set: DrawSet,
        tests: &ViewTests<'_, I>,
        drawn: Option<&dyn Fn(u32) -> bool>,
    ) {
        let Self { draws: listed, left_out, .. } = self;
        let mut take = |index: u32| {
            let draw = &draws[index as usize];
            if !tests.stands_here(draw.slot()) || drawn.is_some_and(|drawn| drawn(draw.slot())) {
                return;
            }
            match tests.pick(set, draw) {
                Pick::Out => return,
                Pick::Cutoff => {
                    left_out.considered += 1;
                    left_out.culled_by_cutoff += 1;
                    return;
                }
                Pick::In => {}
            }
            if !(tests.instance)(draw.slot()) {
                left_out.considered += 1;
                left_out.culled_by_pass += 1;
                return;
            }
            match tests.verdict(draw.slot()) {
                Verdict::Drawn => {
                    // A submesh its level simplified away: not drawn, and not looked at (M5 D4).
                    if let Some(level) = draw.at_level(tests.level(draw.slot())) {
                        listed.push(Entry { at: index, level });
                    }
                }
                // Its cell's other self is looked at in its place (M6 J7b).
                Verdict::Swapped => {}
                verdict => {
                    left_out.considered += 1;
                    left_out.count_culled(verdict);
                }
            }
        };
        // A list built by hand (a unit test's) has no orders: its own order, then.
        match sorted.filter(|sorted| sorted.len() == draws.len()) {
            Some(sorted) => sorted.iter().for_each(|&index| take(index)),
            None => (0..to_u32(draws.len())).for_each(take),
        }
    }
}

/// Which list a pass walks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Walk {
    Main,
    ScenePrepass,
    CharacterPrepass,
    /// A shadow cascade, below [`MAX_CASCADES`].
    Cascade(usize),
    /// The character maps' pass as a whole: what it left out, which it counts once.
    CharacterMaps,
    /// One character map, below [`MAX_CHARACTER_MAPS`].
    CharacterMap(usize),
    /// The spot pass as a whole (M5 L16): what it left out, which it counts once.
    Spots,
    /// One spot tile, below [`MAX_SPOT_SHADOWS`].
    Spot(usize),
    /// An inset's main pass, below [`MAX_INSETS`].
    InsetMain(usize),
    /// An inset's character prepass.
    InsetCharacters(usize),
    /// The characters mirrored in water (M6 W11, the `planar_reflection` module): its one pass, the main view's
    /// kind.
    Mirror,
    /// The main view's draws with no culling verdict, at the levels the main view chose (M5 X1): what
    /// the debug views' scale views replay, so what the main view culled shows too. Compacted only
    /// on a frame that shows one.
    Unculled,
}

/// What a frame's shadow casters are tested by, in one walk for every shadow view: each cascade
/// lists a caster at its level there (`SlotCaster::levels`), a character map at its own
/// (`SlotCaster::map_level`, M5 D5).
pub(crate) struct CasterTests<'a, P> {
    pub stands: &'a [u16],
    /// The cascades drawn this frame.
    pub cascades: [bool; MAX_CASCADES],
    /// The character maps drawn this frame.
    pub maps: usize,
    /// The spot tiles drawn this frame (M5 L16).
    pub spots: [bool; MAX_SPOT_SHADOWS],
    /// Per instance slot: the cascades it casts into, the character map it draws into, the spot
    /// tiles it casts into, and what left it out of the others ([`SlotCaster`]).
    pub plan: P,
}

/// During a walk or a load, changes can be continual. After a miss, amortize the cost of
/// saving the next snapshot over at least this many frames.
const RETRY_FRAMES: u8 = 64;

/// The per-instance decisions shared by every draw of an instance. Compare exact values since
/// a disagreement can affect a pass count even if it doesn't affect a visible draw.
#[derive(Debug, PartialEq, Eq)]
struct Selection {
    verdict: Verdict,
    level: u8,
    stands: bool,
    casts: bool,
    drawn: bool,
    listed: bool,
    caster: SlotCaster,
}

#[derive(Debug, Default)]
struct WorldLists {
    /// The prefix shared by the world lists. Insets and the mirror append their own records.
    records: Option<usize>,
    shared: bool,
    maps: usize,
    slots: Vec<Selection>,
    hulls: Vec<bool>,
    /// Skip sampling for a few frames if successive frames chose different lists.
    wait: u8,
}

/// Every view's list, kept across frames (boxed by the renderer).
#[derive(Debug)]
pub(crate) struct ViewLists {
    /// Per [`ViewKind`], the groups its passes walk.
    groups: [Vec<u16>; ViewKind::ALL.len()],
    world: WorldLists,
    main: ViewList,
    scene: ViewList,
    characters: ViewList,
    cascades: [ViewList; MAX_CASCADES],
    maps: [ViewList; MAX_CHARACTER_MAPS],
    /// What the character maps' pass looks at and doesn't draw: each map looks at every caster.
    maps_left_out: PassCounts,
    /// Per spot tile (M5 L16), and what the spot pass looks at and doesn't draw: each tile drawn
    /// looks at every caster.
    spots: [ViewList; MAX_SPOT_SHADOWS],
    spots_left_out: PassCounts,
    /// Per inset: its main pass's list and its character prepass's.
    insets: [[ViewList; 2]; MAX_INSETS],
    /// The characters mirrored in water (M6 W11): compacted only on a frame that mirrors them.
    mirror: ViewList,
    /// The main view's draws unculled ([`Walk::Unculled`]): compacted only on a frame that shows a
    /// scale view.
    unculled: ViewList,
    /// The cascades compacted this frame: the others' lists are a cached cascade's, from the frame
    /// that drew it.
    cascades_drawn: [bool; MAX_CASCADES],
    /// The spot tiles compacted this frame (M5 L16), likewise.
    spots_drawn: [bool; MAX_SPOT_SHADOWS],
    /// Which of this frame's lists form runs (M5 D2, `RenderSettings::draw_runs`).
    runs: DrawRuns,
    /// The frame's run records: for each run of more than one draw, its draws' records, side by
    /// side, as the lists formed them.
    records: Vec<u32>,
    /// Level sorting on up to three jobs: main, scene prepass and all shadow views together.
    level_scratch: [Vec<Entry>; 3],
    /// Scratch for [`Self::run_stats`].
    lengths: Vec<u32>,
}

impl Default for ViewLists {
    fn default() -> Self {
        Self {
            groups: ViewKind::ALL.map(ViewKind::groups),
            world: WorldLists::default(),
            main: ViewList::default(),
            scene: ViewList::default(),
            characters: ViewList::default(),
            cascades: Default::default(),
            maps: Default::default(),
            maps_left_out: PassCounts::default(),
            spots: Default::default(),
            spots_left_out: PassCounts::default(),
            insets: Default::default(),
            mirror: ViewList::default(),
            unculled: ViewList::default(),
            cascades_drawn: [false; MAX_CASCADES],
            spots_drawn: [false; MAX_SPOT_SHADOWS],
            runs: DrawRuns::Off,
            records: Vec::new(),
            level_scratch: Default::default(),
            lengths: Vec::new(),
        }
    }
}

impl ViewLists {
    /// The next frame must compact the world's lists. Called for every change to the source
    /// draw list, including patches and changes to a material's through-hair flag.
    pub(crate) fn forget_world(&mut self) {
        if self.world.records.take().is_some() {
            self.world.wait = RETRY_FRAMES;
        }
    }

    /// The world is first in the run buffer. If every decision that went into its lists is
    /// unchanged, keep their entries, runs, counts and prefix of record indices. The transforms
    /// come from the new frame, and the other views compact anew. Returns how many records at
    /// the start of the run buffer are unchanged, including their contents.
    pub(crate) fn start_world<P, J, I>(
        &mut self,
        list: &DrawList,
        view: &ViewTests<'_, I>,
        listed: J,
        casters: &CasterTests<'_, P>,
        shared: bool,
        runs: DrawRuns,
    ) -> usize
    where
        J: Fn(u32) -> bool + Sync,
        I: Fn(u32) -> bool + Sync,
        P: Fn(u32) -> SlotCaster + Sync,
    {
        let selection = || {
            list.cullable.iter().map(|candidate| {
                let slot = candidate.slot;
                Selection {
                    verdict: view.verdict(slot),
                    level: view.level(slot),
                    stands: view.stands_here(slot),
                    casts: casters.stands.get(slot as usize).copied().unwrap_or(0) == 0,
                    drawn: (view.instance)(slot),
                    listed: listed(slot),
                    caster: (casters.plan)(slot),
                }
            })
        };
        let prior = &mut self.world;
        let same_views = self.runs == runs
            && prior.shared == shared
            && prior.maps == casters.maps
            && self.cascades_drawn == casters.cascades
            && self.spots_drawn == casters.spots;
        if let Some(end) = prior.records {
            if same_views
                && prior.hulls == view.hulls
                && prior.slots.len() == list.cullable.len()
                && prior.slots.iter().zip(selection()).all(|(a, b)| a == &b)
            {
                self.records.truncate(end);
                for list in self.insets.iter_mut().flatten().chain([&mut self.mirror, &mut self.unculled]) {
                    list.runs.clear();
                }
                return end;
            }
            prior.wait = RETRY_FRAMES;
        }
        let sample = prior.wait == 0;
        prior.shared = shared;
        prior.maps = casters.maps;
        if sample {
            prior.slots.clear();
            prior.slots.extend(selection());
            prior.hulls.clear();
            prior.hulls.extend_from_slice(view.hulls);
        } else if same_views {
            // Cascades that take turns can rule out reuse before we read a single instance.
            prior.wait -= 1;
        }
        self.begin_frame(runs);
        let characters = view.with_instance(listed);
        self.compact_world(list, view, &characters, casters, shared);
        self.world.records = sample.then_some(self.records.len());
        0
    }

    /// Starts a frame's lists: no runs, nor run records, until each list is compacted, when it
    /// forms its runs if `runs` takes its view (M5 D2).
    pub(crate) fn begin_frame(&mut self, runs: DrawRuns) {
        self.runs = runs;
        self.drop_runs();
    }

    /// Forgets the frame's runs and their records, so every draw is a call: for a frame whose run
    /// records don't fit their buffer (review RA-004).
    pub(crate) fn drop_runs(&mut self) {
        self.forget_world();
        self.records.clear();
        self.each_list_mut(|list| list.runs.clear());
    }

    /// The frame's run records: indices of draw records, a run's side by side.
    pub(crate) fn records(&self) -> &[u32] {
        &self.records
    }

    /// What this frame's lists made of their draws: every list's runs, an undrawn scene prepass's
    /// too.
    pub(crate) fn run_stats(&mut self, uploads: usize) -> RunStats {
        let Self { main, scene, characters, cascades, maps, spots, insets, mirror, lengths, .. } = self;
        let lists = [&*main, &*scene, &*characters, &*mirror]
            .into_iter()
            .chain(&*cascades)
            .chain(&*maps)
            .chain(&*spots);
        let runs = lists.chain(insets.iter().flatten()).flat_map(|list| list.runs.all());
        RunStats::of(runs, uploads, lengths)
    }

    fn each_list_mut(&mut self, mut f: impl FnMut(&mut ViewList)) {
        let Self { main, scene, characters, cascades, maps, spots, insets, mirror, unculled, .. } = self;
        [main, scene, characters, mirror, unculled].into_iter().for_each(&mut f);
        cascades.iter_mut().chain(maps).chain(spots).chain(insets.iter_mut().flatten()).for_each(f);
    }

    /// The list `walk` draws from; none for the character maps' pass or the spot pass as a whole.
    pub(crate) fn list(&self, walk: Walk) -> Option<&ViewList> {
        match walk {
            Walk::Main => Some(&self.main),
            Walk::ScenePrepass => Some(&self.scene),
            Walk::CharacterPrepass => Some(&self.characters),
            Walk::Cascade(index) => self.cascades.get(index),
            Walk::CharacterMaps => None,
            Walk::CharacterMap(map) => self.maps.get(map),
            Walk::Spots => None,
            Walk::Spot(tile) => self.spots.get(tile),
            Walk::InsetMain(index) => self.insets.get(index).map(|[main, _]| main),
            Walk::InsetCharacters(index) => self.insets.get(index).map(|[_, characters]| characters),
            Walk::Mirror => Some(&self.mirror),
            Walk::Unculled => Some(&self.unculled),
        }
    }

    /// What the pass walking `walk` looked at and didn't draw, which it counts once: a single
    /// character map's is its pass's ([`Walk::CharacterMaps`]), and a single spot tile's the spot
    /// pass's ([`Walk::Spots`]).
    pub(crate) fn left_out(&self, walk: Walk) -> PassCounts {
        match walk {
            Walk::CharacterMaps => self.maps_left_out,
            Walk::Spots => self.spots_left_out,
            Walk::CharacterMap(_) | Walk::Spot(_) => PassCounts::default(),
            walk => self.list(walk).map(|list| *list.left_out()).unwrap_or_default(),
        }
    }

    /// Compacts `walk`'s list from `list` (a view of the main view's or the character prepass's
    /// kind, the world's or an inset's), by `tests`.
    pub(crate) fn compact_view<I: Fn(u32) -> bool>(
        &mut self,
        walk: Walk,
        list: &DrawList,
        tests: &ViewTests<'_, I>,
    ) {
        let Self {
            groups,
            main,
            scene,
            characters,
            insets,
            mirror,
            unculled,
            runs,
            records,
            level_scratch,
            ..
        } = self;
        let scratch = &mut level_scratch[0];
        list.orders.warm(scratch);
        // The scene prepass shares the main view's tests: its runs, where its groups list alike.
        let (kind, target, twin) = match walk {
            Walk::Main => (ViewKind::Main, main, None),
            // A replay draws a call a draw: no runs.
            Walk::Unculled => {
                unculled.compact(ViewKind::Main, &groups[kind_index(ViewKind::Main)], list, tests, scratch);
                return;
            }
            Walk::ScenePrepass => (ViewKind::ScenePrepass, scene, Some(&*main)),
            Walk::CharacterPrepass => (ViewKind::CharacterPrepass, characters, None),
            Walk::InsetMain(index) => (ViewKind::Main, &mut insets[index][0], None),
            Walk::InsetCharacters(index) => (ViewKind::CharacterPrepass, &mut insets[index][1], None),
            Walk::Mirror => (ViewKind::Main, mirror, None),
            Walk::Cascade(_) | Walk::CharacterMaps | Walk::CharacterMap(_) | Walk::Spots | Walk::Spot(_) => {
                unreachable!("the shadow views compact together, in `compact_casters`")
            }
        };
        target.compact(kind, &groups[kind_index(kind)], list, tests, scratch);
        // The character prepasses sort nothing, so form no runs (`runs::runs_in`).
        let view = match kind {
            ViewKind::ScenePrepass => RunView::Prepass,
            ViewKind::Main => RunView::Shown,
            ViewKind::CharacterPrepass | ViewKind::Casters => return,
        };
        if runs.form_in(view) {
            target.form_runs((view, *runs), list, records, twin);
        }
    }

    /// Compacts the world's views' lists from `list` (M5 D3): the main view's and the scene
    /// prepass's by `world`, the character prepass's by `characters`, and every shadow view's by
    /// `casters`, each its own list, in parallel on the job system when the draw list is long
    /// enough to pay for it ([`PARALLEL_DRAWS`]). The lists are the same whichever runs first.
    /// With `shared` (M6 F4), the scene prepass draws the character prepass's list first, in a
    /// section of its own, so its own list leaves those surfaces out.
    pub(crate) fn compact_world<I, J, P>(
        &mut self,
        list: &DrawList,
        world: &ViewTests<'_, I>,
        characters: &ViewTests<'_, J>,
        casters: &CasterTests<'_, P>,
        shared: bool,
    ) where
        I: Fn(u32) -> bool + Sync,
        J: Fn(u32) -> bool + Sync,
        P: Fn(u32) -> SlotCaster + Sync,
    {
        let parallel = list.draws.len() >= PARALLEL_DRAWS;
        self.compact_world_as(list, world, characters, casters, shared, parallel);
    }

    /// [`Self::compact_world`], in parallel or not as `parallel` says: the lists are the same
    /// either way.
    pub(crate) fn compact_world_as<I, J, P>(
        &mut self,
        list: &DrawList,
        world: &ViewTests<'_, I>,
        characters: &ViewTests<'_, J>,
        casters: &CasterTests<'_, P>,
        shared: bool,
        parallel: bool,
    ) where
        I: Fn(u32) -> bool + Sync,
        J: Fn(u32) -> bool + Sync,
        P: Fn(u32) -> SlotCaster + Sync,
    {
        let Self {
            groups,
            main,
            scene,
            characters: listed,
            cascades,
            maps,
            maps_left_out,
            spots,
            spots_left_out,
            level_scratch,
            ..
        } = self;
        for scratch in level_scratch.iter_mut().take(if parallel { 3 } else { 1 }) {
            list.orders.warm(scratch);
        }
        let [first, second, third] = level_scratch;
        let spot_lists = (spots, spots_left_out);
        let groups = &*groups;
        let main_groups = &groups[kind_index(ViewKind::Main)];
        let scene_groups = &groups[kind_index(ViewKind::ScenePrepass)];
        let character_groups = &groups[kind_index(ViewKind::CharacterPrepass)];
        let caster_groups = &groups[kind_index(ViewKind::Casters)];
        let instance = &characters.instance;
        let drawn = shared.then_some(instance as &(dyn Fn(u32) -> bool + Sync));
        let mut scene_list = |scratch: &mut Vec<Entry>| {
            let drawn = drawn.map(|drawn| drawn as &dyn Fn(u32) -> bool);
            scene.compact_leaving(ViewKind::ScenePrepass, scene_groups, list, world, drawn, scratch);
        };
        // The character prepass has no sorted groups.
        let mut character_list = || {
            listed.compact(ViewKind::CharacterPrepass, character_groups, list, characters, &mut Vec::new());
        };
        let shadow_lists = |scratch: &mut Vec<Entry>| {
            compact_casters(
                caster_groups,
                cascades,
                (maps, maps_left_out),
                spot_lists,
                list,
                casters,
                scratch,
            );
        };
        if parallel {
            sapphire_jobs::scope_each(|scope| {
                scope.spawn(|| main.compact(ViewKind::Main, main_groups, list, world, first));
                scope.spawn(|| scene_list(second));
                scope.spawn(character_list);
                scope.spawn(|| shadow_lists(third));
            });
        } else {
            main.compact(ViewKind::Main, main_groups, list, world, first);
            scene_list(first);
            character_list();
            shadow_lists(first);
        }
        (self.cascades_drawn, self.spots_drawn) = (casters.cascades, casters.spots);
        self.form_world_runs(list, &casters.cascades, casters.maps, &casters.spots);
    }

    /// Visits each draw of every run the main view's list and the cascades and spot tiles drawn this
    /// frame formed (M5 D2), with its instance's slot and the run's length (1 for a draw alone in its group of
    /// runs): what the runs view (M5 X1, `debug_view`) tags instances by. Groups that formed no
    /// runs (runs off, or a group whose order shows) aren't visited.
    pub(crate) fn each_run_draw(&self, list: &DrawList, mut visit: impl FnMut(u32, u32)) {
        let drawn = self
            .cascades
            .iter()
            .zip(self.cascades_drawn)
            .filter_map(|(cascade, drawn)| drawn.then_some(cascade));
        let spots = self.spots.iter().zip(self.spots_drawn).filter_map(|(spot, drawn)| drawn.then_some(spot));
        for view in std::iter::once(&self.main).chain(drawn).chain(spots) {
            for format in PositionFormat::ALL {
                for variant in SurfaceVariant::DEPTH_WRITING {
                    let commands = &list.commands[format_index(format)][variant.index()];
                    let listed = view.group(Source::Static(format), variant, DrawSet::Surfaces);
                    for run in view.runs(format, variant) {
                        let entries =
                            listed.get(run.first as usize..(run.first + run.count) as usize).unwrap_or(&[]);
                        for entry in entries {
                            if let Some(command) = commands.get(entry.at as usize) {
                                visit(command.slot, run.count);
                            }
                        }
                    }
                }
            }
        }
    }

    /// Forms the world's views' runs (M5 D2) once they're compacted, in a fixed order: the main
    /// view's, the scene prepass's (which takes the main view's where they list alike), the
    /// character prepass's, then the drawn cascades', character maps' and spot tiles'.
    fn form_world_runs(
        &mut self,
        list: &DrawList,
        cascades: &[bool; MAX_CASCADES],
        maps: usize,
        spots: &[bool; MAX_SPOT_SHADOWS],
    ) {
        let Self { main, scene, runs, records, .. } = self;
        if runs.form_in(RunView::Shown) {
            main.form_runs((RunView::Shown, *runs), list, records, None);
        }
        if runs.form_in(RunView::Prepass) {
            scene.form_runs((RunView::Prepass, *runs), list, records, Some(&*main));
        }
        self.form_caster_runs(list, cascades, maps, spots);
    }

    /// Forms the drawn shadow views' runs (M5 D2), if the shadow views run.
    fn form_caster_runs(
        &mut self,
        list: &DrawList,
        drawn: &[bool; MAX_CASCADES],
        maps: usize,
        spots: &[bool; MAX_SPOT_SHADOWS],
    ) {
        let Self { cascades, maps: map_lists, spots: spot_lists, runs, records, .. } = self;
        if !runs.form_in(RunView::Shadow) {
            return;
        }
        for (cascade, &drawn) in cascades.iter_mut().zip(drawn) {
            if drawn {
                cascade.form_runs((RunView::Shadow, *runs), list, records, None);
            }
        }
        let maps = maps.min(MAX_CHARACTER_MAPS);
        map_lists[..maps]
            .iter_mut()
            .for_each(|map| map.form_runs((RunView::Shadow, *runs), list, records, None));
        for (spot, &drawn) in spot_lists.iter_mut().zip(spots) {
            if drawn {
                spot.form_runs((RunView::Shadow, *runs), list, records, None);
            }
        }
    }

    /// Compacts every shadow view's list from `list` in one walk of the casters: each cascade
    /// drawn lists the casters its test keeps, each character map drawn its character's.
    #[cfg(test)]
    pub(crate) fn compact_casters<P: Fn(u32) -> SlotCaster>(
        &mut self,
        list: &DrawList,
        tests: &CasterTests<'_, P>,
    ) {
        let Self { groups, cascades, maps, maps_left_out, spots, spots_left_out, .. } = self;
        let groups = &groups[kind_index(ViewKind::Casters)];
        let scratch = &mut self.level_scratch[0];
        list.orders.warm(scratch);
        compact_casters(
            groups,
            cascades,
            (maps, maps_left_out),
            (spots, spots_left_out),
            list,
            tests,
            scratch,
        );
        self.form_caster_runs(list, &tests.cascades, tests.maps, &tests.spots);
    }
}

/// Draw lists at least this long compact the world's views in parallel ([`ViewLists::compact_world`]);
/// shorter ones on the calling thread, which allocates nothing.
pub(crate) const PARALLEL_DRAWS: usize = 4096;

/// Compacts every shadow view's list (`cascades`, `maps`, what the maps' pass leaves out, the spot
/// tiles and what the spot pass leaves out) from `list`'s caster `groups` in one walk of the
/// casters, by `tests`.
fn compact_casters<P: Fn(u32) -> SlotCaster>(
    groups: &[u16],
    cascades: &mut [ViewList; MAX_CASCADES],
    (maps, maps_left_out): (&mut [ViewList; MAX_CHARACTER_MAPS], &mut PassCounts),
    (spots, spots_left_out): (&mut [ViewList; MAX_SPOT_SHADOWS], &mut PassCounts),
    list: &DrawList,
    tests: &CasterTests<'_, P>,
    scratch: &mut Vec<Entry>,
) {
    let drawn_maps = tests.maps.min(MAX_CHARACTER_MAPS);
    let maps = &mut maps[..drawn_maps];
    for (cascade, &drawn) in cascades.iter_mut().zip(&tests.cascades) {
        if drawn {
            cascade.clear();
        }
    }
    maps.iter_mut().for_each(ViewList::clear);
    *maps_left_out = PassCounts::default();
    for (spot, &drawn) in spots.iter_mut().zip(&tests.spots) {
        if drawn {
            spot.clear();
        }
    }
    *spots_left_out = PassCounts::default();
    if !tests.cascades.contains(&true) && maps.is_empty() && !tests.spots.contains(&true) {
        return;
    }
    let others = to_u32(drawn_maps.saturating_sub(1));
    for &index in groups {
        let index = usize::from(index);
        let (source, variant, _) = group_of(index);
        let starts = cascades.each_ref().map(ViewList::end);
        let map_starts: [u32; MAX_CHARACTER_MAPS] =
            std::array::from_fn(|map| maps.get(map).map_or(0, ViewList::end));
        let spot_starts = spots.each_ref().map(ViewList::end);
        // `levels`: the levels its submesh has triangles at (`DrawCommand::levels`).
        let mut take = |slot: u32, index: u32, levels: u8| {
            if tests.stands.get(slot as usize).copied().unwrap_or(0) != 0 {
                return;
            }
            let caster = (tests.plan)(slot);
            let map = caster.map;
            for (cascade, list) in cascades.iter_mut().enumerate() {
                if !tests.cascades[cascade] {
                    continue;
                }
                match caster.left_out(cascade) {
                    // A submesh simplified away at the cascade's level: not drawn, not looked at.
                    None => {
                        let level = caster.levels[cascade];
                        if has_level(levels, level) {
                            list.draws.push(Entry { at: index, level });
                        }
                    }
                    // Its volume is the cascade's own pick (B4's meaning); distance and size
                    // count as such.
                    Some(Verdict::Drawn | Verdict::Frustum) => {
                        list.left_out.considered += 1;
                        list.left_out.culled_by_pass += 1;
                    }
                    // Its cell's other self is looked at in its place (M6 J7b).
                    Some(Verdict::Swapped) => {}
                    Some(verdict) => {
                        list.left_out.considered += 1;
                        list.left_out.count_culled(verdict);
                    }
                }
            }
            // Each spot tile drawn takes what casts into it, at its level there (M5 L16).
            for (tile, list) in spots.iter_mut().enumerate() {
                if !tests.spots[tile] || caster.swapped {
                    continue;
                }
                if caster.spots & (1 << tile) == 0 {
                    spots_left_out.considered += 1;
                    spots_left_out.culled_by_pass += 1;
                    continue;
                }
                let level = caster.spot_levels[tile];
                if has_level(levels, level) {
                    list.draws.push(Entry { at: index, level });
                }
            }
            // A cell's rejected representation does not enter character-map accounting.
            // Keep an explicit map membership even if the cascade plan swapped this slot.
            if drawn_maps == 0 || (caster.swapped && map.is_none()) {
                return;
            }
            // Each map looks at every caster and draws its own character's.
            let skipped = match map.map(usize::from).and_then(|map| maps.get_mut(map)) {
                Some(list) => {
                    // At the map's level (M5 D5); a submesh simplified away there isn't drawn.
                    if has_level(levels, caster.map_level) {
                        list.draws.push(Entry { at: index, level: caster.map_level });
                    }
                    others
                }
                None => to_u32(drawn_maps),
            };
            maps_left_out.considered += skipped;
            maps_left_out.culled_by_pass += skipped;
        };
        let mut ordered = false;
        match source {
            Source::Static(format) => {
                let commands = &list.commands[format_index(format)][variant.index()];
                let sorted = list.orders.sorted(ViewKind::Casters, format, variant);
                match sorted.filter(|sorted| sorted.len() == commands.len()) {
                    Some(sorted) => {
                        ordered = true;
                        for &at in sorted {
                            let command = &commands[at as usize];
                            take(command.slot, at, command.levels);
                        }
                    }
                    None => commands
                        .iter()
                        .zip(0..)
                        .for_each(|(command, at)| take(command.slot, at, command.levels)),
                }
            }
            Source::Deformed => {
                let draws = &list.deformed[variant.index()];
                draws.iter().zip(0..).for_each(|(draw, at)| take(draw.slot, at, draw.levels));
            }
        }
        let mut finish = |view: &mut ViewList, start: u32| {
            view.ranges[index] = [start, view.end()];
            if let Source::Static(format) = source {
                let commands = &list.commands[format_index(format)][variant.index()];
                if ordered {
                    sort_by_level(&mut view.draws[start as usize..], commands, scratch);
                } else {
                    // Hand-built lists can lack an order. Their shadows still take the full key.
                    view.draws[start as usize..]
                        .sort_unstable_by_key(|entry| caster_key(&commands[entry.at as usize], entry.level));
                }
            }
        };
        for ((cascade, start), &drawn) in cascades.iter_mut().zip(starts).zip(&tests.cascades) {
            if drawn {
                finish(cascade, start);
            }
        }
        for (map, start) in maps.iter_mut().zip(map_starts) {
            map.ranges[index] = [start, map.end()];
        }
        for ((spot, start), &drawn) in spots.iter_mut().zip(spot_starts).zip(&tests.spots) {
            if drawn {
                finish(spot, start);
            }
        }
    }
}

/// The level is the second field of both keys, after the mesh (by rank or by handle). Filtering
/// the level-0 order leaves each mesh contiguous and already in submesh, material and record order.
/// Stably bucket just the meshes whose levels are out of order. Uniform levels need no command reads.
fn sort_by_level(draws: &mut [Entry], commands: &[DrawCommand], scratch: &mut Vec<Entry>) {
    if draws.is_sorted_by_key(|entry| entry.level) {
        return;
    }
    let mesh = |entry: &Entry| commands[entry.at as usize].mesh.index();
    for group in draws.chunk_by_mut(|a, b| mesh(a) == mesh(b)) {
        if group.is_sorted_by_key(|entry| entry.level) {
            continue;
        }
        scratch.clear();
        scratch.extend_from_slice(group);
        // Only levels that passed `has_level` enter a list.
        let mut next = [0; MAX_LEVELS];
        for entry in scratch.iter() {
            next[usize::from(entry.level)] += 1;
        }
        let mut base = 0;
        for count in &mut next {
            (*count, base) = (base, base + *count);
        }
        for &entry in scratch.iter() {
            let index = &mut next[usize::from(entry.level)];
            group[*index] = entry;
            *index += 1;
        }
    }
}

fn kind_index(kind: ViewKind) -> usize {
    match kind {
        ViewKind::Main => 0,
        ViewKind::ScenePrepass => 1,
        ViewKind::CharacterPrepass => 2,
        ViewKind::Casters => 3,
    }
}

fn to_u32(len: usize) -> u32 {
    u32::try_from(len).expect("draw and handle counts fit u32")
}

#[cfg(test)]
mod tests;
