//! Each frame's shadows, planned on the CPU: which cascades are drawn and where, who casts into
//! what, which characters draw maps and which cast capsules, which other characters' shadows each
//! character receives, which spot lights cast and which of their tiles are drawn again (M5 L16, the
//! `spots` module), and what receivers read. Its vectors are reused, so a warm frame allocates
//! nothing.

use glam::Vec3;

use super::fit::{self, CascadeFit, Frustum, LightSpace, Slope};
use super::region::{CasterRegion, KEEP_SLACK, READ_TEXELS, ReceiverRegion};
use super::spots::{self, ChosenSpot, Signature, SpotTile};
use super::{
    ATLAS_COLUMNS, CascadeCache, GpuCapsule, GpuCascade, GpuCharacterMap, GpuSpotShadow, HOLD_SHARE,
    LightLatch, MAX_CAPSULES, MAX_CASCADES, MAX_CHARACTER_MAPS, MAX_OTHERS, MAX_SPOT_SHADOWS, SPOT_COLUMNS,
    ShadowSettings, ShadowStats, ShadowUniforms,
};
use crate::bounds::Sphere;
use crate::characters::{CharacterTable, GpuReceived, HEAD_PROBE_RADIUS, RECEIVED_CAPSULE};
use crate::grass_trail::{TrailArea, trail_margin};
use crate::levels::{self, LevelSettings};
use crate::mesh_pool::{MeshRecord, MeshStreams};
use crate::pipelines::SurfaceVariant;
use crate::scene::{DrawList, InstanceSlots};
use crate::view_cull::{Culled, SIZE_RETURN, Verdict};
use crate::{CameraData, CasterReach, CharacterBody, FramePacket, ShadowRole};

/// How far a capsule's shadow reaches from it along the light, in meters (`CAPSULE_REACH` in
/// frame.wgsl).
const CAPSULE_REACH: f32 = 8.0;
/// Over how many meters a caster's weight on a receiver grows from 0 as its sphere comes to
/// overlap the receiver's in the light's view, comes toward the light past the receiver's back,
/// or comes within its shadow's reach: where its shadow can't yet touch the receiver, so the
/// weight's fade never shows.
const FALLS_ON_BAND: f32 = 0.25;
/// Over how many meters of rank a receiver's last chosen caster yields its slot to the first left
/// out: it fades out as their ranks meet, so they trade places at weight 0 (M5 L12).
const YIELD_BAND: f32 = 0.5;
/// Over how many meters of rank a caster read by its map past the cap's edge trades forms with the
/// first read by its capsule (M6 P1): each fades out as their ranks meet, so the two trade forms at
/// weight 0. Half L12's band, the narrowest of the fades: a shadow changing form shows far less than
/// one appearing, and the dip it buys falls between a receiver's second and third casters, the
/// common case in a party.
const TRADE_BAND: f32 = 0.25;
/// What a caster's rank grows by as its weight falls from 1 to 0: past any distance along the
/// light, so a caster only beginning to fall on a receiver ranks behind every whole one.
const UNSURE_RANK: f32 = 1.0e4;

/// How far the frame's wind can carry a mesh's vertices past its cooked bounds, in meters, where the sphere given
/// holds every point its plant samples the local air at (its world bounds and its root): foliage's margin
/// (`foliage::WindPush::margin`, padded by the volumes meeting it, M6 Y1c), 0 for every other mesh.
pub(crate) type WindMargin<'a> = dyn Fn(&MeshRecord, &Sphere) -> f32 + 'a;

/// What each instance slot casts into this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SlotCaster {
    /// Bit `i`: the instance is drawn into cascade `i`.
    pub cascades: u8,
    /// The character map it is drawn into, if any.
    pub map: Option<u8>,
    /// Bit `i`: cascade `i` is drawn and its volume holds the instance (M5 D3): those of these not
    /// in [`Self::cascades`] left it out by distance or by size. A caster reaching the fresh
    /// cascades alone (M6 H5, `CasterReach::Fresh`) is held by no cached one, so
    /// [`Self::left_out`] reports a cached cascade's volume as what left it out
    /// ([`Verdict::Frustum`]).
    pub held: u8,
    /// Bit `i`: cascade `i` is drawn fresh and would draw the instance by its fit, distance and size, but the
    /// receivers in view left it out (M6 S1g, [`CasterCulling::View`](super::CasterCulling::View)): a cascade such
    /// an instance alone casts into is still drawn, empty, as the fit's cull draws it, so the receivers read its new
    /// fit as they would.
    pub culled: u8,
    /// Past the tier's distance (`view_cull`): no cascade draws it.
    pub far: bool,
    /// Swapped for its zone cell's proxy, or a proxy out for its cell's instances (M6 J7b,
    /// `Culled::swapped`): no cascade or spot tile draws it, and none counts it as looked at.
    pub swapped: bool,
    /// Per cascade: the level of detail it draws the instance at (M5 D4, `levels::cascade_level`),
    /// by the cascade's texel alone, or would draw it at where the receivers in view left it out (M6 S1g,
    /// [`Self::culled`]); 0 where it doesn't draw it, for a character and for whatever draws level 0 alone.
    pub levels: [u8; MAX_CASCADES],
    /// The level its character map draws it at (M5 D5), by the map's texel as a cascade chooses:
    /// 0 for a character that stays whole, and where no map draws it.
    pub map_level: u8,
    /// Bit `i`: the instance is drawn into spot tile `i` (M5 L16), which is drawn this frame.
    pub spots: u8,
    /// Per spot tile: the level it draws the instance at, by the tile's texel where it stands, as a
    /// cascade's; 0 where it doesn't draw it.
    pub spot_levels: [u8; MAX_SPOT_SHADOWS],
}

/// What the cascades' maps hold of one instance slot, as they were last drawn (M5 D8): what a
/// cascade that keeps compares the frame's casters with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct KeptCaster {
    /// Bit `i`: cascade `i`'s map holds it, at `levels[i]`.
    pub maps: u8,
    pub levels: [u8; MAX_CASCADES],
}

impl SlotCaster {
    /// Bit `i`: cascade `i` draws the instance by its fit, distance and size, whether or not the receivers in view
    /// left it out (M6 S1g): what a kept map is judged by.
    pub(crate) fn fitted(&self) -> u8 {
        self.cascades | self.culled
    }

    /// Why cascade `cascade` doesn't draw the instance, by the first test that left it out: its
    /// volume ([`Verdict::Frustum`], the cascade's own pick), the tier's distance, then its size in
    /// the cascade's texels; `None` if it draws it.
    pub(crate) fn left_out(&self, cascade: usize) -> Option<Verdict> {
        let bit = 1 << cascade;
        if self.cascades & bit != 0 {
            None
        } else if self.swapped {
            Some(Verdict::Swapped)
        } else if self.held & bit == 0 {
            Some(Verdict::Frustum)
        } else if self.far {
            Some(Verdict::Distance)
        } else {
            Some(Verdict::Size)
        }
    }
}

/// What the shadow plan culls casters by beyond each cascade's volume (M5 D3, `view_cull`): the
/// frame's far and kept instances, and the least size in a cascade's texels (0 for none); and what
/// it chooses their levels of detail by (M5 D4): the frame's settings, and what draws level 0
/// alone ([`Culled::whole`]); and a scale debug view's cull pose (M5 X1), which the cascades fit
/// and cull by in the main view's camera's place; and what the foliage field casts (M6 G2a), and
/// whether terrain does (M6 W13a).
#[derive(Clone, Copy, Debug)]
pub(crate) struct CasterCull<'a> {
    pub culled: Culled<'a>,
    pub least_texels: f32,
    pub levels: LevelSettings,
    pub pose: Option<&'a CameraData>,
    pub field: FieldCasters,
    /// Terrain casts (M6 W13a): its patches hold no instance slot, and the renderer chooses each
    /// cascade's after the plan, so any cascade may hold them and none is skipped as empty.
    pub terrain: bool,
    /// Where terrain casts, what a balanced refit's second half (M6 S1f) draws its patches by.
    pub terrain_hold: Option<TerrainHold>,
    /// Where grass's trail moves a plant (M6 S1g, `GrassTrail::stirred`), which moves an entity's foliage rooted there
    /// as the wind does, and grows its sphere as the main view's culling does (`grass_trail::trail_margin`); `None`
    /// for nowhere.
    pub trail: Option<&'a TrailArea>,
}

/// What terrain's patches a balanced refit's first half listed stand on (M6 S1f,
/// [`CascadeRefit::Balanced`](crate::shadows::CascadeRefit::Balanced)): its second half draws them as listed, from
/// the eye they were chosen from, so it draws what the first half's frame would only while every page they read stays
/// resident and no tile was edited. A page leaves only past [`PAGE_RETURN`](crate::terrain::PAGE_RETURN) × its reach
/// from the eye, and the patches that read pages lie within the reach: an eye that moved less than the margin between
/// leaves every one in place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TerrainHold {
    /// The main view's eye across the ground, x and z.
    pub eye: glam::Vec2,
    /// How far it may move before a page a patch reads may leave: the reach × (`PAGE_RETURN` − 1).
    pub margin: f32,
    /// Tiles edited since the terrain was set, counted (M6 W14b).
    pub edits: u64,
}

/// What a balanced refit's first half drew of what holds no instance slot (M6 S1f): the field's turn and terrain's
/// hold. Its second half draws the rest as listed then only while both stand ([`Self::stands`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct HeldCasts {
    field: u64,
    terrain: Option<TerrainHold>,
}

impl HeldCasts {
    /// Whether what a first half listed at `self` still draws as listed at `now`: the field laid out as it was, and
    /// terrain's pages and tiles as they were.
    fn stands(&self, now: &HeldCasts) -> bool {
        self.field == now.field && TerrainHold::stands(self.terrain, now.terrain)
    }
}

impl TerrainHold {
    /// Whether terrain's patches chosen under `then` still draw as chosen under `now`: its pages and tiles as they
    /// were (M6 S1f; a map replayed from its eye, M6 S1g).
    fn stands(then: Option<TerrainHold>, now: Option<TerrainHold>) -> bool {
        match (then, now) {
            (None, None) => true,
            (Some(then), Some(now)) => then.edits == now.edits && then.eye.distance(now.eye) <= then.margin,
            _ => false,
        }
    }
}

impl CasterCull<'_> {
    /// No culling beyond the cascades' volumes, and every caster at level 0.
    #[cfg(test)]
    pub(crate) const NONE: CasterCull<'static> = CasterCull {
        culled: Culled::NONE,
        least_texels: 0.0,
        levels: LevelSettings::ON,
        pose: None,
        field: FieldCasters::NONE,
        terrain: false,
        terrain_hold: None,
        trail: None,
    };
}

/// What the foliage field (M6 G2a) casts into the cascades and the spot tiles (M6 G2d), whose plants
/// hold no instance slot: the field culls them for each cascade and spot tile drawn after the plan, so
/// the plan keeps its maps by these alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FieldCasters {
    /// It has plants placed of a kind that casts, which any cascade may hold: none is skipped as
    /// empty.
    pub placed: bool,
    /// Some of them move in the frame's wind: with a cache that keeps, the fresh cascades are drawn
    /// every frame, as for a windy instance.
    pub windy: bool,
    /// Some of them are rooted where grass's trail moves a plant (M6 S1g, `GrassTrail::stirred`: its bend, its flatten
    /// or its cut not at rest, this frame or as the last frame that ran left it): with a cache that keeps, the fresh
    /// cascades are drawn this frame, as in the wind.
    pub trailed: bool,
    /// The cascades whose kept maps no longer hold what the field would cast into them, since a chunk
    /// changed its casting level after they drew (M6 W28c): those whose map holds it at another level, and
    /// those whose fit holds it where their map lacks it at its new one (every cascade with
    /// `FieldSettings::cast_masks` off, as before, and for a texture a casting kind reads). They are
    /// stale.
    pub changed: u8,
    /// Per spot tile (M6 G2d), what the field casts into it: a signature of its casting chunks in the
    /// tile's view (each one's cell, the cell's placing, its place in the cell and the level it casts
    /// at), folded into the tile's own; 0 where it casts nothing there.
    pub spots: [u64; MAX_SPOT_SHADOWS],
    /// Bit `i`: some of what it casts into spot tile `i` moves in the frame's wind, so the tile is
    /// drawn every frame, as for a windy instance.
    pub spots_windy: u8,
    /// Turned whenever the casting chunks a balanced refit's first half kept may lie elsewhere in its buffer or cast
    /// otherwise: a cell holding them placed again or taken, the plants laid out again, its kinds set again, or a
    /// texture a casting kind reads changed (M6 S1f). Its second half draws them as listed only while it holds.
    pub turn: u64,
}

impl FieldCasters {
    /// No field.
    pub(crate) const NONE: FieldCasters = FieldCasters {
        placed: false,
        windy: false,
        trailed: false,
        changed: 0,
        spots: [0; MAX_SPOT_SHADOWS],
        spots_windy: 0,
        turn: 0,
    };
}

/// Which half of a held cascade's refit a frame draws (M6 S1b, [`ShadowPlan::refits`]; the `shadows` module
/// docs' "Refits over two frames").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RefitHalf {
    /// The first half of its casters into the refit map, cleared, while receivers read the old fit and map.
    First,
    /// On its next turn: the refit map copied into the cascade's layer, then the rest of its casters into that
    /// layer, the foliage field's and terrain's among them (balanced, M6 S1f, the rest of theirs); receivers read the
    /// new fit from this frame.
    Second,
}

/// The halves of a balanced refit a frame draws, at most one of each (M6 S1f,
/// [`CascadeRefit::Balanced`](crate::shadows::CascadeRefit::Balanced)): what the foliage field and terrain split their
/// casters by. Each with its cascade and the refit's serial, which ties a second half to the first that listed its
/// share.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct BalancedHalves {
    /// A first half: its cascade, the new fit and the refit's serial.
    pub first: Option<(usize, CascadeFit, u64)>,
    /// A second half: its cascade and the refit's serial.
    pub second: Option<(usize, u64)>,
}

/// A held cascade whose refit's first half a frame drew into the refit map (M6 S1b): its next turn draws the
/// second.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Refitting {
    cascade: usize,
    fit: CascadeFit,
    /// What its first half drew may no longer be what its casters draw (an instance it drew moved, left or took
    /// another mesh between its halves, or every kept map was forgotten): its second turn draws it whole.
    spoiled: bool,
    /// Counted over the plan's life (M6 S1f): what the field and terrain know a balanced refit's halves by.
    serial: u64,
    /// Balanced (M6 S1f), what its first half listed of the field and terrain, which its second draws as listed.
    held: HeldCasts,
}

/// Where an instance stands, as a key (M6 S1b, [`ShadowPlan::split_casters`]): its world bounds' centre and radius,
/// each as the unsigned integer that orders as the f32's total order. Unlike its slot and its mesh's handle, which
/// follow the order streaming hands them out in, it is the same from run to run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Place([u32; 4]);

impl Place {
    const MAX: Place = Place([u32::MAX; 4]);

    /// The live instance in `slot`'s: by its world bounds, or its origin where its mesh isn't in `meshes`.
    fn of(slots: &InstanceSlots, slot: u32, meshes: &[MeshRecord]) -> Place {
        let sphere = slots.world_bounds(slot, meshes).unwrap_or_else(|| Sphere {
            center: slots.transform(slot).map_or(Vec3::ZERO, |transform| transform.w_axis.truncate()),
            radius: 0.0,
        });
        let key = |value: f32| {
            let bits = value.to_bits();
            if bits >> 31 == 1 { !bits } else { bits | 1 << 31 }
        };
        Place([key(sphere.center.x), key(sphere.center.y), key(sphere.center.z), key(sphere.radius)])
    }
}

/// A caster of a refit's first half, with what its halves are taken by (M6 S1b, [`ShadowPlan::split_casters`]).
#[derive(Clone, Copy, Debug)]
struct SplitCaster {
    slot: u32,
    /// Its mesh's index, a mesh past the table's end as the last.
    mesh: usize,
    /// At its level in the cascade.
    triangles: u64,
    place: Place,
    /// Its mesh's: the least place among the mesh's casters in the cascade, then their triangles.
    mesh_key: (Place, u64),
}

/// Whether an instance slot is a character this frame (it has an entry in the character
/// buffer), and the character group it belongs to if that casts a shadow of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SlotCharacter {
    #[default]
    Environment,
    Character(Option<u32>),
}

/// A character casting a shadow of its own this frame: its instances share `body`.
#[derive(Clone, Copy, Debug)]
struct CharacterGroup {
    body: CharacterBody,
    /// Around its body and its instances' bounds, world space.
    sphere: Sphere,
    /// From the camera to the sphere's nearest point, for choosing who gets maps.
    distance: f32,
    cast: Cast,
}

/// What a character casts its own shadow with this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cast {
    /// A tile of the character atlas (desktop).
    Map(u8),
    /// Its body's capsule, the receivers' capsule of this index.
    Capsule(u8),
    /// Nothing: past the shadow distance, or past the budgets.
    Nothing,
}

/// A frame's shadows (see the module docs) and the cascades as last drawn, which later frames
/// reuse.
#[derive(Debug, Default)]
pub(crate) struct ShadowPlan {
    /// Per cascade: how it was last drawn, while still valid.
    cached: [Option<CascadeFit>; MAX_CASCADES],
    /// The quantized key light the cascades are cast along: the step last taken, which the latch
    /// holds (M6 S1).
    light: Option<Slope>,
    /// The quantized key light as the last frame planned with a view saw it, taken or not.
    newest: Option<Slope>,
    /// Frames planned with a view since the light was last taken.
    since_taken: u32,
    /// The last frame planned had no view: the next takes the newest light at once.
    unseen: bool,
    /// Per cascade: its map holds nothing, since nothing cast into it when it was last drawn.
    empty: [bool; MAX_CASCADES],
    /// Frames planned since the renderer was created: whose turn it is.
    turn: u64,
    /// Per cascade: drawn this frame, under this fit (a refit's half into the refit map among them, M6 S1b).
    pub drawn: [Option<CascadeFit>; MAX_CASCADES],
    /// Per cascade drawn this frame: the half of a held cascade's refit it draws (M6 S1b), or `None` drawn whole
    /// into its layer. At most one half a frame.
    pub refits: [Option<RefitHalf>; MAX_CASCADES],
    /// The refit whose first half an earlier frame drew (M6 S1b), till its second half: one at a time.
    refitting: Option<Refitting>,
    /// The refits begun over the plan's life (M6 S1f): the last one's serial.
    refit_serial: u64,
    /// Per cascade drawing a half of its refit this frame, the refit's serial (M6 S1f).
    serials: [u64; MAX_CASCADES],
    /// A second half's this frame (M6 S1f): what its first half listed of the field and terrain.
    second_held: HeldCasts,
    /// The frame planned splits its refits with the halves balanced (M6 S1f, [`ShadowSettings::balances_refits`]).
    balanced: bool,
    /// Per instance slot, for `refitting`: 1 + the level its first half drew the instance at, 0 where it didn't.
    first_half: Vec<u8>,
    /// Per instance slot, this frame, bit `i`: it casts into cascade `i` under its new fit, but in the other half
    /// of its refit (M6 S1b): left out of its list, and counted as no cull.
    split_out: Vec<u8>,
    /// Per mesh, a first half's scratch: its casters' triangles in the cascade and the least place among them (M6
    /// S1b).
    split_meshes: Vec<(u64, Place)>,
    /// A first half's scratch: the cascade's casters, in the order its halves take them (M6 S1b).
    split_order: Vec<SplitCaster>,
    /// The receivers in view this frame (M6 S1g, [`ShadowSettings::culls_to_view`]): what the cascades drawn fresh
    /// cull their casters to, where `regioned`.
    region: ReceiverRegion,
    /// The frame culls the fresh cascades' casters to `region` (M6 S1g).
    regioned: bool,
    /// The cascades drawn fresh this frame, the first so many (M6 S1g).
    fresh: usize,
    /// Per cascade: the region its map's casters were culled to when it was last drawn (M6 S1g), where bit `i` of
    /// `culled` is set; a map drawn by its fit alone holds every caster any region needs.
    culled_to: [ReceiverRegion; MAX_CASCADES],
    culled: u8,
    /// Per fresh cascade: the eye its map's casters were last chosen from, drawn because the fits' cull would draw it,
    /// and terrain's hold then (M6 S1g): what a map drawn again only because the receivers left the region it was
    /// culled to chooses its casters by, so it draws what the fits' cull keeps in that map.
    cast_eyes: [Vec3; MAX_CASCADES],
    cast_holds: [Option<TerrainHold>; MAX_CASCADES],
    /// Bit `i`: fresh cascade `i` is drawn this frame only because the receivers in view left the region its map was
    /// culled to, where the fits' cull keeps it (M6 S1g): its casters are chosen from `cast_eyes[i]`.
    replayed: u8,
    /// Bit `i`: fresh cascade `i` was replayed on a frame that was lost (M6 S1g), so its map still holds what it held,
    /// the fits' kept map within the region it was culled to before: the next frame replays it again.
    replay_owed: u8,
    /// Terrain's hold this frame (M6 S1g), what a replayed map's eye is checked against.
    terrain_now: Option<TerrainHold>,
    /// Per cascade: where its slice of the view begins this frame, in metres from the eye along it (M6 line 51),
    /// what the foliage field chooses a cascade's canopy proxies by.
    pub starts: [f32; MAX_CASCADES],
    /// Per cascade: the fit its casters are tested in this frame, drawn or not. Drawing in turns,
    /// only those drawn have one; a cache that keeps tests every cascade's, to see what changed.
    fits: [Option<CascadeFit>; MAX_CASCADES],
    /// Per cascade (M5 D8, a cache that keeps): what its map holds is no longer what its casters
    /// would draw, since something in it moved, came, left or changed its level after it drew.
    stale: [bool; MAX_CASCADES],
    /// The draw list's build `cutout` was listed from ([`Self::follow_list`]): a new one lists it
    /// again, and leaves no map stale by itself.
    list_build: Option<u32>,
    /// Per instance slot: what the maps hold of it.
    kept: Vec<KeptCaster>,
    /// Per instance slot, this frame: it changes its depth without the plan seeing it (skinned or
    /// morphed, moved this frame, or reading a texture on a frame a texture changed).
    moving: Vec<bool>,
    /// Cascades holding foliage rooted where the trail moves a plant (M6 S1g). GrassTrail::stirred
    /// already includes the last frame that ran, so the fresh maps draw the return to rest too.
    trailed_maps: u8,
    /// Per instance slot, this frame: foliage the wind carries, which the fresh cascades draw again
    /// every frame and the cached ones leave at rest (the module docs).
    windy: Vec<bool>,
    /// Fresh cascades drawn with displaced foliage. They owe one more draw when the wind stops.
    windy_maps: u8,
    /// The cache the last frame planned with.
    cache: CascadeCache,
    /// Bit `m % 64` of word `m / 64`: a texture material `m` binds was raised, lowered or rewritten
    /// since the last frame planned, so what casts through it reading a texture may cast other depth.
    textures_changed: Vec<u64>,
    /// Per material, included in the signature of tiles with a caster that reads its texture.
    /// A tile out of view on the frame of a rewrite may still be in the atlas when it returns.
    texture_revisions: Vec<u32>,
    /// Some bit of `textures_changed` is set.
    any_texture_changed: bool,
    /// Bit `i`: cached cascade `i` is drawn this frame under the fit it already had.
    redrawn: u8,
    /// Bit `i`: the foliage field's change of a chunk's casting level left cascade `i` stale this frame
    /// (M6 W28c, a cache that keeps; [`ShadowStats::field_restaled`]).
    field_restaled: u8,
    /// For the draw list's build in `list_build`: each material and instance slot that casts through
    /// it by a pipeline that reads a texture (alpha-tested foliage, masked anime character variants),
    /// whose levels stream, sorted by material, once each.
    cutout: Vec<(u32, u32)>,
    /// Per instance slot, this frame: it casts through a pipeline that reads a texture that changed
    /// (the materials in `textures_changed`).
    read_changed: Vec<bool>,
    /// This frame's character maps, by index.
    pub maps: Vec<CascadeFit>,
    /// Per instance slot: what it casts into.
    pub casters: Vec<SlotCaster>,
    /// Per instance slot, bit `i`: below the least size in cascade `i`'s texels when last tested
    /// (with hysteresis).
    small: Vec<u8>,
    /// Per instance slot: a character or not.
    characters: Vec<SlotCharacter>,
    groups: Vec<CharacterGroup>,
    /// The groups' indices, nearest the camera first.
    order: Vec<u32>,
    /// Per group: the other characters' shadows it receives (M5 L12).
    pub received: Vec<GpuReceived>,
    /// A receiver's casters as [`Self::receive`] ranks them.
    candidates: Vec<Candidate>,
    /// The spot layer's tiles as last drawn (M5 L16): what each holds, kept across frames.
    tiles: [SpotTile; MAX_SPOT_SHADOWS],
    /// This frame's spots, nearest the camera first, each with its tile.
    pub spots: Vec<ChosenSpot>,
    /// Scratch for choosing them.
    spot_candidates: Vec<spots::Candidate>,
    /// The spot pass clears the whole layer this frame: every tile a spot holds is drawn again.
    pub spot_clear: bool,
    /// Flagged spots too wide to cast were logged: once.
    warned_wide: bool,
    /// What receivers read.
    pub uniforms: ShadowUniforms,
    /// The frame has a main view: there is something to draw.
    pub active: bool,
    pub stats: ShadowStats,
}

impl ShadowPlan {
    /// Plans the frame of `packet` with `settings`: the quantized key light, the cascades, the
    /// casters and the receivers' uniforms. `slots` has the packet's instance deltas applied,
    /// `meshes` are the pool's records, `wind_margin` how far the frame's wind can carry each
    /// mesh's vertices past its bounds (foliage's; 0 for the rest), `list` the frame's draw list
    /// (for the stats' counts), `characters` the frame's characters as the character buffer
    /// resolved them, `atlas` the character atlas's size in texels, `cull` what view culling
    /// leaves out of every cascade (M5 D3), and `capsules` the most characters that cast capsules
    /// (M5 L18: [`MAX_CAPSULES`] with capsule bins on, 16 with them off).
    #[expect(clippy::too_many_arguments, reason = "the frame's inputs, each read once")]
    pub(crate) fn update(
        &mut self,
        settings: &ShadowSettings,
        packet: &FramePacket,
        slots: &InstanceSlots,
        meshes: &[MeshRecord],
        wind_margin: &WindMargin<'_>,
        list: &DrawList,
        characters: CharacterTable<'_>,
        atlas: (u32, u32),
        cull: CasterCull<'_>,
        capsules: usize,
    ) {
        profiling::scope!("ShadowPlan::update");
        self.drawn = [None; MAX_CASCADES];
        self.refits = [None; MAX_CASCADES];
        self.field_restaled = 0;
        self.maps.clear();
        let Some(view) = packet.main_view() else {
            // Nothing draws, and the frames before and after may be far apart: the next frame
            // with a view draws every cascade.
            self.active = false;
            self.cached = [None; MAX_CASCADES];
            self.refitting = None;
            self.unseen = true;
            self.received.clear();
            self.spots.clear();
            self.mark_read_changed(slots.len(), false);
            return;
        };
        self.active = true;
        self.mark_read_changed(slots.len(), true);
        let camera = cull.pose.unwrap_or(&view.camera);
        let light = self.take_light(settings.light_latch, Slope::of(-packet.sun.direction), view.cut);
        let light = LightSpace::new(light.toward());
        if self.cache != settings.cache {
            // What the maps hold was never kept drawing in turns (M5 D8).
            self.forget_kept();
            self.cache = settings.cache;
        }
        let keeps = settings.cache.keeps();
        self.balanced = settings.balances_refits();
        let held = HeldCasts { field: cull.field.turn, terrain: cull.terrain_hold };
        self.terrain_now = cull.terrain_hold;
        if keeps {
            self.fit_kept_cascades(settings, camera, light, held);
        } else {
            self.plan_cascades(settings, camera, light);
        }
        self.fresh = (settings.cascades - settings.cached_cascades.min(settings.cascades)) as usize;
        // The receivers in view (M6 S1g): the main view's own camera, never a scale view's cull pose, which fits and
        // culls where the passes don't draw from; and no inset, whose instances read the maps far from the view.
        let reach = settings.distance as f32;
        self.regioned = settings.culls_to_view()
            && cull.pose.is_none()
            && packet.insets.is_empty()
            && self.region.of_view(&view.camera, reach, &light);
        let (field, terrain) = (cull.field, cull.terrain);
        self.classify(characters, slots, (meshes, wind_margin), settings, camera, light, cull, capsules);
        if keeps {
            self.choose_kept_cascades(settings, slots, field, held);
        }
        self.receive(settings, light);
        self.split_casters(slots, meshes);
        self.finalize_draws(list, settings, field.placed || terrain);
        if keeps {
            self.settle_kept_cascades(slots);
        }
        self.record_culled(camera.position);
        self.mark_read_changed(slots.len(), false);
        self.uniforms = self.pack(settings, camera, light, characters.count, atlas);
    }

    /// The light the frame's shadows are cast along (M6 S1): the newest quantized key light,
    /// `newest`, where the latch takes it, at once on a cut (`cut`), on the first frame with a view
    /// and after one without, else the one held. Taking it forgets every cached fit, and a new one
    /// counts as a step; a step of the light the latch holds back counts as held.
    fn take_light(&mut self, latch: LightLatch, newest: Slope, cut: bool) -> Slope {
        let stepped = self.newest.is_some_and(|before| before != newest);
        self.newest = Some(newest);
        self.since_taken = self.since_taken.saturating_add(1);
        let unseen = std::mem::take(&mut self.unseen);
        let take = self.light.is_none_or(|held| cut || unseen || latch.takes(self.since_taken, held, newest));
        let step = take && self.light.is_some_and(|held| held != newest);
        if take {
            self.cached = [None; MAX_CASCADES];
            self.refitting = None;
            self.light = Some(newest);
            self.since_taken = 0;
        }
        let held = stepped && self.light != Some(newest);
        self.stats.light_steps += u32::from(step);
        self.stats.light_steps_held += u32::from(held);
        self.stats.light_stepped = step;
        self.stats.light_step_held = held;
        self.light.unwrap_or(newest)
    }

    /// Follows the draw list (M5 D8): after a build other than the last one seen (`build`, the
    /// scene's count of them), which slots cast through a pipeline that reads a texture, and through
    /// which material, is listed again from `list`. What came, went or changed mesh the slots say ([`InstanceSlots::freed`],
    /// [`InstanceSlots::meshed`]); a material replaced in place calls [`Self::forget_kept`]; the
    /// rest a build follows (meshes uploaded or moved in the pool, characters' fades) casts the same.
    pub(crate) fn follow_list(&mut self, build: u32, list: &DrawList) {
        if self.list_build == Some(build) {
            return;
        }
        self.list_build = Some(build);
        self.cutout.clear();
        let cut = SurfaceVariant::CHARACTER_ALPHA_TEST
            .into_iter()
            .chain([SurfaceVariant::foliage(crate::pipelines::Coverage::AlphaTest)]);
        for variant in cut {
            let commands = list.commands.iter().flat_map(|commands| &commands[variant.index()]);
            let statics = commands.map(|command| (command.material, command.slot));
            let deformed = list.deformed[variant.index()].iter().map(|draw| (draw.material, draw.slot));
            let casters = statics.chain(deformed).map(|(material, slot)| (material.index() as u32, slot));
            self.cutout.extend(casters);
        }
        // In place (a stable sort allocates); the pairs are whole keys, so unstable is stable.
        self.cutout.sort_unstable();
        self.cutout.dedup();
    }

    /// Forgets what every cascade's map holds (M5 D8), so each is drawn again on its next turn: a
    /// mesh or material was replaced in place, or the shaders were rebuilt, which the plan can't see
    /// in its casters.
    pub(crate) fn forget_kept(&mut self) {
        self.stale = [true; MAX_CASCADES];
        // A refit's first half drew what its casters were (M6 S1b): its second draws it whole.
        if let Some(refitting) = &mut self.refitting {
            refitting.spoiled = true;
        }
    }

    /// Notes that a texture material `material` (its index) binds was raised, lowered or rewritten
    /// (M5 D8): the casters that read it as they cast leave their cascades and spot tiles stale on
    /// the next frame planned, and no others.
    pub(crate) fn texture_changed(&mut self, material: u32) {
        let (word, bit) = (material as usize / 64, material % 64);
        if self.textures_changed.len() <= word {
            self.textures_changed.resize(word + 1, 0);
            self.texture_revisions.resize((word + 1) * 64, 0);
        }
        let revision = &mut self.texture_revisions[material as usize];
        *revision = revision.wrapping_add(1);
        self.textures_changed[word] |= 1 << bit;
        self.any_texture_changed = true;
    }

    /// Marks (`mark`) the slots that cast through a material whose texture changed, in `read_changed`
    /// sized for `slots` slots, or unmarks them and forgets the changes: one binary search of
    /// `cutout` per material changed, and a step per slot casting through it.
    fn mark_read_changed(&mut self, slots: usize, mark: bool) {
        if self.read_changed.len() != slots {
            self.read_changed.resize(slots, false);
        }
        if !self.any_texture_changed {
            return;
        }
        for (word, &bits) in self.textures_changed.iter().enumerate() {
            let mut bits = bits;
            while bits != 0 {
                let material = (word * 64) as u32 + bits.trailing_zeros();
                bits &= bits - 1;
                let first = self.cutout.partition_point(|&(cut, _)| cut < material);
                for &(_, slot) in self.cutout[first..].iter().take_while(|&&(cut, _)| cut == material) {
                    if let Some(read) = self.read_changed.get_mut(slot as usize) {
                        *read = mark;
                    }
                }
            }
        }
        if !mark {
            self.textures_changed.iter_mut().for_each(|word| *word = 0);
            self.any_texture_changed = false;
        }
    }

    /// Chooses the frame's spot lights from `packet` (M5 L16; the `spots` module): at most
    /// `settings.spots` flagged spots whose cone reaches the main view, nearest the camera first,
    /// each given a tile, the one that holds its drawing where one does. Before the local lights
    /// are packed, which carry each one's tile ([`Self::spot_tiles`]); [`Self::update`] then says
    /// which tiles are drawn again.
    pub(crate) fn choose_spots(&mut self, settings: &ShadowSettings, packet: &FramePacket) {
        let Some(view) = packet.main_view() else {
            self.spots.clear();
            return;
        };
        let count = settings.spot_count();
        let too_wide = spots::choose(
            &packet.lights,
            &view.camera,
            (count, settings.spot_resolution()),
            &self.tiles,
            &mut self.spot_candidates,
            &mut self.spots,
        );
        if too_wide > 0 && !std::mem::replace(&mut self.warned_wide, true) {
            tracing::warn!(
                target: crate::LOG_TARGET,
                lights = too_wide,
                "a spot light asks for a shadow with a cone wider than 120°: it casts none"
            );
        }
        self.stats.spots_too_wide = too_wide;
    }

    /// This frame's spots' tiles: each chosen light's index in the packet and its tile.
    pub(crate) fn spot_tiles(&self) -> impl Iterator<Item = (u32, u8)> + '_ {
        self.spots.iter().map(|spot| (spot.light, spot.tile))
    }

    /// Forgets what every spot tile holds, so each spot's is drawn again: a mesh was replaced in
    /// place, which the tiles' signatures can't see.
    pub(crate) fn forget_spots(&mut self) {
        self.tiles = [SpotTile::default(); MAX_SPOT_SHADOWS];
    }

    /// Bit `i`: spot tile `i` is drawn this frame.
    pub(crate) fn spots_drawn(&self) -> u8 {
        self.spots.iter().filter(|spot| spot.redraw).fold(0, |bits, spot| bits | 1 << spot.tile)
    }

    /// Takes back what this plan kept of the cascades it drew, which were never drawn: their
    /// frame was prepared but its passes didn't run (never recorded, or recorded into a graph
    /// that was dropped, rejected or sized to nothing; M1 review RA-001). Their maps hold what
    /// they held before, so neither the fits cached for them nor the knowledge that they're
    /// empty holds: the next frame draws (and clears) each of them again. The other cascades
    /// keep what earlier frames that ran drew.
    pub(crate) fn not_drawn(&mut self) {
        for (index, drawn) in self.drawn.iter().enumerate() {
            if drawn.is_none() {
                continue;
            }
            // A replayed map (M6 S1g) stands in for one the fits' cull keeps, which keeps its fit: drawn again from
            // the next frame's eye, it would hold casters chosen from that eye where the fits' holds its own. Its fit
            // stands; the next frame owes it a replay from the eye its casters were chosen from.
            if self.replayed & 1 << index != 0 {
                self.replay_owed |= 1 << index;
                continue;
            }
            // Kept too (M5 D8): what the plan kept of its map is of what the lost frame would have
            // drawn, so it's fitted and drawn again, as drawing in turns does.
            self.empty[index] = false;
            self.cached[index] = None;
        }
        // A refit's first half it drew into the refit map is lost with it, and the fit drawn again whole (M6 S1b).
        // A frame between the halves drew nothing of it: the refit map still holds the first half, so the second
        // comes on its turn (a walk losing frames between them would otherwise never see one through). A second
        // half on a lost frame goes with its cascade's kept map, cleared above, so the counted walks, which lose six
        // frames in seven, draw none (the spec's S1f note).
        if self.refitting.is_some_and(|refitting| self.refits[refitting.cascade] == Some(RefitHalf::First)) {
            self.refitting = None;
        }
        // The spot tiles it drew hold what they held, and a cleared layer what it held before.
        if self.spot_clear {
            self.forget_spots();
        }
        for spot in self.spots.iter().filter(|spot| spot.redraw) {
            self.tiles[spot.tile as usize] = SpotTile::default();
        }
    }

    /// Fits the cascades for `camera` and picks the ones drawn this frame: the fresh ones
    /// always, a cached one on its turn, when it was never drawn, or once the view has moved an
    /// eighth of its width (a quarter of its radius) since it was ([`Self::skip_empty`] leaves some
    /// out again).
    fn plan_cascades(&mut self, settings: &ShadowSettings, camera: &CameraData, light: LightSpace) {
        let cascades = settings.cascades as usize;
        let frustum = Frustum::of(camera);
        let splits = fit::split_distances(frustum.near, settings.distance as f32, cascades);
        let fresh = cascades - settings.cached_cascades as usize;
        let period = u64::from(settings.cached_cascades).max(2);
        let turn = self.turn;
        self.turn += 1;
        self.redrawn = 0;
        let mut from = frustum.near;
        for (index, &to) in splits.iter().enumerate().take(cascades) {
            let sphere = fit::slice_sphere(camera, &frustum, from, to);
            self.starts[index] = from;
            from = to;
            let desired = CascadeFit::new(light, sphere, settings.resolution);
            if index >= fresh && self.cached[index] == Some(desired) {
                self.redrawn |= 1 << index;
            }
            let draw = match self.cached[index] {
                None => true,
                Some(_) if index < fresh => true,
                Some(cached) => {
                    let moved = (cached.center.truncate() - desired.center.truncate()).abs().max_element();
                    turn % period == (index - fresh) as u64 || moved > 0.25 * cached.radius
                }
            };
            if draw {
                self.cached[index] = Some(desired);
                self.drawn[index] = Some(desired);
            }
        }
        // Drawing in turns, a cascade's casters are tested only where it is drawn.
        self.fits = self.drawn;
    }

    /// Fits the cascades for `camera` with a cache that keeps (M5 D8): each one's fit this frame,
    /// which its casters are tested in, and those drawn whatever they hold. A fresh cascade takes
    /// the view's fit, and is drawn when that moved; a cached one takes it when it was never drawn,
    /// once the view has moved a quarter of its radius, and on its turn when the view's moved at
    /// all, or held ([`CascadeCache::Held`]) only once the view has moved [`HOLD_SHARE`] of its
    /// width across the light or along it (M5 Z3a: along it, the held fit's depth range trails the
    /// view's). [`Self::choose_kept_cascades`] then draws the others whose casters changed, on their
    /// turns.
    ///
    /// Where held cascades split their refits (M6 S1b, [`ShadowSettings::splits_refits`]), a held one that takes
    /// the view's place on its turn, at its size, draws its first half into the refit map, its casters tested in
    /// the new fit while receivers keep the old ([`RefitHalf::First`]); its next turn draws the second half under
    /// that fit and receivers take it ([`RefitHalf::Second`]), unless the view has jumped a quarter of its radius
    /// from it since, which draws the view's fit whole at once. One refit at a time: a held refit due while
    /// another's waits for its second half waits for its own next turn (or a quarter radius, drawn whole).
    fn fit_kept_cascades(
        &mut self,
        settings: &ShadowSettings,
        camera: &CameraData,
        light: LightSpace,
        held: HeldCasts,
    ) {
        let cascades = settings.cascades as usize;
        let frustum = Frustum::of(camera);
        let splits = fit::split_distances(frustum.near, settings.distance as f32, cascades);
        let fresh = cascades - settings.cached_cascades as usize;
        let period = u64::from(settings.cached_cascades).max(2);
        let turn = self.turn;
        self.turn += 1;
        self.fits = [None; MAX_CASCADES];
        let split = settings.splits_refits();
        let pending = self.refitting;
        let mut from = frustum.near;
        for (index, &to) in splits.iter().enumerate().take(cascades) {
            let sphere = fit::slice_sphere(camera, &frustum, from, to);
            self.starts[index] = from;
            from = to;
            let desired = CascadeFit::new(light, sphere, settings.resolution);
            if let Some(refitting) = pending.filter(|pending| pending.cascade == index) {
                // The second half on its next turn: receivers take the fit with it, drawn whole where the view
                // jumped from it (at once, turn or not). Between, receivers keep the old fit and map.
                let moved = (refitting.fit.center.truncate() - desired.center.truncate()).abs().max_element();
                let jumped = moved > 0.25 * refitting.fit.radius;
                let on_turn = turn % period == (index - fresh) as u64;
                if !jumped && !on_turn && split {
                    self.fits[index] = self.cached[index];
                    continue;
                }
                let fit = if jumped || !split { desired } else { refitting.fit };
                if !jumped && split && !refitting.spoiled {
                    self.refits[index] = Some(RefitHalf::Second);
                    (self.serials[index], self.second_held) = (refitting.serial, refitting.held);
                }
                self.refitting = None;
                (self.cached[index], self.drawn[index], self.fits[index]) = (Some(fit), Some(fit), Some(fit));
                continue;
            }
            let (refit, halves) = match self.cached[index] {
                None => (true, false),
                Some(cached) if index < fresh => (cached != desired, false),
                Some(cached) => {
                    let moved = (cached.center.truncate() - desired.center.truncate()).abs().max_element();
                    let on_turn = turn % period == (index - fresh) as u64;
                    // Held, only its place is held, along the light as across it, where its
                    // depth range trails the view's as its square does: a new size or resolution
                    // refits it on its turn as in turns (a new light forgets every fit).
                    let (behind, sized) = if settings.cache.holds() {
                        let same = CascadeFit {
                            center: desired.center,
                            near: desired.near,
                            far: desired.far,
                            ..cached
                        };
                        let along = (cached.center.z - desired.center.z).abs();
                        (
                            same != desired || moved.max(along) > HOLD_SHARE * 2.0 * cached.radius,
                            same == desired,
                        )
                    } else {
                        (cached != desired, false)
                    };
                    let early = moved > 0.25 * cached.radius;
                    // Only a held place taken on its turn splits, its halves on two of its turns, so each held
                    // cascade's work stays on its own turns: the old fit covers what the view sees for the turn
                    // it waits (the `shadows` module docs' "Refits over two frames"). One refit at a time: one
                    // due while another's waits for its second half waits for its own next turn.
                    let splits = split && sized && !early;
                    let waits = splits && pending.is_some();
                    (early || (on_turn && behind && !waits), splits && !waits)
                }
            };
            if refit && halves {
                self.refits[index] = Some(RefitHalf::First);
                self.refit_serial += 1;
                self.serials[index] = self.refit_serial;
                let serial = self.refit_serial;
                self.refitting =
                    Some(Refitting { cascade: index, fit: desired, spoiled: false, serial, held });
                (self.drawn[index], self.fits[index]) = (Some(desired), Some(desired));
                continue;
            }
            if refit {
                self.cached[index] = Some(desired);
                self.drawn[index] = Some(desired);
            }
            self.fits[index] = self.cached[index];
        }
    }

    /// Draws cascade `index`'s refit whole after all (M6 S1b): its first half can't stand (something in it moves
    /// by itself, or nothing casts into it), so receivers take the new fit now, its map drawn whole into its layer.
    fn refit_whole(&mut self, index: usize) {
        if self.refits[index] == Some(RefitHalf::First) {
            self.cached[index] = self.drawn[index];
            self.refitting = None;
        }
        self.refits[index] = None;
    }

    /// Bit `i`: cascade `i` draws its refit's first half this frame (M6 S1b), into the refit map: its layer, its
    /// kept casters and its receivers' fit stay as they were.
    pub(crate) fn first_half_mask(&self) -> u8 {
        self.refit_mask(RefitHalf::First)
    }

    /// The halves of a balanced refit this frame draws (M6 S1f): none unless the frame planned balances them.
    pub(crate) fn balanced_halves(&self) -> BalancedHalves {
        if !self.balanced {
            return BalancedHalves::default();
        }
        let find = |half| (0..MAX_CASCADES).find(|&index| self.refit_mask(half) & (1 << index) != 0);
        BalancedHalves {
            first: find(RefitHalf::First)
                .and_then(|index| Some((index, self.drawn[index]?, self.serials[index]))),
            second: find(RefitHalf::Second).map(|index| (index, self.serials[index])),
        }
    }

    /// Bit `i`: cascade `i` draws `half` of its refit this frame (M6 S1b).
    fn refit_mask(&self, half: RefitHalf) -> u8 {
        (0..MAX_CASCADES)
            .filter(|&index| self.drawn[index].is_some() && self.refits[index] == Some(half))
            .fold(0, |bits, index| bits | 1 << index)
    }

    /// The fit cascade `index`'s map holds this frame, drawn or held (M6 S1b): [`Self::fit`], but the old one
    /// while a first half draws the new into the refit map.
    pub(crate) fn kept_fit(&self, index: usize) -> Option<CascadeFit> {
        if self.first_half_mask() & (1 << index) != 0 { self.cached[index] } else { self.fit(index) }
    }

    /// How far past a receiver a lookup of a cascade under `fit` reads, in metres, with the slack a kept map is held
    /// to (M6 S1g).
    fn region_margin(fit: &CascadeFit) -> f32 {
        READ_TEXELS * fit.texel() + KEEP_SLACK
    }

    /// Cascade `index`'s test of its casters by the receivers in view, where it culls to them this frame (M6 S1g): a
    /// fresh cascade drawn this frame, which the foliage field and terrain cull their casters into by it too.
    pub(crate) fn caster_region(&self, index: usize) -> Option<CasterRegion<'_>> {
        let fit = self.drawn.get(index).copied().flatten()?;
        (self.regioned && index < self.fresh)
            .then(|| CasterRegion { region: &self.region, margin: Self::region_margin(&fit) })
    }

    /// The eye fresh cascade `index` chooses its casters from this frame where it is drawn again only because the
    /// receivers in view left the region its map was culled to (M6 S1g): the eye its map's casters were chosen from,
    /// which the foliage field ranks its chunks by under the cap. `None` for a cascade drawn as the fits' cull draws
    /// it, which chooses from the frame's eye.
    pub(crate) fn replay_eye(&self, index: usize) -> Option<Vec3> {
        (self.replayed & (1 << index) != 0 && self.drawn.get(index).copied().flatten().is_some())
            .then(|| self.cast_eyes[index])
    }

    /// As [`Self::replay_eye`], for terrain's patches: only while every page they read then stays resident and no
    /// tile was edited ([`TerrainHold`]). Past that, terrain casts from the frame's eye.
    pub(crate) fn terrain_replay_eye(&self, index: usize) -> Option<Vec3> {
        self.replay_eye(index).filter(|_| TerrainHold::stands(self.cast_holds[index], self.terrain_now))
    }

    /// Remembers the region each cascade drawn this frame culled its casters to (M6 S1g), or that it culled by its
    /// fit alone, and the eye (`eye`) and terrain's hold each one drawn as the fits' cull draws it chose its casters
    /// by. A lost frame's cascades are fitted and drawn again with the next, which remembers anew, but for a replayed
    /// one, which the next replays again ([`Self::not_drawn`]).
    fn record_culled(&mut self, eye: Vec3) {
        let drawn = self.drawn_mask() & !self.first_half_mask();
        self.replayed &= drawn;
        for index in 0..MAX_CASCADES {
            let bit = 1 << index;
            if drawn & bit == 0 {
                continue;
            }
            if self.replayed & bit == 0 {
                (self.cast_eyes[index], self.cast_holds[index]) = (eye, self.terrain_now);
            }
            if self.regioned && index < self.fresh {
                self.culled_to[index].clone_from(&self.region);
                self.culled |= bit;
            } else {
                self.culled &= !bit;
            }
        }
    }

    /// The half of each refit drawn this frame takes its share of the casters (M6 S1b): a first half the casters of
    /// its first meshes, then of the mesh that crosses the line, whose triangles at their levels make up half its
    /// whole, remembered per slot; a second half those the first didn't draw. Each leaves the rest out of its list, so
    /// the two together draw each caster once. The foliage field's and terrain's casters draw in the second half (the
    /// renderer's), or balanced (M6 S1f) split by their own halves, the instances split here as ever. The order is
    /// where the casters stand ([`Place`]): meshes by the least place among their casters, a mesh's casters by place.
    /// Slots and mesh handles follow the order streaming hands them out in, which varies from run to run, so an order
    /// by them split the same refit differently each run (the counted walks disagreed).
    fn split_casters(&mut self, slots: &InstanceSlots, meshes: &[MeshRecord]) {
        self.split_out.clear();
        self.split_out.resize(slots.len(), 0);
        let (first, second) = (self.refit_mask(RefitHalf::First), self.refit_mask(RefitHalf::Second));
        if first | second == 0 {
            return;
        }
        if let Some(index) = (0..MAX_CASCADES).find(|&index| second & (1 << index) != 0) {
            let bit = 1 << index;
            for (slot, _) in slots.live() {
                let slot = slot as usize;
                if self.casters[slot].cascades & bit != 0
                    && self.first_half.get(slot).is_some_and(|&drawn| drawn != 0)
                {
                    self.leave_out(slot, bit);
                }
            }
        }
        let Some(index) = (0..MAX_CASCADES).find(|&index| first & (1 << index) != 0) else { return };
        self.first_half.clear();
        self.first_half.resize(slots.len(), 0);
        let bit = 1 << index;
        let triangles = |slot: u32, mesh: crate::MeshHandle, casters: &[SlotCaster]| -> u64 {
            let level = usize::from(casters[slot as usize].levels[index]);
            let submeshes = meshes.get(mesh.index()).and_then(|record| record.lods.get(level));
            submeshes
                .map_or(0, |submeshes| submeshes.iter().map(|draw| u64::from(draw.index_count / 3)).sum())
                .max(1)
        };
        // Its casters with their triangles, and each mesh's (a mesh past the table's end with the last) with the
        // least place among its casters.
        let last = meshes.len();
        self.split_meshes.clear();
        self.split_meshes.resize(last + 1, (0, Place::MAX));
        self.split_order.clear();
        let mut whole = 0;
        for (slot, mesh) in slots.live() {
            if self.casters[slot as usize].cascades & bit == 0 {
                continue;
            }
            let triangles = triangles(slot, mesh, &self.casters);
            let at = mesh.index().min(last);
            let place = Place::of(slots, slot, meshes);
            let (mesh_triangles, least) = &mut self.split_meshes[at];
            *mesh_triangles += triangles;
            *least = (*least).min(place);
            whole += triangles;
            self.split_order.push(SplitCaster {
                slot,
                mesh: at,
                triangles,
                place,
                mesh_key: (Place::MAX, 0),
            });
        }
        // Meshes by the least place among their casters, then their triangles, and a mesh's casters by place. Only two
        // meshes alike in both to the bit fall back to their handles, and two casters of one mesh in one place (which
        // count the same whichever comes first) to their slots.
        for caster in &mut self.split_order {
            let (triangles, least) = self.split_meshes[caster.mesh];
            caster.mesh_key = (least, triangles);
        }
        self.split_order
            .sort_unstable_by_key(|caster| (caster.mesh_key, caster.mesh, caster.place, caster.slot));
        // The first half takes whole meshes in that order, so a mesh's instances draw in one half and the halves draw
        // about the draws a whole map does, and splits the mesh that crosses half its triangles by place.
        let (mut cut, mut drawn, mut at) = (self.split_order.len(), 0, 0);
        while let Some(caster) = self.split_order.get(at) {
            let mesh_triangles = caster.mesh_key.1;
            if (drawn + mesh_triangles) * 2 >= whole {
                cut = at;
                break;
            }
            drawn += mesh_triangles;
            at += self.split_order[at..].iter().take_while(|next| next.mesh == caster.mesh).count();
        }
        let cut_mesh = self.split_order.get(cut).map(|caster| caster.mesh);
        for rank in 0..self.split_order.len() {
            let caster = self.split_order[rank];
            let first = rank < cut || Some(caster.mesh) == cut_mesh && drawn * 2 < whole;
            if rank >= cut && first {
                drawn += caster.triangles;
            }
            let slot = caster.slot as usize;
            if first {
                self.first_half[slot] = self.casters[slot].levels[index].saturating_add(1);
            } else {
                self.leave_out(slot, bit);
            }
        }
    }

    /// Leaves the instance in `slot` out of the cascades of `bit` this frame (M6 S1b): the other half of their
    /// refits draws it. Out of their volumes as far as their lists tell ([`SlotCaster::left_out`]).
    fn leave_out(&mut self, slot: usize, bit: u8) {
        let caster = &mut self.casters[slot];
        caster.cascades &= !bit;
        caster.held &= !bit;
        self.split_out[slot] |= bit;
    }

    /// With a cache that keeps (M5 D8), once the casters are classified: marks each cascade's map
    /// stale whose casters changed since it drew (one came or left, changed level, or changes its
    /// depth by itself), and draws, beside the cascades refitted, the fresh ones and the cached one
    /// whose turn it is that are stale. The foliage field's casters (M6 G2a) count as a windy
    /// instance in every fresh cascade while they move in the wind or grass's trail moves them (M6
    /// S1g, [`FieldCasters::trailed`]), and change the cascades whose maps a chunk's change of level
    /// reaches (M6 W28c, [`FieldCasters::changed`]).
    fn choose_kept_cascades(
        &mut self,
        settings: &ShadowSettings,
        slots: &InstanceSlots,
        field: FieldCasters,
        held: HeldCasts,
    ) {
        let cascades = settings.cascades as usize;
        let fresh = cascades - settings.cached_cascades as usize;
        let period = u64::from(settings.cached_cascades).max(2);
        // `turn` moved on in `fit_kept_cascades`: this frame's is the one before.
        let turn = self.turn.wrapping_sub(1);
        let fresh_mask = (1u8 << fresh) - 1;
        self.kept.resize(slots.len(), KeptCaster::default());
        let tier = ((1u16 << cascades) - 1) as u8;
        self.field_restaled = field.changed & tier;
        let trailed = if field.trailed { fresh_mask } else { self.trailed_maps & fresh_mask };
        let mut changed = field.changed | trailed | (self.windy_maps & fresh_mask);
        self.windy_maps = if field.windy { fresh_mask } else { 0 };
        // What the maps held of an instance that left, and of one that came or changed mesh, in
        // its slot (whatever they held of the slot's last instance included).
        for &slot in slots.freed() {
            let kept = &mut self.kept[slot as usize];
            changed |= kept.maps;
            *kept = KeptCaster::default();
        }
        // What the fits hold of each instance (M6 S1g): those the receivers in view left out of a fresh cascade
        // too, so a map culled to them is judged as the fits' cull judges its own, whatever the region.
        for &slot in slots.meshed() {
            changed |= self.kept[slot as usize].maps | self.casters[slot as usize].fitted();
        }
        for (slot, _) in slots.live() {
            let slot = slot as usize;
            let (caster, kept) = (&self.casters[slot], &self.kept[slot]);
            let fitted = caster.fitted();
            let mut differs = fitted ^ kept.maps;
            for index in 0..cascades {
                let bit = 1 << index;
                if fitted & kept.maps & bit != 0 && caster.levels[index] != kept.levels[index] {
                    differs |= bit;
                }
            }
            if self.windy[slot] {
                self.windy_maps |= fitted & fresh_mask;
            }
            let moved = if self.moving[slot] { fitted | kept.maps } else { 0 };
            changed |= differs | moved;
        }
        changed |= self.windy_maps;
        self.check_refits(slots, held);
        // A fresh map culled to the receivers in view (M6 S1g) lacks the casters no receiver read then: it holds what
        // this frame's receivers need only while they lie within the region it was culled to. Drawn again for that
        // alone, where the fits' cull keeps its map, it chooses its casters from the eye that map's were chosen from
        // (`replayed`), so it draws what that map holds wherever a receiver reads. One replayed on a lost frame is
        // owed its replay (`replay_owed`).
        let mut left = std::mem::take(&mut self.replay_owed);
        for index in 0..fresh.min(cascades) {
            let kept = &self.culled_to[index];
            if self.culled & (1 << index) != 0 && !(self.regioned && self.region.within(kept)) {
                left |= 1 << index;
            }
        }
        self.redrawn = 0;
        self.replayed = 0;
        for index in 0..cascades {
            let bit = 1 << index;
            let by_fit = self.stale[index] || changed & bit != 0;
            self.stale[index] = by_fit || left & bit != 0;
            let on_turn = index < fresh || turn % period == (index - fresh) as u64;
            if self.drawn[index].is_none() && self.stale[index] && on_turn {
                self.drawn[index] = self.cached[index];
                if index >= fresh {
                    self.redrawn |= bit;
                } else if !by_fit {
                    self.replayed |= bit;
                }
            }
        }
    }

    /// Once the casters are classified (M6 S1b): a refit's first half stands only where nothing in its new fit
    /// moves by itself, which would leave the half drawn stale; a second half only where what its first drew
    /// stands, each instance in it still there, at the level it drew, unmoved and not left or remeshed since (a
    /// slot freed or given a mesh, checked on the frames between too), and no kept map forgotten; balanced (M6 S1f),
    /// only where what its first half listed of the field and terrain stands too (`held`, now, against the first
    /// half's: [`HeldCasts::stands`]). Else the frame draws the fit whole.
    fn check_refits(&mut self, slots: &InstanceSlots, held: HeldCasts) {
        let (first, second) = (self.refit_mask(RefitHalf::First), self.refit_mask(RefitHalf::Second));
        if let Some(index) = (0..MAX_CASCADES).find(|&index| first & (1 << index) != 0) {
            let bit = 1 << index;
            let moves = slots.live().any(|(slot, _)| {
                self.moving[slot as usize] && self.casters[slot as usize].cascades & bit != 0
            });
            if moves {
                self.refit_whole(index);
            }
        }
        if let Some(index) = (0..MAX_CASCADES).find(|&index| second & (1 << index) != 0) {
            let bit = 1 << index;
            let drew = |slot: u32| self.first_half.get(slot as usize).copied().unwrap_or(0);
            let gone = slots.freed().iter().chain(slots.meshed()).any(|&slot| drew(slot) != 0);
            let changed = slots.live().any(|(slot, _)| {
                let (drew, caster) = (drew(slot), &self.casters[slot as usize]);
                drew != 0
                    && (caster.cascades & bit == 0
                        || caster.levels[index].saturating_add(1) != drew
                        || self.moving[slot as usize])
            });
            let unheld = self.balanced && !self.second_held.stands(&held);
            if gone || changed || unheld {
                self.refit_whole(index);
            }
        }
        // Between its halves: an instance its first half drew that moved, left or took another mesh spoils it, and
        // balanced, what it listed of the field and terrain no longer standing.
        if let Some(refitting) = self.refitting.filter(|refitting| self.refits[refitting.cascade].is_none()) {
            let drew = |slot: u32| self.first_half.get(slot as usize).is_some_and(|&drew| drew != 0);
            let gone = slots.freed().iter().chain(slots.meshed()).any(|&slot| drew(slot));
            let moved =
                slots.live().any(|(slot, _)| drew(slot) && (slots.moved(slot) || self.moving[slot as usize]));
            let unheld = self.balanced && !refitting.held.stands(&held);
            if gone || moved || unheld {
                self.refitting = Some(Refitting { spoiled: true, ..refitting });
            }
        }
    }

    /// With a cache that keeps (M5 D8), once the cascades drawn are final: what each one drawn now
    /// holds of every slot. A refit's first half (M6 S1b) leaves its cascade's map as it was.
    fn settle_kept_cascades(&mut self, slots: &InstanceSlots) {
        let drawn = self.drawn_mask() & !self.first_half_mask();
        self.redrawn &= drawn;
        if drawn == 0 {
            return;
        }
        for (index, stale) in self.stale.iter_mut().enumerate() {
            if drawn & (1 << index) != 0 {
                *stale = false;
            }
        }
        for (slot, _) in slots.live() {
            let slot = slot as usize;
            let caster = &self.casters[slot];
            let kept = &mut self.kept[slot];
            // The second half commits the entire fit, including what its first half drew.
            let fitted = caster.fitted() | self.split_out[slot];
            kept.maps = (kept.maps & !drawn) | (fitted & drawn);
            for index in 0..MAX_CASCADES {
                if drawn & (1 << index) != 0 {
                    kept.levels[index] = caster.levels[index];
                }
            }
        }
    }

    /// Classifies every instance as character or environment by `characters`, groups characters
    /// by body, gives the nearest groups maps (desktop) and the next capsules, and culls
    /// environment casters per cascade drawn, by its volume and by `cull`'s distance and size.
    #[expect(clippy::too_many_arguments, reason = "the frame's inputs, each read once")]
    fn classify(
        &mut self,
        characters: CharacterTable<'_>,
        slots: &InstanceSlots,
        (meshes, wind_margin): (&[MeshRecord], &WindMargin<'_>),
        settings: &ShadowSettings,
        camera: &CameraData,
        light: LightSpace,
        cull: CasterCull<'_>,
        most_capsules: usize,
    ) {
        self.casters.clear();
        self.casters.resize(slots.len(), SlotCaster::default());
        self.small.resize(slots.len(), 0);
        self.characters.clear();
        self.characters.resize(slots.len(), SlotCharacter::Environment);
        self.moving.clear();
        self.moving.resize(slots.len(), false);
        self.trailed_maps = 0;
        self.windy.clear();
        self.windy.resize(slots.len(), false);
        // Characters: the instances with an entry in the character buffer, grouped by the body
        // their entry casts with (M1 review RS-005), so each casts as the character, or the
        // world, it shades as. Its bodies come each once, in entry order.
        self.groups.clear();
        self.groups.extend(characters.bodies.iter().map(|&body| CharacterGroup {
            body,
            sphere: capsule_sphere(&body),
            distance: 0.0,
            cast: Cast::Nothing,
        }));
        for &slot in characters.listed {
            let group = characters.body(slot);
            // Its pose's bounds, where it has left its mesh's: a body lying down stays in its map.
            let instance = slots.world_bounds(slot, meshes);
            if let Some((group, instance)) = group.zip(instance) {
                let group = &mut self.groups[group as usize];
                group.sphere = group.sphere.union(instance);
            }
            self.characters[slot as usize] = SlotCharacter::Character(group);
        }
        // The nearest get maps (desktop), the next capsules; those past the shadow distance, or
        // past both budgets, cast nothing. A crowd's ambient characters cast capsules alone (M5
        // L12).
        self.order.clear();
        for (index, group) in self.groups.iter_mut().enumerate() {
            group.distance = (group.sphere.center.distance(camera.position) - group.sphere.radius).max(0.0);
            self.order.push(index as u32);
        }
        let groups = &self.groups;
        // In place (a stable sort allocates); equal distances keep the packet's order.
        self.order.sort_unstable_by(|&a, &b| {
            groups[a as usize].distance.total_cmp(&groups[b as usize].distance).then(a.cmp(&b))
        });
        let reach = settings.distance as f32;
        let most_capsules = most_capsules.min(MAX_CAPSULES);
        let (mut capsules, mut uncast) = (0u32, 0u32);
        for &index in &self.order {
            let group = &mut self.groups[index as usize];
            let named = group.body.role == ShadowRole::Named;
            group.cast = if group.distance > reach {
                Cast::Nothing
            } else if settings.character_shadow && named && self.maps.len() < MAX_CHARACTER_MAPS {
                self.maps.push(CascadeFit::character(light, group.sphere, settings.character_resolution));
                Cast::Map(self.maps.len() as u8 - 1)
            } else if (capsules as usize) < most_capsules {
                capsules += 1;
                Cast::Capsule(capsules as u8 - 1)
            } else {
                Cast::Nothing
            };
            uncast += u32::from(group.cast == Cast::Nothing);
        }
        // The other readers of the cascades (M6 S1g): each character whole, as the planar reflection mirrors it
        // whatever of it the frame shows, and each head the face pass samples around.
        if self.regioned {
            let (eye, reach) = (camera.position, settings.distance as f32);
            for group in &self.groups {
                let sphere = Sphere { radius: group.sphere.radius + HEAD_PROBE_RADIUS, ..group.sphere };
                self.region.add_reader(&sphere, eye, reach);
            }
            for &slot in characters.listed {
                if let Some(sphere) = slots.world_bounds(slot, meshes) {
                    self.region.add_reader(&sphere, eye, reach);
                }
            }
            for head in characters.heads() {
                self.region.add_reader(&head, eye, reach);
            }
        }
        let margins: [f32; MAX_CASCADES] = std::array::from_fn(|index| {
            let fresh = self.regioned && index < self.fresh;
            self.fits[index].filter(|_| fresh).map_or(f32::INFINITY, |fit| Self::region_margin(&fit))
        });
        // Characters into their maps; environment casters into the cascades drawn that they can
        // cast into, unless they're past the tier's distance or too small in its texels; both into
        // the tiles of the spots whose views they reach (M5 L16), each tile's signature folding
        // them in.
        let least = cull.least_texels;
        // Held fits share this basis because take_light forgets every fit when the light changes.
        debug_assert!(self.fits.iter().flatten().all(|fit| fit.light == light));
        let mut signatures = [Signature::default(); MAX_SPOT_SHADOWS];
        let mut moving = [false; MAX_SPOT_SHADOWS];
        for (slot, mesh, transform) in slots.live_transforms() {
            let caster = &mut self.casters[slot as usize];
            let small = &mut self.small[slot as usize];
            if cull.culled.fresh(slot) {
                *small = 0;
            }
            // What the spots test it by: its sphere, whether it moves by itself (a tile it casts
            // into is drawn every frame), its levels' errors and its stretch.
            let mut spot_caster = None;
            match self.characters[slot as usize] {
                SlotCharacter::Character(group) => {
                    caster.map = group.and_then(|group| match self.groups[group as usize].cast {
                        Cast::Map(map) => Some(map),
                        Cast::Capsule(_) | Cast::Nothing => None,
                    });
                    // A character that chooses its level by error (M5 D5): its map's, by its texel.
                    let errors = meshes
                        .get(mesh.index())
                        .filter(|record| record.lod_errors.len() > 1 && !cull.culled.whole(slot))
                        .map(|record| record.lod_errors.as_slice());
                    if let (Some(map), Some(errors)) = (caster.map, errors) {
                        let texel = self.maps[usize::from(map)].texel();
                        caster.map_level = cull.levels.forced(errors.len()).unwrap_or_else(|| {
                            levels::cascade_level(errors, slots.stretch(slot), texel, cull.levels.bias)
                        });
                    }
                    self.moving[slot as usize] = true;
                    // A spot tile draws it at the tile's texel as its map does: kept whole, at
                    // level 0; by error, at the level the tile asks for, so a lamp doesn't make
                    // skinning skin it whole.
                    if !self.spots.is_empty() && !characters.unseen(slot) && !characters.in_inset(slot) {
                        let stretch = slots.stretch(slot);
                        spot_caster =
                            slots.world_bounds(slot, meshes).map(|sphere| (sphere, true, errors, stretch));
                    }
                }
                SlotCharacter::Environment => {
                    let (mut windy, mut deformed, mut trailed) = (false, false, false);
                    let stretch = slots.stretch(slot);
                    let sphere = match meshes.get(mesh.index()) {
                        Some(record) if matches!(record.streams, MeshStreams::Slab { .. }) => {
                            // Foliage reaches past its cooked bounds by as far as the wind
                            // carries it (M1 W6), in world meters whatever the transform.
                            let mut sphere = record.bounds.transformed_with_stretch(transform, stretch);
                            let root = Sphere { center: transform.w_axis.truncate(), radius: 0.0 };
                            let margin = wind_margin(record, &sphere.union(root));
                            sphere.radius += margin;
                            windy = margin > 0.0;
                            // Grass's trail moves its plant from its root as the wind does (M6 S1g; `foliage.wgsl`'s
                            // `foliage_trail` reads it there), and carries it past the wind's sphere by as far as the
                            // main view's culling grows it.
                            let trail = trail_margin(record, cull.trail, &sphere, root.center);
                            sphere.radius += trail;
                            trailed = trail > 0.0;
                            Some(sphere)
                        }
                        // A skinned or morphed instance that isn't a character: its posed bounds
                        // (M5 D3), which hold its pending pose and its last drawn one.
                        Some(_) => {
                            (windy, deformed) = (true, true);
                            slots.world_bounds(slot, meshes)
                        }
                        None => None,
                    };
                    (caster.far, caster.swapped) = (cull.culled.far(slot), cull.culled.swapped(slot));
                    let sized = least > 0.0 && !cull.culled.kept(slot);
                    // Its levels' errors, if it may draw coarser than level 0 (M5 D4).
                    let errors = meshes
                        .get(mesh.index())
                        .filter(|record| record.lod_errors.len() > 1 && !cull.culled.whole(slot))
                        .map(|record| record.lod_errors.as_slice());
                    // What changes its depth without the plan seeing it (M5 D8). Foliage in the
                    // wind, or where grass's trail moves it (M6 S1g), only in the fresh cascades: its
                    // flutter is under the cached cascades' texels (the module docs), which draw in turns.
                    self.windy[slot as usize] = windy;
                    self.moving[slot as usize] =
                        deformed || slots.moved(slot) || self.read_changed[slot as usize];
                    // One that casts into the fresh cascades alone (M6 H5) is none of a cached one's, so its
                    // motion never draws one again.
                    let reach = match slots.reach(slot) {
                        CasterReach::Every => self.fits.len(),
                        CasterReach::Fresh => (settings.cascades - settings.cached_cascades) as usize,
                    };
                    let projected = sphere.map(|s| (light.point(s.center), s.radius));
                    for (index, fit) in self.fits.iter().enumerate().take(reach) {
                        let Some(fit) = fit else { continue };
                        if projected.is_some_and(|(at, radius)| !fit.holds_projected(at, radius)) {
                            continue;
                        }
                        // A fresh cascade culling to the receivers in view leaves out what meets none (M6 S1g), after
                        // the size's hysteresis below has taken the instance as the fit's cull would.
                        let seen = margins[index].is_infinite()
                            || sphere.is_none_or(|sphere| self.region.meets(&sphere, margins[index]));
                        let bit = 1 << index;
                        if seen {
                            caster.held |= bit;
                        }
                        // Its size in the cascade's texels, which are 2 × radius / resolution
                        // across; one culled by size comes back at SIZE_RETURN times the least.
                        let below = sized
                            && sphere.is_some_and(|sphere| {
                                let texels = sphere.radius * fit.resolution as f32 / fit.radius.max(1e-6);
                                let limit = if *small & bit != 0 { least * SIZE_RETURN } else { least };
                                texels < limit
                            });
                        *small = if below { *small | bit } else { *small & !bit };
                        if !caster.far && !caster.swapped && !below {
                            if seen {
                                caster.cascades |= bit;
                            } else {
                                caster.culled |= bit;
                            }
                            if let Some(errors) = errors {
                                caster.levels[index] =
                                    cull.levels.forced(errors.len()).unwrap_or_else(|| {
                                        levels::cascade_level(errors, stretch, fit.texel(), cull.levels.bias)
                                    });
                            }
                        }
                    }
                    if trailed {
                        self.trailed_maps |= caster.fitted();
                    }
                    // A spot tile follows the swap (M6 J7b), not the tier's distance.
                    if !self.spots.is_empty() && !caster.swapped {
                        spot_caster = sphere.map(|sphere| (sphere, windy, errors, stretch));
                    }
                }
            }
            let Some((sphere, moves, errors, stretch)) = spot_caster else { continue };
            for (index, spot) in self.spots.iter().enumerate() {
                if !spot.fit.holds(&sphere) {
                    continue;
                }
                let tile = usize::from(spot.tile);
                let level = errors.map_or(0, |errors| {
                    cull.levels.forced(errors.len()).unwrap_or_else(|| {
                        levels::cascade_level(errors, stretch, spot.fit.texel_at(&sphere), cull.levels.bias)
                    })
                });
                caster.spots |= 1 << tile;
                caster.spot_levels[tile] = level;
                signatures[index].caster(slot, mesh.index() as u32, level, &transform);
                moving[index] |= moves;
            }
        }
        // Cutouts alone depend on texture revisions. Unlike a one-frame dirty flag, these also
        // catch edits made while a lamp was absent or one of its casters was off stage.
        if !self.spots.is_empty() {
            for &(material, slot) in &self.cutout {
                let Some(&revision) = self.texture_revisions.get(material as usize) else { continue };
                if revision == 0 {
                    continue;
                }
                let Some(caster) = self.casters.get(slot as usize) else { continue };
                for (index, spot) in self.spots.iter().enumerate() {
                    if caster.spots & (1 << spot.tile) != 0 {
                        signatures[index].word(material);
                        signatures[index].word(slot);
                        signatures[index].word(revision);
                    }
                }
            }
        }
        // The foliage field's plants in each tile (M6 G2d), which it lists after the plan.
        for (index, spot) in self.spots.iter().enumerate() {
            let tile = usize::from(spot.tile);
            let field = cull.field.spots[tile];
            if field != 0 {
                signatures[index].word(field as u32);
                signatures[index].word((field >> 32) as u32);
            }
            moving[index] |= cull.field.spots_windy & (1 << tile) != 0;
            // Even when nothing moves now, a tile that held a windy pose needs a calm draw.
            signatures[index].word(u32::from(moving[index]));
        }
        self.decide_spots(&signatures, &moving);
        self.stats.character_maps = self.maps.len() as u32;
        self.stats.capsules = capsules;
        self.stats.uncast_characters = uncast;
    }

    /// Says which chosen spots' tiles are drawn this frame, by what cast into each (`signatures`,
    /// in [`Self::spots`]' order) and whether any of it moves by itself (`moving`): a tile is drawn
    /// again when its spot was just given it or changed its fit, when what casts into it changed,
    /// or when something in it moves. When every tile a spot holds is drawn, the pass clears the
    /// whole layer, and the tiles no spot holds are forgotten.
    fn decide_spots(
        &mut self,
        signatures: &[Signature; MAX_SPOT_SHADOWS],
        moving: &[bool; MAX_SPOT_SHADOWS],
    ) {
        let mut kept = false;
        for (index, spot) in self.spots.iter_mut().enumerate() {
            let tile = &mut self.tiles[usize::from(spot.tile)];
            let signature = signatures[index].0;
            spot.redraw = moving[index] || tile.drawn != Some(spot.fit) || tile.signature != signature;
            kept |= !spot.redraw;
            *tile = SpotTile { drawn: Some(spot.fit), signature };
        }
        self.spot_clear = !kept && !self.spots.is_empty();
        if self.spot_clear {
            let held = self.spots.iter().fold(0u8, |bits, spot| bits | 1 << spot.tile);
            for (index, tile) in self.tiles.iter_mut().enumerate() {
                if held & 1 << index == 0 {
                    *tile = SpotTile::default();
                }
            }
        }
    }

    /// Chooses the other characters' shadows each named character receives (M5 L12; the module
    /// docs of `shadows`, "Characters shadowing each other"), at most `settings.others`: the casters
    /// whose shadows can fall on it ([`falls_on`]), nearest along the light first, each weighted by
    /// how surely, and the last chosen yielding its slot to the first left out as their ranks meet,
    /// so no caster's shadow on a receiver ever pops as characters move. Of those drawing a map, the
    /// first `settings.received_maps` are read by it and the rest by their capsules in the tail
    /// (M6 P1, "Maps, then capsules"), each fading against the cap's edge as its rank nears it.
    fn receive(&mut self, settings: &ShadowSettings, light: LightSpace) {
        self.received.clear();
        self.received.resize(self.groups.len(), GpuReceived::default());
        let slots = (settings.others as usize).min(MAX_OTHERS);
        let maps = (settings.received_maps as usize).min(slots);
        let (mut from_maps, mut from_capsules, mut traded) = (0, 0, 0);
        if slots > 0 {
            let reach = settings.distance as f32;
            for (index, receiver) in self.groups.iter().enumerate() {
                if receiver.body.role != ShadowRole::Named || receiver.distance > reach {
                    continue;
                }
                rank_casters(index, &self.groups, light, &mut self.candidates);
                let chosen = &self.candidates[..slots.min(self.candidates.len())];
                let next = self.candidates.get(slots).map(|left_out| left_out.rank);
                // The cap's edge, over every caster ranked and not only those chosen, so it never
                // jumps as one enters or leaves the slots: the last read by its map and the first
                // past it. With the cap at the slots there is none, and the pick is L12's.
                let mut drawing = self.candidates.iter().filter(|candidate| candidate.draws_map());
                let (last, past) = match maps {
                    _ if maps >= slots => (None, None),
                    0 => (None, drawing.next()),
                    _ => (drawing.nth(maps - 1), drawing.next()),
                };
                let (last, past) = (last.map(|last| last.rank), past.map(|past| past.rank));
                let received = &mut self.received[index];
                let mut seen = 0;
                for (slot, candidate) in chosen.iter().enumerate() {
                    let yields = next.map_or(1.0, |next| smoothstep(0.0, YIELD_BAND, next - candidate.rank));
                    let (mut caster, mut trade) = (candidate.caster, 1.0);
                    if candidate.draws_map() && maps < slots {
                        seen += 1;
                        // Each fades against the edge's other side, so the two trade forms at 0.
                        trade = match seen <= maps {
                            true => {
                                past.map_or(1.0, |past| smoothstep(0.0, TRADE_BAND, past - candidate.rank))
                            }
                            false => {
                                caster = tail(candidate.caster);
                                last.map_or(1.0, |last| smoothstep(0.0, TRADE_BAND, candidate.rank - last))
                            }
                        };
                    }
                    received.casters[slot] = caster;
                    received.weights[slot] = candidate.weight * yields * trade;
                    if trade < 1.0 && candidate.weight * yields > 0.0 {
                        traded += 1;
                    }
                    if received.weights[slot] > 0.0 {
                        if caster & RECEIVED_CAPSULE != 0 {
                            from_capsules += 1;
                        } else {
                            from_maps += 1;
                        }
                    }
                }
            }
        }
        self.stats.received_from_maps = from_maps;
        self.stats.received_from_capsules = from_capsules;
        self.stats.received_traded = traded;
    }

    /// Leaves out the cascades picked this frame that nothing casts into while their maps hold
    /// nothing already: an empty map reads the same under any fit, so the new fit is kept as if
    /// it had been drawn. The others remember whether they hold anything. Bit `i` of `cast` means
    /// cascade `i` has a potential caster.
    fn skip_empty(&mut self, cast: u8) {
        for index in 0..MAX_CASCADES {
            if self.drawn[index].is_none() {
                continue;
            }
            let holds = cast & 1 << index != 0;
            if self.refits[index] == Some(RefitHalf::First) {
                // Its map stays live a frame (M6 S1b): an empty one under a fit nothing casts into needs no
                // drawing, so receivers take the fit at once.
                if !holds && self.empty[index] {
                    self.refit_whole(index);
                } else {
                    continue;
                }
            }
            if !holds && self.empty[index] {
                self.drawn[index] = None;
                self.refits[index] = None;
            }
            self.empty[index] = !holds;
        }
    }

    /// The receivers' uniforms for the frame planned.
    fn pack(
        &self,
        settings: &ShadowSettings,
        camera: &CameraData,
        light: LightSpace,
        entries: u32,
        (width, height): (u32, u32),
    ) -> ShadowUniforms {
        let mut uniforms = ShadowUniforms {
            light_x: light.x.extend(0.0).to_array(),
            light_y: light.y.extend(0.0).to_array(),
            light_z: light.z.extend(0.0).to_array(),
            camera: camera.position.extend(settings.distance as f32).to_array(),
            ..ShadowUniforms::default()
        };
        let cascades = settings.cascades as usize;
        // Every cascade has been drawn by now: the cache keeps those not drawn this frame.
        for (gpu, fit) in uniforms.cascades.iter_mut().zip(&self.cached[..cascades]) {
            if let Some(fit) = fit {
                let bounds = settings.bounds_layer().map_or(0.0, |layer| layer as f32);
                *gpu = GpuCascade { area: area(fit), depth: depth(fit, fit.resolution as f32, bounds) };
            }
        }
        let tile = settings.character_resolution as f32;
        for (index, (gpu, fit)) in uniforms.characters.iter_mut().zip(&self.maps).enumerate() {
            let (column, row) = (index as u32 % ATLAS_COLUMNS, index as u32 / ATLAS_COLUMNS);
            let fade = 0.25 * fit::CHARACTER_REACH;
            *gpu = GpuCharacterMap {
                area: area(fit),
                depth: depth(fit, fit.far, 1.0 / fade),
                tile: [
                    column as f32 * tile / width as f32,
                    row as f32 * tile / height as f32,
                    tile / width as f32,
                    tile / height as f32,
                ],
            };
        }
        let mut count = 0;
        for group in &self.groups {
            let Cast::Capsule(index) = group.cast else { continue };
            let body = group.body;
            uniforms.capsules[index as usize] = GpuCapsule {
                base: body.base.extend(body.radius).to_array(),
                top: body.top.extend(0.0).to_array(),
            };
            count += 1;
        }
        // Each map caster's capsule in the tail past the casting ones' 64 (M6 P1), where only a
        // received slot reads it: the world's loops stop at `count`, and the bins are built from
        // those. Only while the cap is below the slots, so the arm's uniforms are as before.
        if (settings.received_maps as usize) < (settings.others as usize).min(MAX_OTHERS) {
            for group in &self.groups {
                let Cast::Map(map) = group.cast else { continue };
                let body = group.body;
                uniforms.capsules[MAX_CAPSULES + usize::from(map)] = GpuCapsule {
                    base: body.base.extend(body.radius).to_array(),
                    top: body.top.extend(0.0).to_array(),
                };
            }
        }
        uniforms.counts = [settings.cascades, self.maps.len() as u32, count, entries];
        uniforms.atlas = [1.0 / width as f32, 1.0 / height as f32, tile, 0.0];
        // The spots, each in its tile's record: a light's record names its tile (M5 L16).
        let size = 1.0 / SPOT_COLUMNS as f32;
        for spot in &self.spots {
            let tile = u32::from(spot.tile);
            let (column, row) = (tile % SPOT_COLUMNS, tile / SPOT_COLUMNS);
            uniforms.spots[tile as usize] = GpuSpotShadow {
                clip_from_world: spot.fit.clip_from_world().to_cols_array_2d(),
                tile: [column as f32 * size, row as f32 * size, size, settings.spot_resolution() as f32],
                lens: [spot.fit.texel_per_meter(), settings.cascades as f32, spot.weight, 0.0],
            };
        }
        uniforms
    }

    /// Finalizes the cascades and counts the frame's caster draws in one walk of the depth
    /// commands. Unslotted casters (terrain and foliage) may reach any map.
    fn finalize_draws(&mut self, list: &DrawList, settings: &ShadowSettings, unslotted: bool) {
        let scheduled = self.drawn_mask();
        let spots = self.spots_drawn();
        let (mut draws, mut spot_draws) = (0, 0);
        let (mut environment, mut visible) = (0, 0);
        // A transparent-only or disowned slot cannot put depth in a map.
        let mut cast = if unslotted { u8::MAX } else { 0 };
        let mut count = |slot: u32| {
            let caster = self.casters.get(slot as usize).copied().unwrap_or_default();
            let other_half = self.split_out.get(slot as usize).copied().unwrap_or_default();
            cast |= caster.fitted() | other_half;
            let cascades = (caster.cascades & scheduled).count_ones();
            draws += cascades + u32::from(caster.map.is_some());
            spot_draws += (caster.spots & spots).count_ones();
            if self.characters.get(slot as usize) == Some(&SlotCharacter::Environment) {
                environment += 1;
                // The other half of a split refit draws these commands. They count as no cull.
                visible += cascades + (other_half & scheduled).count_ones();
            }
        };
        for variant in SurfaceVariant::DEPTH_WRITING {
            for commands in &list.commands {
                for command in &commands[variant.index()] {
                    count(command.slot);
                }
            }
            for draw in &list.deformed[variant.index()] {
                count(draw.slot);
            }
        }
        // Skipping an empty map drops no draws, only potential culls.
        self.skip_empty(cast);
        let drawn = self.drawn_mask();
        self.stats = ShadowStats {
            enabled: true,
            cascades: settings.cascades,
            resolution: settings.resolution,
            cascades_drawn: drawn.count_ones(),
            cascades_cached: settings.cascades - drawn.count_ones(),
            cascade_bounds: if settings.classify { drawn.count_ones() } else { 0 },
            caster_draws: draws,
            culled_draws: environment * drawn.count_ones() - visible,
            spot_tiles: self.spots.len() as u32,
            spot_tiles_drawn: spots.count_ones(),
            spot_tiles_cached: self.spots.len() as u32 - spots.count_ones(),
            spot_draws,
            spot_clear: self.spot_clear,
            // A loaded layer is read whole; a depth texel is 4 bytes.
            cached_redrawn: (self.redrawn & drawn).count_ones(),
            refit_halves: (self.refit_mask(RefitHalf::First) | self.refit_mask(RefitHalf::Second))
                .count_ones(),
            refits_split: self.stats.refits_split + self.refit_mask(RefitHalf::Second).count_ones(),
            refit_masks: [self.refit_mask(RefitHalf::First), self.refit_mask(RefitHalf::Second)],
            field_restaled: self.field_restaled.count_ones(),
            moving_casters: self.moving_casters(),
            spot_load_bytes: if spots != 0 && !self.spot_clear {
                u64::from(settings.resolution).pow(2) * 4
            } else {
                0
            },
            ..self.stats
        };
    }

    /// Casters with a cascade to cast into this frame that change its depth without the plan seeing
    /// it (M5 D8, [`ShadowStats::moving_casters`]).
    fn moving_casters(&self) -> u32 {
        let casters = self.casters.iter().zip(&self.moving);
        casters.filter(|(caster, moving)| **moving && caster.cascades != 0).count() as u32
    }

    /// Bit `i`: cascade `i` holds its map from an earlier frame, under the fit it has this frame,
    /// and isn't drawn this one (M5 D8, a cache that keeps; drawing in turns, a cascade not drawn
    /// has no fit this frame).
    pub(crate) fn held_mask(&self) -> u8 {
        (0..MAX_CASCADES)
            .filter(|&index| self.fits[index].is_some() && self.drawn[index].is_none())
            .fold(0, |bits, index| bits | 1 << index)
    }

    /// The fit cascade `index` is tested in this frame, drawn or held.
    pub(crate) fn fit(&self, index: usize) -> Option<CascadeFit> {
        self.fits.get(index).copied().flatten()
    }

    /// Per instance slot: what the cascades' maps hold of it, as they were last drawn (M5 D8, a
    /// cache that keeps; empty drawing in turns).
    pub(crate) fn kept(&self) -> &[KeptCaster] {
        &self.kept
    }

    /// Bit `i`: cascade `i` is drawn this frame.
    pub(crate) fn drawn_mask(&self) -> u8 {
        self.drawn
            .iter()
            .enumerate()
            .filter(|(_, fit)| fit.is_some())
            .fold(0, |bits, (index, _)| bits | 1 << index)
    }

    /// Whether the instance in `slot` is a character this frame.
    #[cfg(test)]
    pub(crate) fn is_character(&self, slot: u32) -> bool {
        matches!(self.characters.get(slot as usize), Some(SlotCharacter::Character(_)))
    }
}

/// A caster of a receiver's (M5 L12), as [`ShadowPlan::receive`] ranks them.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Candidate {
    /// As a [`GpuReceived`] slot names it: its map, or its capsule with [`RECEIVED_CAPSULE`].
    caster: u32,
    /// Its group.
    group: u32,
    /// How surely its shadow falls on the receiver ([`falls_on`]), above 0.
    weight: f32,
    /// Its distance from the receiver along the light, grown by [`UNSURE_RANK`] as its weight falls:
    /// the lowest ranks are chosen.
    rank: f32,
}

impl Candidate {
    /// It draws a map, which a receiver past [`ShadowSettings::received_maps`] reads by its capsule.
    fn draws_map(&self) -> bool {
        self.caster & RECEIVED_CAPSULE == 0
    }
}

/// The capsule a receiver reads map `map`'s caster by past the cap (M6 P1), as a [`GpuReceived`]
/// slot names it: its entry in the tail past the casting capsules' [`MAX_CAPSULES`], one a map, so
/// it never depends on how many capsules cast or on another receiver's pick.
fn tail(map: u32) -> u32 {
    (MAX_CAPSULES as u32 + map) | RECEIVED_CAPSULE
}

/// Ranks the casters whose shadows can fall on group `receiver` of `groups` into `candidates`, the
/// lowest rank first (ties by caster): every other group that casts a map or a capsule.
fn rank_casters(
    receiver: usize,
    groups: &[CharacterGroup],
    light: LightSpace,
    candidates: &mut Vec<Candidate>,
) {
    candidates.clear();
    let at = |group: &CharacterGroup| (light.point(group.sphere.center), group.sphere.radius);
    let (receiver_at, receiver_radius) = at(&groups[receiver]);
    for (index, group) in groups.iter().enumerate() {
        let (caster, reach) = match group.cast {
            _ if index == receiver => continue,
            Cast::Map(map) => (u32::from(map), fit::CHARACTER_REACH),
            Cast::Capsule(capsule) => (u32::from(capsule) | RECEIVED_CAPSULE, CAPSULE_REACH),
            Cast::Nothing => continue,
        };
        let (caster_at, caster_radius) = at(group);
        let weight = falls_on((receiver_at, receiver_radius), (caster_at, caster_radius), reach);
        if weight > 0.0 {
            let rank = (caster_at.z - receiver_at.z).abs() + (1.0 - weight) * UNSURE_RANK;
            candidates.push(Candidate { caster, group: index as u32, weight, rank });
        }
    }
    candidates.sort_unstable_by(|a, b| a.rank.total_cmp(&b.rank).then(a.caster.cmp(&b.caster)));
}

/// How surely a caster's shadow can fall on a receiver, each a sphere in light space (its center,
/// z toward the light, and its radius), for a caster whose shadow reaches `reach` meters past it
/// away from the light: 0 where it can't (their discs don't overlap in the light's view, the
/// caster lies wholly behind the receiver, or the receiver lies wholly past its reach), growing to 1
/// over [`FALLS_ON_BAND`] past each.
fn falls_on(receiver: (Vec3, f32), caster: (Vec3, f32), reach: f32) -> f32 {
    let ((receiver, receiver_radius), (caster, caster_radius)) = (receiver, caster);
    let overlap = receiver_radius + caster_radius - receiver.truncate().distance(caster.truncate());
    let ahead = (caster.z + caster_radius) - (receiver.z - receiver_radius);
    let gap = (caster.z - caster_radius) - (receiver.z + receiver_radius);
    smoothstep(0.0, FALLS_ON_BAND, overlap)
        * smoothstep(0.0, FALLS_ON_BAND, ahead)
        * (1.0 - smoothstep(reach - FALLS_ON_BAND, reach, gap))
}

/// WGSL's `smoothstep`.
fn smoothstep(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The sphere around a body's capsule.
fn capsule_sphere(body: &CharacterBody) -> Sphere {
    Sphere { center: (body.base + body.top) * 0.5, radius: body.base.distance(body.top) * 0.5 + body.radius }
}

/// A cascade's or map's area as receivers read it.
fn area(fit: &CascadeFit) -> [f32; 4] {
    [fit.center.x, fit.center.y, 0.5 / fit.radius, fit.texel()]
}

/// A cascade's or map's depth transform, with `z` and `w` as its receivers read them.
fn depth(fit: &CascadeFit, z: f32, w: f32) -> [f32; 4] {
    let (scale, offset) = fit.depth_transform();
    [scale, offset, z, w]
}

#[cfg(test)]
mod tests {
    use glam::{Mat4, Vec2, Vec3};

    use super::*;
    use crate::character_prepass::ID_ENTRY_MASK;
    use crate::characters::CharacterList;
    use crate::gpu_types::Dequantize;
    use crate::mesh_pool::{DeformSource, Placement};
    use crate::shadows::CascadeRefit;
    use crate::{
        CharacterFace, CharacterInstance, CharacterLighting, DirectionalLight, InstanceDeltas, InstanceId,
        LightKind, LocalLight, MaterialDrive, MeshHandle, MeshInstance, ViewData,
    };

    const SETTINGS: ShadowSettings = ShadowSettings {
        cascades: 4,
        resolution: 2048,
        distance: 120,
        cached_cascades: 2,
        character_shadow: true,
        character_resolution: 1024,
        filter: super::super::ShadowFilter::Tent5,
        others: 4,
        received_maps: 4,
        spots: 4,
        cache: CascadeCache::Turns,
        light_latch: LightLatch::OFF,
        clouds: false,
        deck: super::super::DeckShadow::Hashed,
        classify: false,
        refit: CascadeRefit::Whole,
        caster_cull: super::super::CasterCulling::Fit,
    };

    /// A static unit cube (mesh 0), a deformable one (mesh 1), two more static ones (meshes 2 and 3), and a static
    /// one with a foliage stream (mesh 4), whose plant grass's trail moves (M6 S1g).
    fn meshes() -> Vec<MeshRecord> {
        let record = |streams| MeshRecord {
            streams,
            dequantize: Dequantize::default(),
            lods: Vec::new(),
            texel_density: Default::default(),
            lod_vertices: Vec::new(),
            lod_errors: Vec::new(),
            placement: Placement::default(),
            slots: Vec::new(),
            proxy: None,
            bounds: Sphere::around([[-0.5; 3], [0.5; 3]]),
            half: Vec3::ONE,
            palette_reach: Vec::new(),
            joint_sets: Default::default(),
            morph_reach: Vec::new(),
            foliage: None,
        };
        let slab =
            || MeshStreams::Slab { format: sapphire_assets::mesh::PositionFormat::Unorm16, first_vertex: 0 };
        vec![
            record(slab()),
            record(MeshStreams::Deformable(DeformSource::default())),
            record(slab()),
            record(slab()),
            MeshRecord { foliage: Some(0), ..record(slab()) },
        ]
    }

    fn instance(id: u64, mesh: u32, at: Vec3) -> MeshInstance {
        MeshInstance {
            id: InstanceId(id),
            mesh: MeshHandle::from_raw(mesh),
            transform: Mat4::from_translation(at),
        }
    }

    fn character(id: u64, body: CharacterBody) -> CharacterInstance {
        CharacterInstance {
            id: InstanceId(id),
            lighting: CharacterLighting::unstyled(DirectionalLight::default()),
            face: CharacterFace::default(),
            body,
            opacity: 1.0,
            drive: MaterialDrive::NONE,
        }
    }

    fn packet(characters: Vec<CharacterInstance>) -> FramePacket {
        let camera =
            CameraData::look_at(Vec3::new(0.0, 1.5, 4.0), Vec3::new(0.0, 1.0, 0.0), Vec3::Y, 0.75, 1.5, 0.05);
        FramePacket {
            views: vec![ViewData::new(camera)],
            sun: DirectionalLight { direction: Vec3::new(0.55, -0.7, -0.45), ..DirectionalLight::default() },
            characters,
            ..FramePacket::default()
        }
    }

    fn slots(instances: &[MeshInstance]) -> InstanceSlots {
        let mut slots = InstanceSlots::default();
        slots.apply(&InstanceDeltas { changed: instances.to_vec(), ..InstanceDeltas::default() });
        slots
    }

    /// Plans `packet`'s frame with `settings`, its characters resolved into `slots` by the
    /// character buffer's own list, as the renderer does.
    fn update(
        plan: &mut ShadowPlan,
        settings: &ShadowSettings,
        packet: &FramePacket,
        slots: &mut InstanceSlots,
    ) {
        update_capped(plan, settings, packet, slots, MAX_CAPSULES, 0.0);
    }

    /// [`update`] giving out at most `capsules` capsules, with every static mesh foliage the wind
    /// carries `wind` meters.
    fn update_capped(
        plan: &mut ShadowPlan,
        settings: &ShadowSettings,
        packet: &FramePacket,
        slots: &mut InstanceSlots,
        capsules: usize,
        wind: f32,
    ) {
        update_culled(plan, settings, packet, slots, (capsules, wind), CasterCull::NONE);
    }

    /// [`update_capped`] culling casters by `cull`.
    fn update_culled(
        plan: &mut ShadowPlan,
        settings: &ShadowSettings,
        packet: &FramePacket,
        slots: &mut InstanceSlots,
        (capsules, wind): (usize, f32),
        cull: CasterCull<'_>,
    ) {
        let mut list = CharacterList::default();
        list.update(packet, (&mut *slots, &[], &crate::characters::anime_family), false, None);
        let meshes = meshes();
        // These planning fixtures represent one opaque depth draw per live instance.
        let mut list_of_draws = DrawList::default();
        for (slot, _) in slots.live() {
            list_of_draws.commands[0][SurfaceVariant::OPAQUE.index()].push(crate::scene::DrawCommand {
                indices: 0..3,
                first_vertex: 0,
                slot,
                draw_id: slot,
                material: crate::materials::MaterialHandle::from_raw(0),
                mesh: MeshHandle::from_raw(0),
                submesh: 0,
                levels: 1,
                outline: false,
                foliage: 0,
            });
        }
        plan.update(
            settings,
            packet,
            slots,
            &meshes,
            &|_, _| wind,
            &list_of_draws,
            list.table(),
            (4096, 2048),
            cull,
            capsules,
        );
    }

    #[test]
    fn live_slots_without_depth_commands_clear_once_then_remain_empty() {
        let mut slots = slots(&[instance(1, 0, Vec3::ZERO)]);
        let packet = packet(Vec::new());
        let mut characters = CharacterList::default();
        characters.update(&packet, (&mut slots, &[], &crate::characters::anime_family), false, None);
        let meshes = meshes();
        let mut list = DrawList::default();
        let transparent = SurfaceVariant::ALL
            .into_iter()
            .find(|variant| variant.coverage == crate::pipelines::Coverage::Transparent)
            .expect("transparent variant");
        list.commands[0][transparent.index()].push(crate::scene::DrawCommand {
            indices: 0..3,
            first_vertex: 0,
            slot: 0,
            draw_id: 0,
            material: crate::materials::MaterialHandle::from_raw(0),
            mesh: MeshHandle::from_raw(0),
            submesh: 0,
            levels: 1,
            outline: false,
            foliage: 0,
        });
        let mut plan = ShadowPlan::default();
        plan.update(
            &SETTINGS,
            &packet,
            &slots,
            &meshes,
            &|_, _| 0.0,
            &list,
            characters.table(),
            (4096, 2048),
            CasterCull::NONE,
            MAX_CAPSULES,
        );
        assert_eq!(plan.drawn_mask(), 0b1111, "new maps must be cleared");
        plan.update(
            &SETTINGS,
            &packet,
            &slots,
            &meshes,
            &|_, _| 0.0,
            &list,
            characters.table(),
            (4096, 2048),
            CasterCull::NONE,
            MAX_CAPSULES,
        );
        assert_eq!(plan.drawn_mask(), 0, "transparent geometry writes no shadow depth");
        list.commands[0][transparent.index()].clear();
        plan.update(
            &SETTINGS,
            &packet,
            &slots,
            &meshes,
            &|_, _| 0.0,
            &list,
            characters.table(),
            (4096, 2048),
            CasterCull::NONE,
            MAX_CAPSULES,
        );
        assert_eq!(plan.drawn_mask(), 0, "a disowned slot also writes no depth");
    }

    #[test]
    fn characters_cast_only_into_their_maps_and_the_environment_into_cascades() {
        let body = CharacterBody::capsule(Vec3::new(0.0, 0.25, 0.0), Vec3::new(0.0, 1.6, 0.0), 0.25);
        let instances =
            [instance(1, 0, Vec3::ZERO), instance(2, 1, Vec3::Y), instance(3, 0, Vec3::new(2.0, 0.0, 0.0))];
        let mut slots = slots(&instances);
        // Instances 1 and 2 are one character (the same body); 3 is environment.
        let packet = packet(vec![character(1, body), character(2, body)]);
        let mut plan = ShadowPlan::default();
        update(&mut plan, &SETTINGS, &packet, &mut slots);
        assert!(plan.active);
        assert_eq!(plan.drawn_mask(), 0b1111, "every cascade on the first frame");
        assert_eq!(plan.maps.len(), 1, "one character, one map");
        for slot in [0, 1] {
            assert!(plan.is_character(slot));
            let caster = plan.casters[slot as usize];
            assert_eq!((caster.cascades, caster.map), (0, Some(0)), "never a cascade");
        }
        assert!(!plan.is_character(2));
        assert_eq!(plan.casters[2].map, None);
        assert_eq!(plan.casters[2].cascades & 1, 1, "the environment casts into the first cascade");
        // The entries: the fallback and the character's, which its instances share.
        assert_eq!(plan.uniforms.counts, [4, 1, 0, 2]);
        // Its map holds the whole body and the deformable instance's bounds.
        let fit = plan.maps[0];
        for point in [body.base, body.top, Vec3::new(0.5, 1.5, 0.5)] {
            assert!(fit.holds(&Sphere { center: point, radius: 0.0 }), "{point}");
        }
    }

    /// A body lying down leaves the bind pose's sphere: its map follows the pose, and goes back to
    /// the very fit it had when the pose comes back inside.
    #[test]
    fn a_characters_map_holds_the_pose_it_was_given() {
        let body = CharacterBody::capsule(Vec3::new(0.0, 0.25, 0.0), Vec3::new(0.0, 1.6, 0.0), 0.25);
        let mut slots = slots(&[instance(1, 1, Vec3::ZERO)]);
        let packet = packet(vec![character(1, body)]);
        let mut plan = ShadowPlan::default();
        update(&mut plan, &SETTINGS, &packet, &mut slots);
        let held = plan.maps[0];

        let head = Sphere { center: Vec3::new(0.0, 0.3, -2.4), radius: 0.0 };
        assert!(!held.holds(&head), "the bind pose's fit cuts the head off");
        slots.set_posed(0, Some(Sphere { center: Vec3::new(0.0, 0.3, -1.4), radius: 1.2 }));
        update(&mut plan, &SETTINGS, &packet, &mut slots);
        assert!(plan.maps[0].holds(&head));

        slots.set_posed(0, None);
        update(&mut plan, &SETTINGS, &packet, &mut slots);
        assert_eq!(plan.maps[0], held);
    }

    #[test]
    fn phones_cast_capsules_and_bodiless_characters_cast_nothing() {
        let mobile = ShadowSettings { cascades: 2, cached_cascades: 1, character_shadow: false, ..SETTINGS };
        let body = CharacterBody::capsule(Vec3::ZERO, Vec3::Y, 0.3);
        let instances = [instance(1, 0, Vec3::ZERO), instance(2, 0, Vec3::X)];
        let packet = packet(vec![character(1, body), character(2, CharacterBody::default())]);
        let mut plan = ShadowPlan::default();
        update(&mut plan, &mobile, &packet, &mut slots(&instances));
        assert!(plan.maps.is_empty());
        assert_eq!(plan.uniforms.counts[..3], [2, 0, 1]);
        assert_eq!(plan.uniforms.capsules[0].base, [0.0, 0.0, 0.0, 0.3]);
        assert_eq!(plan.uniforms.capsules[0].top, [0.0, 1.0, 0.0, 0.0]);
        assert!(plan.is_character(1), "a character without a body still never casts into the cascades");
        assert_eq!(plan.casters[1], SlotCaster::default());
        assert_eq!((plan.stats.capsules, plan.stats.character_maps), (1, 0));
    }

    /// With capsule bins off a frame gives out the 16 capsules it always did, and with them on the
    /// same 16 first, in the same order, then the rest up to 64 (M5 L18).
    #[test]
    fn a_crowd_casts_sixteen_capsules_unbinned_and_every_one_binned() {
        use crate::lights::capsule_bins::UNBINNED_CAPSULES;
        let mobile = ShadowSettings { cascades: 2, cached_cascades: 1, character_shadow: false, ..SETTINGS };
        let instances: Vec<MeshInstance> = (0..70)
            .map(|index| {
                instance(index, 0, Vec3::new((index % 10) as f32 * 2.0, 0.0, (index / 10) as f32 * -2.0))
            })
            .collect();
        let characters = instances
            .iter()
            .map(|instance| {
                let base = instance.transform.transform_point3(Vec3::ZERO);
                character(instance.id.0, CharacterBody::capsule(base, base + Vec3::Y, 0.25))
            })
            .collect();
        let packet = packet(characters);
        let mut plain = ShadowPlan::default();
        update_capped(&mut plain, &mobile, &packet, &mut slots(&instances), UNBINNED_CAPSULES, 0.0);
        let mut binned = ShadowPlan::default();
        update_capped(&mut binned, &mobile, &packet, &mut slots(&instances), MAX_CAPSULES, 0.0);
        assert_eq!(plain.uniforms.counts[2], UNBINNED_CAPSULES as u32);
        assert_eq!(binned.uniforms.counts[2], MAX_CAPSULES as u32, "70 characters fill the 64");
        assert_eq!(
            plain.uniforms.capsules[..UNBINNED_CAPSULES],
            binned.uniforms.capsules[..UNBINNED_CAPSULES]
        );
        assert_eq!(plain.stats.capsules, 16);
        assert_eq!(binned.stats.capsules, 64);
    }

    #[test]
    fn the_nearest_characters_get_maps_and_the_rest_capsules() {
        let instances: Vec<MeshInstance> =
            (0..12).map(|index| instance(index, 0, Vec3::new(0.0, 0.0, -(index as f32) * 3.0))).collect();
        let characters = instances
            .iter()
            .map(|instance| {
                let base = instance.transform.transform_point3(Vec3::ZERO);
                character(instance.id.0, CharacterBody::capsule(base, base + Vec3::Y, 0.25))
            })
            .collect();
        let mut plan = ShadowPlan::default();
        update(&mut plan, &SETTINGS, &packet(characters), &mut slots(&instances));
        assert_eq!(plan.maps.len(), MAX_CHARACTER_MAPS);
        assert_eq!(plan.uniforms.counts[2], 12 - MAX_CHARACTER_MAPS as u32, "the rest cast capsules");
        for slot in 0..MAX_CHARACTER_MAPS as u32 {
            assert_eq!(plan.casters[slot as usize].map, Some(slot as u8), "nearest first");
        }
        assert_eq!(plan.casters[MAX_CHARACTER_MAPS].map, None);
        // The capsules go nearest first too.
        let first = plan.uniforms.capsules[0].base;
        assert!((first[2] + 3.0 * MAX_CHARACTER_MAPS as f32).abs() < 1e-5, "{first:?}");
    }

    /// A posed instance by the camera: it casts into every cascade.
    /// A deformable instance posed to reach into every cascade: it casts by its posed bounds
    /// (M5 D3).
    fn everywhere() -> InstanceSlots {
        let mut slots = slots(&[instance(1, 1, Vec3::ZERO)]);
        slots.set_posed(0, Some(Sphere { center: Vec3::ZERO, radius: 500.0 }));
        slots
    }

    #[test]
    fn cached_cascades_take_turns_and_everything_redraws_when_the_light_steps() {
        let mut slots = everywhere();
        let mut packet = packet(Vec::new());
        let mut plan = ShadowPlan::default();
        update(&mut plan, &SETTINGS, &packet, &mut slots);
        assert_eq!(plan.drawn_mask(), 0b1111);
        let mut masks = Vec::new();
        for _ in 0..4 {
            update(&mut plan, &SETTINGS, &packet, &mut slots);
            masks.push(plan.drawn_mask());
        }
        assert_eq!(masks, [0b1011, 0b0111, 0b1011, 0b0111], "the far two alternate");
        assert_eq!((plan.stats.cascades_drawn, plan.stats.cascades_cached), (3, 1));
        // A sub-step turn of the sun keeps the cache; a step draws everything again.
        packet.sun.direction = Vec3::new(0.5501, -0.7, -0.45);
        update(&mut plan, &SETTINGS, &packet, &mut slots);
        assert_ne!(plan.drawn_mask(), 0b1111);
        packet.sun.direction = Vec3::new(0.6, -0.7, -0.45);
        update(&mut plan, &SETTINGS, &packet, &mut slots);
        assert_eq!(plan.drawn_mask(), 0b1111);
        assert_eq!(plan.stats.light_steps, 1);
        // One cached cascade is drawn every other frame; a cut draws them all.
        let mobile = ShadowSettings { cascades: 2, cached_cascades: 1, ..SETTINGS };
        let mut plan = ShadowPlan::default();
        let masks: Vec<u8> = (0..5)
            .map(|_| {
                update(&mut plan, &mobile, &packet, &mut slots);
                plan.drawn_mask()
            })
            .collect();
        assert_eq!(masks, [0b11, 0b01, 0b11, 0b01, 0b11]);
        packet.views[0].cut = true;
        update(&mut plan, &mobile, &packet, &mut slots);
        assert_eq!(plan.drawn_mask(), 0b11, "a cut");
    }

    #[test]
    fn a_cached_cascade_left_behind_by_the_view_is_drawn_early() {
        let mut slots = everywhere();
        let mut packet = packet(Vec::new());
        let mut plan = ShadowPlan::default();
        update(&mut plan, &SETTINGS, &packet, &mut slots);
        update(&mut plan, &SETTINGS, &packet, &mut slots);
        assert_eq!(plan.drawn_mask(), 0b1011);
        // The camera turns around: cascade 3 is cached, but its square is now behind the view.
        packet.views[0].camera = CameraData::look_at(
            Vec3::new(0.0, 1.5, 4.0),
            Vec3::new(0.0, 1.0, 20.0),
            Vec3::Y,
            0.75,
            1.5,
            0.05,
        );
        update(&mut plan, &SETTINGS, &packet, &mut slots);
        assert_eq!(plan.drawn_mask(), 0b1111);
    }

    #[test]
    fn environment_casters_are_culled_per_cascade() {
        // One cube by the camera and one far away: the far one misses the first cascade.
        let instances = [
            instance(1, 0, Vec3::ZERO),
            instance(2, 0, Vec3::new(0.0, 0.0, -80.0)),
            instance(3, 1, Vec3::new(500.0, 0.0, 0.0)),
        ];
        let mut plan = ShadowPlan::default();
        update(&mut plan, &SETTINGS, &packet(Vec::new()), &mut slots(&instances));
        assert_eq!(plan.casters[0].cascades & 1, 1);
        assert_eq!(plan.casters[1].cascades & 1, 0, "past the first cascade");
        assert_ne!(plan.casters[1].cascades & 0b1000, 0, "in the last");
        assert_eq!(plan.casters[2].cascades, 0, "deformable and no character: by its posed bounds, too far");
    }

    #[test]
    fn the_wind_keeps_swaying_foliage_in_the_cascades_it_reaches() {
        // The first place, walking away from the camera, where a cube falls out of the first
        // cascade; there, a margin of a meter (foliage's wind) keeps it in.
        let first_cascade = |at: Vec3, margin: f32| {
            let mut plan = ShadowPlan::default();
            let slots = slots(&[instance(1, 0, at)]);
            plan.update(
                &SETTINGS,
                &packet(Vec::new()),
                &slots,
                &meshes(),
                &|_, _| margin,
                &DrawList::default(),
                CharacterList::default().table(),
                (4096, 2048),
                CasterCull::NONE,
                MAX_CAPSULES,
            );
            plan.casters[0].cascades & 1 == 1
        };
        let outside = (0..400)
            .map(|step| Vec3::new(0.0, 0.0, -0.25 * step as f32))
            .find(|&at| !first_cascade(at, 0.0))
            .expect("past the first cascade within 100 m");
        assert!(first_cascade(outside, 1.0), "the wind's margin reaches back in at {outside}");
    }

    #[test]
    fn frames_without_a_view_plan_nothing_and_start_the_cache_over() {
        let mut slots = everywhere();
        let mut plan = ShadowPlan::default();
        update(&mut plan, &SETTINGS, &packet(Vec::new()), &mut slots);
        update(&mut plan, &SETTINGS, &FramePacket::default(), &mut slots);
        assert!(!plan.active && plan.drawn_mask() == 0);
        update(&mut plan, &SETTINGS, &packet(Vec::new()), &mut slots);
        assert_eq!(plan.drawn_mask(), 0b1111);
    }

    #[test]
    fn a_cascade_nothing_casts_into_is_drawn_once_and_left_empty() {
        // A cube by the camera casts into the near two cascades; the far two are drawn empty
        // once, then left as they are, cached or not.
        let mut instances = vec![instance(1, 0, Vec3::ZERO)];
        let mut plan = ShadowPlan::default();
        update(&mut plan, &SETTINGS, &packet(Vec::new()), &mut slots(&instances));
        assert_eq!(plan.drawn_mask(), 0b1111, "the first frame clears every map");
        assert_eq!((plan.stats.caster_draws, plan.stats.culled_draws), (2, 2));
        update(&mut plan, &SETTINGS, &packet(Vec::new()), &mut slots(&instances));
        assert_eq!(plan.drawn_mask(), 0b0011);
        assert_eq!((plan.stats.caster_draws, plan.stats.culled_draws), (2, 0));
        assert_eq!((plan.stats.cascades_drawn, plan.stats.cascades_cached), (2, 2));
        // Their fits are kept for the receivers all the same.
        assert!(plan.uniforms.cascades.iter().all(|cascade| cascade.area[2] > 0.0));
        // A caster far away: the far cascade is drawn on its turn, and again while it holds it.
        instances.push(instance(2, 0, Vec3::new(0.0, 0.0, -80.0)));
        let masks: Vec<u8> = (0..3)
            .map(|_| {
                update(&mut plan, &SETTINGS, &packet(Vec::new()), &mut slots(&instances));
                plan.drawn_mask()
            })
            .collect();
        assert_eq!(masks.iter().filter(|&&mask| mask & 0b1000 != 0).count(), 1, "{masks:?}");
        // A step of the light draws again only the cascades that hold something.
        let mut stepped = packet(Vec::new());
        stepped.sun.direction = Vec3::new(0.6, -0.7, -0.45);
        update(&mut plan, &SETTINGS, &stepped, &mut slots(&instances[..1]));
        assert_eq!(plan.drawn_mask(), 0b1011, "cascade 3 is cleared of the cube that left");
        update(&mut plan, &SETTINGS, &stepped, &mut slots(&instances[..1]));
        assert_eq!(plan.drawn_mask() & 0b1100, 0, "and then left empty");
    }

    #[test]
    fn a_cascade_terrain_may_cast_into_is_never_left_empty() {
        // Terrain (M6 W13a) casts with no slot, its patches chosen after the plan: the far two
        // cascades, which the cube alone leaves empty after the first frame, are drawn on their
        // turns as for the foliage field's plants (M6 G2a), never left holding an old fit's ground.
        let instances = vec![instance(1, 0, Vec3::ZERO)];
        let masks = |cull: CasterCull<'static>| {
            let mut plan = ShadowPlan::default();
            let masks: Vec<u8> = (0..5)
                .map(|_| {
                    let packet = packet(Vec::new());
                    update_culled(
                        &mut plan,
                        &SETTINGS,
                        &packet,
                        &mut slots(&instances),
                        (MAX_CAPSULES, 0.0),
                        cull,
                    );
                    plan.drawn_mask()
                })
                .collect();
            masks
        };
        let alone = masks(CasterCull::NONE);
        let with_terrain = masks(CasterCull { terrain: true, ..CasterCull::NONE });
        let after_first = |masks: &[u8]| masks[1..].iter().fold(0, |all, mask| all | mask);
        assert_eq!(after_first(&alone) & 0b1100, 0, "{alone:?}: left empty");
        assert_eq!(after_first(&with_terrain), 0b1111, "{with_terrain:?}: each drawn on its turn");
        for (alone, with_terrain) in alone.iter().zip(&with_terrain) {
            assert_eq!(alone & with_terrain, *alone, "terrain only adds cascades");
        }
    }

    /// Desktop-High's latch (`tiers.ron`).
    const LATCH: LightLatch = LightLatch { frames: 30, steps: 8 };

    /// The sun toward a light whose shadow slope is `steps` slope steps from a dusk sun's, along a
    /// line twice as steep in x as in z, a quarter step on so no frame rounds a tie.
    fn sun_at(steps: f32) -> Vec3 {
        let slope = Vec2::new(2.5, -1.2) + Vec2::new(1.0, 0.5).normalize() * (steps + 0.25) * fit::SLOPE_STEP;
        -Vec3::new(slope.x, 1.0, slope.y)
    }

    /// Plans `frames` frames of a sun turning `rate` slope steps a frame under `latch`, from step
    /// `from`, and gives each frame the slope the shadows were cast along and the newest.
    fn turn(
        plan: &mut ShadowPlan,
        latch: LightLatch,
        (from, rate, frames): (f32, f32, u32),
        slots: &mut InstanceSlots,
    ) -> Vec<(Slope, Slope)> {
        let settings = ShadowSettings { light_latch: latch, ..SETTINGS };
        let mut packet = packet(Vec::new());
        (0..frames)
            .map(|frame| {
                packet.sun.direction = sun_at(from + rate * frame as f32);
                update(plan, &settings, &packet, slots);
                (plan.light.expect("a frame with a view takes a light"), Slope::of(-packet.sun.direction))
            })
            .collect()
    }

    /// The frames of `frames` on which the shadows took a new light.
    fn taken_at(frames: &[(Slope, Slope)]) -> Vec<usize> {
        (1..frames.len()).filter(|&at| frames[at].0 != frames[at - 1].0).collect()
    }

    #[test]
    fn the_latch_takes_a_step_every_so_many_frames_and_never_falls_its_steps_behind() {
        let mut slots = everywhere();
        // Slower than a step every 30 frames, every step is taken as it comes.
        let mut plan = ShadowPlan::default();
        let frames = turn(&mut plan, LATCH, (0.0, 0.01, 600), &mut slots);
        assert!(frames.iter().all(|(held, newest)| held == newest));
        let taken = taken_at(&frames);
        assert!(taken.len() > 3);
        assert_eq!((plan.stats.light_steps as usize, plan.stats.light_steps_held), (taken.len(), 0));
        // Faster, the frames govern: a step taken at most every 30 frames, each the light's newest.
        for rate in [0.1, 0.2] {
            let mut plan = ShadowPlan::default();
            let frames = turn(&mut plan, LATCH, (0.0, rate, 600), &mut slots);
            let taken = taken_at(&frames);
            assert!(taken.windows(2).all(|pair| pair[1] - pair[0] >= 30), "{rate}: {taken:?}");
            assert!(taken.iter().all(|&at| frames[at].0 == frames[at].1), "{rate}: the newest is taken");
            assert_eq!(plan.stats.light_steps as usize, taken.len());
            let stepped = (1..frames.len()).filter(|&at| frames[at].1 != frames[at - 1].1).count();
            assert!(taken.len() <= 600 / 30 && taken.len() < stepped, "{rate}: {} of {stepped}", taken.len());
            assert!(plan.stats.light_steps_held as usize >= stepped - taken.len(), "{rate}");
        }
        // Faster still, the steps govern: the shadows never fall 8 steps behind, and a light turning
        // under a step a frame moves them by 8 at a step and less than 9 with the rounding, 12 to
        // 13.5 cm at a 3 m post's tip.
        for rate in [0.5, 0.9, 2.5] {
            let mut plan = ShadowPlan::default();
            let frames = turn(&mut plan, LATCH, (0.0, rate, 300), &mut slots);
            assert!(frames.iter().all(|&(held, newest)| !held.at_least_apart(newest, LATCH.steps)), "{rate}");
            let most = if rate < 1.0 { LATCH.steps + 1 } else { LATCH.steps + 4 };
            let taken = taken_at(&frames);
            for &at in &taken {
                assert!(!frames[at - 1].0.at_least_apart(frames[at].0, most), "{rate}: at {at}");
            }
            // A step taken each time the light has turned at least 6.5 steps, its 8 less the rounding.
            let bound = (300.0 * rate / 6.5).ceil() as usize + 1;
            assert!(taken.len() <= bound, "{rate}: {} steps taken", taken.len());
        }
    }

    #[test]
    fn a_cut_a_jump_and_a_frame_without_a_view_take_the_newest_light_at_once() {
        let latched = ShadowSettings { light_latch: LATCH, ..SETTINGS };
        let mut slots = everywhere();
        let mut packet = packet(Vec::new());
        let mut plan = ShadowPlan::default();
        let mut plan_at = |packet: &FramePacket, plan: &mut ShadowPlan| {
            update(plan, &latched, packet, &mut slots);
            (plan.light, plan.drawn_mask(), plan.stats.light_stepped, plan.stats.light_step_held)
        };
        let at = |steps: f32| Some(Slope::of(-sun_at(steps)));
        packet.sun.direction = sun_at(0.0);
        assert_eq!(plan_at(&packet, &mut plan), (at(0.0), 0b1111, false, false), "the first frame");
        plan_at(&packet, &mut plan);
        packet.sun.direction = sun_at(1.0);
        let held = plan_at(&packet, &mut plan);
        assert_eq!((held.0, held.2, held.3), (at(0.0), false, true), "a step held");
        assert_ne!(held.1, 0b1111, "the cache kept");
        packet.views[0].cut = true;
        assert_eq!(plan_at(&packet, &mut plan), (at(1.0), 0b1111, true, false), "a cut");
        packet.views[0].cut = false;
        packet.sun.direction = sun_at(2.0);
        assert_eq!(plan_at(&packet, &mut plan).0, at(1.0));
        // The key light passing from the sun to the moon, or a scrubbed hour.
        packet.sun.direction = Vec3::new(-0.4, -0.7, 0.45);
        let moon = Some(Slope::of(-packet.sun.direction));
        assert_eq!(plan_at(&packet, &mut plan), (moon, 0b1111, true, false), "a jump");
        packet.sun.direction = Vec3::new(-0.4, -0.7, 0.456);
        let newest = Slope::of(-packet.sun.direction);
        assert_ne!(Some(newest), moon);
        assert_eq!(plan_at(&packet, &mut plan).0, moon, "held");
        let views = std::mem::take(&mut packet.views);
        plan_at(&packet, &mut plan);
        packet.views = views;
        let after = plan_at(&packet, &mut plan);
        assert_eq!(after, (Some(newest), 0b1111, true, false), "after a frame without a view");
        assert_eq!((plan.stats.light_steps, plan.stats.light_steps_held), (3, 3));
    }

    #[test]
    fn with_the_latch_off_every_step_is_taken_on_its_frame_as_before() {
        // As before M6 S1: each frame casts along the newest quantized light, each change of it a step
        // that draws every cascade, and nothing is held. A latch of one frame latches nothing either.
        // Nor does a bound of none, whatever its frames.
        let unbounded = LightLatch { frames: 30, steps: 0 };
        assert!(!unbounded.latches() && LightLatch { frames: 2, steps: 1 }.latches());
        let latches = [
            LightLatch::OFF,
            LightLatch { frames: 1, steps: 3 },
            LightLatch { frames: 0, steps: 8 },
            unbounded,
        ];
        for latch in latches {
            let settings = ShadowSettings { light_latch: latch, ..SETTINGS };
            let mut slots = everywhere();
            let mut packet = packet(Vec::new());
            let mut plan = ShadowPlan::default();
            let (mut before, mut steps) = (None, 0);
            for frame in 0..120 {
                packet.sun.direction = sun_at(0.7 * frame as f32);
                packet.views[0].cut = frame == 50;
                update(&mut plan, &settings, &packet, &mut slots);
                let newest = fit::quantize(-packet.sun.direction);
                assert_eq!(plan.uniforms.light_z, newest.extend(0.0).to_array(), "{latch:?} {frame}");
                let stepped = before.is_some_and(|before| before != newest);
                steps += u32::from(stepped);
                assert_eq!((plan.stats.light_stepped, plan.stats.light_step_held), (stepped, false));
                if stepped || frame == 0 || frame == 50 {
                    assert_eq!(plan.drawn_mask(), 0b1111, "{latch:?} {frame}");
                }
                before = Some(newest);
            }
            assert_eq!((plan.stats.light_steps, plan.stats.light_steps_held), (steps, 0), "{latch:?}");
            assert!(steps > 70, "{steps}");
        }
    }

    #[test]
    fn the_cascades_a_lost_frame_drew_are_drawn_again() {
        // A cube by the camera casts into the near two cascades. A frame that removes it plans
        // them drawn, emptied, but its passes never run (M1 review RA-001): the next frame
        // draws them again, clearing the cube's shadow, rather than take them for empty.
        let cube = [instance(1, 0, Vec3::ZERO)];
        let mut plan = ShadowPlan::default();
        update(&mut plan, &SETTINGS, &packet(Vec::new()), &mut slots(&cube));
        update(&mut plan, &SETTINGS, &packet(Vec::new()), &mut slots(&cube));
        update(&mut plan, &SETTINGS, &packet(Vec::new()), &mut slots(&[]));
        assert_eq!(plan.drawn_mask(), 0b0011, "the near two, emptied");
        plan.not_drawn();
        update(&mut plan, &SETTINGS, &packet(Vec::new()), &mut slots(&[]));
        assert_eq!(plan.drawn_mask(), 0b0011, "drawn again, though nothing casts into them");
        update(&mut plan, &SETTINGS, &packet(Vec::new()), &mut slots(&[]));
        assert_eq!(plan.drawn_mask(), 0, "and then left empty");
        // A step of the light fits every cascade anew: lost, they are all drawn again, where a
        // frame that ran leaves the far two to take turns.
        let mut slots = everywhere();
        let mut packet = packet(Vec::new());
        let mut plan = ShadowPlan::default();
        update(&mut plan, &SETTINGS, &packet, &mut slots);
        update(&mut plan, &SETTINGS, &packet, &mut slots);
        packet.sun.direction = Vec3::new(0.6, -0.7, -0.45);
        update(&mut plan, &SETTINGS, &packet, &mut slots);
        assert_eq!(plan.drawn_mask(), 0b1111, "the step");
        plan.not_drawn();
        update(&mut plan, &SETTINGS, &packet, &mut slots);
        assert_eq!(plan.drawn_mask(), 0b1111, "the step again");
        update(&mut plan, &SETTINGS, &packet, &mut slots);
        assert_eq!(plan.drawn_mask().count_ones(), 3, "then in turns");
    }

    const KEPT: ShadowSettings = ShadowSettings { cache: CascadeCache::Kept, ..SETTINGS };

    /// A cube by the camera and one far off, in the far cascades (M5 D8's fixtures).
    fn near_and_far() -> InstanceSlots {
        slots(&[instance(1, 0, Vec3::ZERO), instance(2, 0, Vec3::new(0.0, 0.0, -80.0))])
    }

    /// Plans `frames` frames, each drawn (its slots settled and the next frame's empty deltas applied
    /// after), and gives each one's mask.
    fn masks(
        plan: &mut ShadowPlan,
        settings: &ShadowSettings,
        packet: &FramePacket,
        slots: &mut InstanceSlots,
        frames: usize,
    ) -> Vec<u8> {
        (0..frames)
            .map(|_| {
                update(plan, settings, packet, slots);
                slots.settle_drawn();
                // The next frame's deltas, none, as the renderer applies them every frame.
                slots.apply(&InstanceDeltas::default());
                plan.drawn_mask()
            })
            .collect()
    }

    #[test]
    fn a_kept_cascade_is_drawn_again_only_once_something_in_it_changes() {
        let packet = packet(Vec::new());
        let mut slots = near_and_far();
        let mut plan = ShadowPlan::default();
        assert_eq!(masks(&mut plan, &KEPT, &packet, &mut slots, 1), [0b1111], "the first frame draws all");
        assert!(plan.casters[1].cascades & 0b1000 != 0, "the far cube is in the last cascade");
        assert_eq!(masks(&mut plan, &KEPT, &packet, &mut slots, 4), [0; 4], "nothing changed: nothing drawn");
        assert_eq!(plan.stats.cascades_cached, 4);
        // The far cube moves: the cascades it was in or is in now are drawn again, the fresh ones
        // at once and the cached ones on their turns, once each.
        let far = plan.casters[1].cascades;
        let moved = instance(2, 0, Vec3::new(1.0, 0.0, -80.0));
        slots.apply(&InstanceDeltas { changed: vec![moved], ..InstanceDeltas::default() });
        update(&mut plan, &KEPT, &packet, &mut slots);
        assert_eq!(plan.stats.moving_casters, 1);
        let far = far | plan.casters[1].cascades;
        let mut drawn = plan.drawn_mask();
        slots.settle_drawn();
        let after = masks(&mut plan, &KEPT, &packet, &mut slots, 4);
        assert_eq!(plan.stats.moving_casters, 0, "at rest");
        for mask in &after[..1] {
            assert_eq!(drawn & mask, 0, "each once: {drawn:#b} then {after:?}");
            drawn |= mask;
        }
        assert_eq!(drawn, far, "{after:?}");
        assert_eq!(after[1..], [0; 3]);
    }

    /// M6 S1g: the fresh cascades cull their casters to the receivers in view and the held ones by their fits. A
    /// caster in view keeps every cascade its fit gives it; casters round the eye, behind it and beside the view, lose
    /// fresh ones; no cascade gains one; and a frame with an inset culls by the fits alone.
    #[test]
    fn fresh_cascades_cull_casters_to_the_receivers_in_view() {
        let view = ShadowSettings { caster_cull: super::super::CasterCulling::View, ..KEPT };
        // The camera stands at (0, 1.5, 4) looking down -z: cubes in a ring round it at 3 and 8 m, and one ahead.
        let mut instances: Vec<MeshInstance> = (0..16)
            .map(|index| {
                let angle = index as f32 * std::f32::consts::TAU / 16.0;
                let radius = if index % 2 == 0 { 3.0 } else { 8.0 };
                instance(index + 1, 0, Vec3::new(radius * angle.sin(), 0.0, 4.0 - radius * angle.cos()))
            })
            .collect();
        instances.push(instance(100, 0, Vec3::new(0.0, 0.0, -1.0)));
        let fresh = (1u8 << (KEPT.cascades - KEPT.cached_cascades)) - 1;
        let plan_with = |settings: &ShadowSettings, packet: &FramePacket| {
            let (mut plan, mut slots) = (ShadowPlan::default(), slots(&instances));
            update(&mut plan, settings, packet, &mut slots);
            plan
        };
        let packet = packet(Vec::new());
        let (by_fit, by_view) = (plan_with(&KEPT, &packet), plan_with(&view, &packet));
        assert!(by_view.regioned && !by_fit.regioned);
        let mut culled = 0;
        for (slot, (fit, view)) in by_fit.casters.iter().zip(&by_view.casters).enumerate() {
            assert_eq!(
                fit.cascades & !fresh,
                view.cascades & !fresh,
                "slot {slot}: the held cascades by their fits"
            );
            assert_eq!(view.cascades & !fit.cascades, 0, "slot {slot}: none gained");
            culled += (fit.cascades & !view.cascades).count_ones();
        }
        let ahead = instances.len() - 1;
        assert_ne!(by_fit.casters[ahead].cascades & fresh, 0, "the cube ahead is in a fresh cascade");
        assert_eq!(by_view.casters[ahead].cascades, by_fit.casters[ahead].cascades, "in view, kept");
        assert!(culled >= 4, "{culled} fresh cascades' casters culled");
        assert!(
            by_view.caster_region(0).is_some() && by_view.caster_region(3).is_none(),
            "the field's and terrain's"
        );
        // An inset reads the maps where its instances stand, far from the view: the frame culls by the fits.
        let mut inset = packet.clone();
        inset.insets.push(crate::InsetView {
            inset: 0,
            camera: packet.views[0].camera,
            size: (64, 64),
            instances: crate::PacketRange::default(),
            exposure: 1.0,
            ambient: crate::AmbientLight::default(),
            backdrop: Vec3::ZERO,
            soft_backdrop: 0.0,
            cutin: None,
        });
        let by_inset = plan_with(&view, &inset);
        assert!(!by_inset.regioned && by_inset.caster_region(0).is_none());
        assert_eq!(by_inset.casters, by_fit.casters);
    }

    /// M6 S1g: a fresh map culled to the receivers in view holds what a later frame needs of the casters with no slot
    /// (terrain's patches here) only while that frame's region lies within its own: a character coming behind the
    /// eye, a reader of the maps, leaves it stale where culling by the fits leaves it as it was.
    #[test]
    fn a_kept_map_culled_to_the_view_is_drawn_again_once_a_reader_comes_outside_its_region() {
        let view = ShadowSettings { caster_cull: super::super::CasterCulling::View, ..KEPT };
        let fresh = (1u8 << (KEPT.cascades - KEPT.cached_cascades)) - 1;
        let terrain = CasterCull { terrain: true, ..CasterCull::NONE };
        let behind = Vec3::new(0.0, 0.8, 9.0);
        let body = CharacterBody::capsule(behind - 0.55 * Vec3::Y, behind + 0.55 * Vec3::Y, 0.25);
        for (settings, redrawn) in [(KEPT, 0), (view, fresh)] {
            let (mut plan, mut slots) = (ShadowPlan::default(), near_and_far());
            let quiet = packet(Vec::new());
            for frame in 0..3 {
                update_culled(&mut plan, &settings, &quiet, &mut slots, (MAX_CAPSULES, 0.0), terrain);
                slots.settle_drawn();
                slots.apply(&InstanceDeltas::default());
                if frame > 0 {
                    assert_eq!(
                        plan.drawn_mask() & fresh,
                        0,
                        "{:?}, frame {frame}: kept",
                        settings.caster_cull
                    );
                }
            }
            let with = packet(vec![character(7, body)]);
            slots.apply(&InstanceDeltas {
                changed: vec![instance(7, 0, behind)],
                ..InstanceDeltas::default()
            });
            update_culled(&mut plan, &settings, &with, &mut slots, (MAX_CAPSULES, 0.0), terrain);
            assert_eq!(plan.drawn_mask() & fresh, redrawn, "{:?}: the reader behind", settings.caster_cull);
            if settings.caster_cull == super::super::CasterCulling::View {
                assert!(plan.region.readers() > 0, "the character behind the eye");
                // Drawn again for the region alone, where the fits' cull keeps its map: replayed, its casters chosen
                // from the eye that map's were, terrain's too (no terrain hold then or now).
                assert_eq!(plan.replayed, fresh, "replayed");
                let eye = quiet.views[0].camera.position;
                assert_eq!(plan.replay_eye(0), Some(eye));
                assert_eq!(plan.terrain_replay_eye(0), Some(eye));
            } else {
                assert_eq!(plan.replayed, 0);
            }
        }
    }

    /// M6 S1g: a frame that replays the fresh maps and is lost leaves them holding what they held, the fits' kept maps
    /// within the region they were culled to before, while their fits stand: the next frame replays them again, from
    /// the eye their casters were chosen from, rather than fitting and drawing them from its own eye. A lost frame
    /// where nothing was replayed draws them again as before.
    #[test]
    fn a_lost_frame_that_replayed_is_replayed_again_from_the_same_eye() {
        let view = ShadowSettings { caster_cull: super::super::CasterCulling::View, ..KEPT };
        let fresh = (1u8 << (KEPT.cascades - KEPT.cached_cascades)) - 1;
        let terrain = CasterCull { terrain: true, ..CasterCull::NONE };
        let behind = Vec3::new(0.0, 0.8, 9.0);
        let body = CharacterBody::capsule(behind - 0.55 * Vec3::Y, behind + 0.55 * Vec3::Y, 0.25);
        let (mut plan, mut slots) = (ShadowPlan::default(), near_and_far());
        let quiet = packet(Vec::new());
        for _ in 0..3 {
            update_culled(&mut plan, &view, &quiet, &mut slots, (MAX_CAPSULES, 0.0), terrain);
            slots.settle_drawn();
            slots.apply(&InstanceDeltas::default());
        }
        let eye = quiet.views[0].camera.position;
        // The reader comes behind the eye on a frame that is lost, which replays the fresh maps.
        let with = packet(vec![character(7, body)]);
        slots.apply(&InstanceDeltas { changed: vec![instance(7, 0, behind)], ..InstanceDeltas::default() });
        update_culled(&mut plan, &view, &with, &mut slots, (MAX_CAPSULES, 0.0), terrain);
        assert_eq!(plan.replayed, fresh, "replayed");
        let fits = plan.cached;
        plan.not_drawn();
        assert_eq!(plan.cached, fits, "the replayed maps' fits stand");
        slots.apply(&InstanceDeltas::default());
        // The next frame's region lies within the lost one's, yet the maps hold the earlier region's casters.
        update_culled(&mut plan, &view, &with, &mut slots, (MAX_CAPSULES, 0.0), terrain);
        assert_eq!((plan.drawn_mask() & fresh, plan.replayed), (fresh, fresh), "replayed again");
        assert_eq!(
            (plan.replay_eye(0), plan.terrain_replay_eye(0)),
            (Some(eye), Some(eye)),
            "from the same eye"
        );
        slots.settle_drawn();
        slots.apply(&InstanceDeltas::default());
        // Drawn, the next frame keeps them.
        update_culled(&mut plan, &view, &with, &mut slots, (MAX_CAPSULES, 0.0), terrain);
        assert_eq!(plan.drawn_mask() & fresh, 0, "kept");
    }

    /// M6 S1g: a fresh map culled to the receivers in view is judged by what its fit holds, so it goes stale wherever
    /// the fits' map would: a cube the region leaves out of cascade 0 moves, which leaves the fits' kept map stale,
    /// and the map culled to the view goes stale with it, though neither drew the cube there; drawn as the fits' cull
    /// draws it, not replayed. A frame where nothing changes keeps both.
    #[test]
    fn a_map_culled_to_the_view_goes_stale_wherever_the_fits_map_would() {
        let view = ShadowSettings { caster_cull: super::super::CasterCulling::View, ..KEPT };
        let fresh = (1u8 << (KEPT.cascades - KEPT.cached_cascades)) - 1;
        // A ring of cubes 3 m round the camera at (0, 1.5, 4), which looks down -z.
        let ring: Vec<MeshInstance> = (0..16)
            .map(|index| {
                let angle = index as f32 * std::f32::consts::TAU / 16.0;
                instance(index + 1, 0, Vec3::new(3.0 * angle.sin(), 0.0, 4.0 + 3.0 * angle.cos()))
            })
            .collect();
        let quiet = packet(Vec::new());
        let (mut probe, mut probe_slots) = (ShadowPlan::default(), slots(&ring));
        update(&mut probe, &view, &quiet, &mut probe_slots);
        let out = (probe.casters.iter())
            .position(|caster| caster.culled & 1 != 0 && caster.cascades & 1 == 0)
            .expect("a cube behind the eye culled out of cascade 0");
        let at = ring[out].transform.w_axis.truncate() + Vec3::new(0.01, 0.0, 0.0);
        let moved = instance(ring[out].id.0, 0, at);
        let mut masks = Vec::new();
        for settings in [KEPT, view] {
            let (mut plan, mut slots) = (ShadowPlan::default(), slots(&ring));
            let mut drawn = Vec::new();
            for frame in 0..5 {
                if frame == 3 {
                    slots.apply(&InstanceDeltas { changed: vec![moved], ..InstanceDeltas::default() });
                }
                update(&mut plan, &settings, &quiet, &mut slots);
                slots.settle_drawn();
                slots.apply(&InstanceDeltas::default());
                assert_eq!(plan.replayed, 0, "{:?}, frame {frame}: never replayed", settings.caster_cull);
                drawn.push(plan.drawn_mask() & fresh);
            }
            masks.push(drawn);
        }
        assert_eq!(masks[0], masks[1], "the same cascades drawn, frame by frame");
        assert_eq!(masks[0][2], 0, "kept while nothing changes");
        assert_ne!(masks[0][3] & 1, 0, "the cube moving leaves cascade 0 stale");
        assert_eq!(masks[0][4], 0, "kept again");
    }

    /// M6 S1g: grass's trail moving a casting plant draws the fresh cascades again, as the wind does, under both culls
    /// alike: the field's (`FieldCasters::trailed`) every fresh cascade, an entity's foliage rooted where it moves a
    /// plant (`CasterCull::trail`) the fresh cascades its fits hold it in; never a cached cascade for its motion, nor
    /// for a mesh that isn't foliage, only one its sphere, grown by the push's reach, comes into or leaves, as for any
    /// caster. So no frame the trail moves a plant replays a map culled to the view, whose receivers' region moves (a
    /// reader stepping across behind the eye): both culls draw it from that frame's eye, and a map they keep once it
    /// has let go holds what it left at rest.
    #[test]
    fn grass_trail_moving_a_plant_draws_the_fresh_cascades_again_in_both_culls() {
        let view = ShadowSettings { caster_cull: super::super::CasterCulling::View, ..KEPT };
        let fresh = (1u8 << (KEPT.cascades - KEPT.cached_cascades)) - 1;
        let placed = FieldCasters { placed: true, ..FieldCasters::NONE };
        let mut runs = Vec::new();
        for settings in [KEPT, view] {
            let (mut plan, mut slots) = (ShadowPlan::default(), near_and_far());
            let mut frames = Vec::new();
            for frame in 0..9 {
                let behind = Vec3::new(-1.0 + 0.3 * frame as f32, 0.8, 9.0);
                let body = CharacterBody::capsule(behind - 0.55 * Vec3::Y, behind + 0.55 * Vec3::Y, 0.25);
                slots.apply(&InstanceDeltas {
                    changed: vec![instance(7, 0, behind)],
                    ..InstanceDeltas::default()
                });
                // The trail moves a casting plant of the field on frames 3 to 5.
                let field = FieldCasters { trailed: (3..6).contains(&frame), ..placed };
                let cull = CasterCull { field, ..CasterCull::NONE };
                let packet = packet(vec![character(7, body)]);
                update_culled(&mut plan, &settings, &packet, &mut slots, (MAX_CAPSULES, 0.0), cull);
                slots.settle_drawn();
                frames.push((plan.drawn_mask() & fresh, plan.replayed, plan.drawn_mask() & !fresh));
            }
            runs.push(frames);
        }
        let (by_fit, to_view) = (&runs[0], &runs[1]);
        for frame in 1..9 {
            let trailed = (3..6).contains(&frame);
            assert_eq!(by_fit[frame].0, if trailed { fresh } else { 0 }, "frame {frame}: {by_fit:?}");
            assert_eq!(by_fit[frame].2, 0, "frame {frame}: no cached cascade drawn for it: {by_fit:?}");
            assert_eq!(to_view[frame].0, by_fit[frame].0 | to_view[frame].1, "frame {frame}: {to_view:?}");
            assert_eq!(
                to_view[frame].1,
                if trailed { 0 } else { fresh },
                "frame {frame}: replayed: {to_view:?}"
            );
            assert_eq!(to_view[frame].2, 0, "frame {frame}: {to_view:?}");
        }
        // An entity's foliage (mesh 4) by the camera and a cube (mesh 0) beside it.
        let (bush, cube) = (instance(1, 4, Vec3::ZERO), instance(2, 0, Vec3::new(3.0, 0.0, 0.0)));
        let on = |x: f32, z: f32| TrailArea::of(&[[x - 0.5, z - 0.5, x + 0.5, z + 0.5]]);
        let (on_bush, on_cube, beside) = (on(0.0, 0.0), on(3.0, 0.0), on(0.0, 1.0));
        for settings in [KEPT, view] {
            let (mut plan, mut slots) = (ShadowPlan::default(), slots(&[bush, cube]));
            let packet = packet(Vec::new());
            let mut frame = |trail: Option<&TrailArea>| {
                let cull = CasterCull { trail, ..CasterCull::NONE };
                update_culled(&mut plan, &settings, &packet, &mut slots, (MAX_CAPSULES, 0.0), cull);
                slots.settle_drawn();
                slots.apply(&InstanceDeltas::default());
                (plan.drawn_mask(), plan.casters[0].fitted())
            };
            assert_eq!(frame(None).0, 0b1111, "{:?}: the first frame draws all", settings.caster_cull);
            let (drawn, at_rest) = frame(None);
            assert_eq!(drawn, 0, "kept");
            // Its sphere grows by the push's reach (`grass_trail::trail_margin`), into a cascade it didn't reach.
            let (drawn, pushed) = frame(Some(&on_bush));
            let (holds, reached) = (pushed & fresh, pushed & !at_rest);
            assert_ne!(holds, 0);
            assert_eq!(pushed & at_rest, at_rest, "it only grows");
            assert_ne!(reached & !fresh, 0, "{:?}: the push reaches a cached cascade", settings.caster_cull);
            assert_eq!(
                drawn,
                holds | reached,
                "{:?}: the fresh cascades holding the bush, as in the wind, and those its push reached",
                settings.caster_cull
            );
            assert_eq!(frame(Some(&on_bush)).0, holds, "again while it moves it, and no cached cascade");
            assert_eq!(
                frame(Some(&on_cube)).0,
                reached,
                "{:?}: the cube is no plant, and the bush stands back out of what its push reached",
                settings.caster_cull
            );
            assert_eq!(frame(Some(&beside)).0, 0, "beside the bush's root");
            assert_eq!(frame(None).0, 0, "kept once it lets go");
        }
    }

    /// M6 W28c: the cascades the foliage field names for a chunk's change of level are drawn again, each once, a
    /// fresh one at once and a cached one on its turn, and no other; the frame counts them. Naming every one
    /// (`FieldSettings::cast_masks` off) draws them all again, as before.
    #[test]
    fn a_field_chunks_change_of_level_draws_again_only_the_cascades_it_names() {
        let packet = packet(Vec::new());
        let placed = FieldCasters { placed: true, ..FieldCasters::NONE };
        let run = |changed: u8| {
            let (mut plan, mut slots) = (ShadowPlan::default(), near_and_far());
            let mut frame = |field: FieldCasters| {
                let cull = CasterCull { field, ..CasterCull::NONE };
                update_culled(&mut plan, &KEPT, &packet, &mut slots, (MAX_CAPSULES, 0.0), cull);
                slots.settle_drawn();
                slots.apply(&InstanceDeltas::default());
                (plan.drawn_mask(), plan.stats.field_restaled, plan.stats.cached_redrawn)
            };
            assert_eq!(frame(placed).0, 0b1111, "the first frame draws all");
            assert_eq!(frame(placed), (0, 0, 0), "nothing changed: nothing drawn");
            let mut frames = vec![frame(FieldCasters { changed, ..placed })];
            frames.extend((0..4).map(|_| frame(placed)));
            frames
        };
        for (changed, restaled, redrawn) in [(0b0110, 2, 1), (0b0001, 1, 0), (0b1000, 1, 1), (u8::MAX, 4, 2)]
        {
            let frames = run(changed);
            let mut drawn = 0;
            for (at, (mask, _, _)) in frames.iter().enumerate() {
                assert_eq!(drawn & mask, 0, "{changed:#b}: each once ({frames:?}, frame {at})");
                drawn |= mask;
            }
            assert_eq!(drawn, changed & 0b1111, "{changed:#b}: the cascades named, and no other: {frames:?}");
            assert_eq!(frames[0].0 & 0b0011, changed & 0b0011, "{changed:#b}: the fresh ones at once");
            assert_eq!(frames[0].1, restaled, "{changed:#b}: counted on the frame named");
            assert!(frames[1..].iter().all(|frame| frame.1 == 0), "{frames:?}");
            assert_eq!(frames.iter().map(|frame| frame.2).sum::<u32>(), redrawn, "{changed:#b}: {frames:?}");
        }
    }

    /// A caster reaching the fresh cascades alone (M6 H5, a floater) that moves every frame counts as moving, yet
    /// is in no cached cascade and draws none again: past the first frame the cached ones stay as they were, where
    /// the same mover casting everywhere draws them again on their turns.
    #[test]
    fn a_mover_reaching_the_fresh_cascades_alone_never_draws_a_cached_one_again() {
        let packet = packet(Vec::new());
        let cached = |settings: &ShadowSettings| {
            ((1u8 << settings.cascades) - 1) & !((1u8 << (settings.cascades - settings.cached_cascades)) - 1)
        };
        let run = |reach: CasterReach| {
            // Big enough to fall in every cascade, as `everywhere`'s.
            let mut slots = everywhere();
            slots.apply(&InstanceDeltas {
                reaches: vec![(InstanceId(1), reach)],
                ..InstanceDeltas::default()
            });
            let mut plan = ShadowPlan::default();
            masks(&mut plan, &KEPT, &packet, &mut slots, 1);
            let (mut redrawn, mut cascades, mut moving) = (0, 0, 0);
            for frame in 1..=8 {
                let at = Vec3::new(0.0, 0.05 * frame as f32, 0.0);
                slots.apply(&InstanceDeltas {
                    changed: vec![instance(1, 1, at)],
                    ..InstanceDeltas::default()
                });
                slots.set_posed(0, Some(Sphere { center: at, radius: 500.0 }));
                update(&mut plan, &KEPT, &packet, &mut slots);
                slots.settle_drawn();
                redrawn += plan.stats.cached_redrawn;
                cascades |= plan.casters[0].cascades;
                moving += plan.stats.moving_casters;
            }
            (redrawn, cascades, moving)
        };
        let (redrawn, cascades, moving) = run(CasterReach::Fresh);
        assert_eq!(moving, 8, "it moves every frame");
        assert_eq!(cascades & cached(&KEPT), 0, "in no cached cascade: {cascades:#b}");
        assert!(cascades != 0, "it still casts into the fresh ones");
        assert_eq!(redrawn, 0, "no cached cascade drawn again");
        let (redrawn, cascades, _) = run(CasterReach::Every);
        assert!(cascades & cached(&KEPT) != 0 && redrawn > 0, "casting everywhere: {cascades:#b}, {redrawn}");
    }

    #[test]
    fn what_moves_by_itself_keeps_every_cascade_it_is_in_drawn_as_in_turns() {
        // A deformable instance reaching into every cascade changes its depth every frame without
        // the plan seeing it, so kept draws as in turns.
        let packet = packet(Vec::new());
        let (mut turns, mut kept) = (ShadowPlan::default(), ShadowPlan::default());
        let expected = masks(&mut turns, &SETTINGS, &packet, &mut everywhere(), 6);
        assert_eq!(masks(&mut kept, &KEPT, &packet, &mut everywhere(), 6), expected);
        assert_eq!(kept.stats.moving_casters, 1);
        assert_eq!(kept.stats.cached_redrawn, 1, "the cached cascade on its turn, its fit as it was");
    }

    #[test]
    fn foliage_in_the_wind_rests_in_a_kept_cascade_and_flutters_in_a_fresh_one() {
        // Its flutter is under the cached cascades' texels (the module docs): wind alone draws no
        // cached cascade again, and the fresh ones it is in every frame, as in turns.
        let mut slots = near_and_far();
        let mut plan = ShadowPlan::default();
        let mut frame = |plan: &mut ShadowPlan, wind| {
            update_capped(plan, &KEPT, &packet(Vec::new()), &mut slots, MAX_CAPSULES, wind);
            slots.settle_drawn();
            slots.apply(&InstanceDeltas::default());
            plan.drawn_mask()
        };
        assert_eq!(frame(&mut plan, 1.0), 0b1111);
        for _ in 0..3 {
            let fresh = plan.casters[0].cascades & 0b0011;
            assert_ne!(fresh, 0, "the near cube is in a fresh cascade");
            assert_eq!(frame(&mut plan, 1.0), fresh, "the fresh cascades it is in, alone");
            assert_eq!(plan.stats.moving_casters, 0);
        }
        let fresh = plan.casters[0].cascades & 0b0011;
        // A cube can leave the third cascade when its wind margin shrinks.
        // This is that cascade's turn, so its change of membership also earns a draw.
        let windy = [plan.casters[0].cascades, plan.casters[1].cascades];
        let calm = frame(&mut plan, 0.0);
        let left = (windy[0] & !plan.casters[0].cascades) | (windy[1] & !plan.casters[1].cascades);
        assert_eq!(left & !0b0100, 0);
        assert_eq!(calm, fresh | left, "the first calm pose");
        plan.not_drawn();
        assert_eq!(frame(&mut plan, 0.0), calm, "the dropped calm draw is retried");
        assert_eq!(frame(&mut plan, 0.0), 0, "calm settles again");
    }

    #[test]
    fn the_cascades_a_lost_frame_drew_are_drawn_again_kept_as_in_turns() {
        // The view moves a little each frame. A lost frame's maps hold what they held, not what it
        // would have drawn: kept or in turns, every cascade it drew is fitted and drawn again with
        // the next frame, at the same fits.
        let walk = |step: f32| {
            let mut packet = packet(Vec::new());
            let eye = Vec3::new(step, 1.5, 4.0);
            packet.views[0].camera =
                CameraData::look_at(eye, eye - Vec3::new(0.0, 0.5, 4.0), Vec3::Y, 0.75, 1.5, 0.05);
            packet
        };
        let mut plans = [
            (ShadowPlan::default(), SETTINGS, near_and_far()),
            (ShadowPlan::default(), KEPT, near_and_far()),
        ];
        for (plan, settings, slots) in &mut plans {
            masks(plan, settings, &walk(0.0), slots, 2);
            update(plan, settings, &walk(0.5), slots);
            assert_eq!(plan.drawn_mask() & 0b0011, 0b0011, "{:?}: the fresh two refit", settings.cache);
            plan.not_drawn();
            slots.apply(&InstanceDeltas::default());
        }
        let [(turns, _, turns_slots), (kept, _, kept_slots)] = &mut plans;
        let lost = kept.drawn_mask();
        update(turns, &SETTINGS, &walk(0.5), turns_slots);
        update(kept, &KEPT, &walk(0.5), kept_slots);
        assert_eq!(kept.drawn_mask() & lost, lost, "every cascade the lost frame drew is drawn again");
        for index in 0..4 {
            if lost & 1 << index != 0 {
                assert_eq!(
                    kept.cached[index], turns.cached[index],
                    "cascade {index}: the fit drawing in turns takes"
                );
            }
        }
    }

    #[test]
    fn a_new_draw_list_or_a_changed_texture_draws_kept_cascades_again() {
        let packet = packet(Vec::new());
        let mut slots = near_and_far();
        let mut plan = ShadowPlan::default();
        // Both cubes cast through an alpha-tested foliage pipeline: the far one through material 0,
        // the near one through material 1.
        let mut list = DrawList::default();
        let cutout = SurfaceVariant::foliage(crate::pipelines::Coverage::AlphaTest);
        for (slot, material) in [(1, 0), (0, 1)] {
            list.commands[0][cutout.index()].push(crate::scene::DrawCommand {
                indices: 0..3,
                first_vertex: 0,
                slot,
                draw_id: slot,
                material: crate::materials::MaterialHandle::from_raw(material),
                mesh: MeshHandle::from_raw(0),
                submesh: 0,
                levels: 1,
                outline: false,
                foliage: 0,
            });
        }
        plan.follow_list(0, &list);
        masks(&mut plan, &KEPT, &packet, &mut slots, 2);
        plan.follow_list(0, &list);
        assert_eq!(masks(&mut plan, &KEPT, &packet, &mut slots, 1), [0], "the same build");
        // A new build alone (meshes uploaded or moved) casts the same.
        let holding = plan.casters[0].cascades | plan.casters[1].cascades;
        plan.follow_list(1, &list);
        assert_eq!(masks(&mut plan, &KEPT, &packet, &mut slots, 2), [0, 0]);
        // The near cube leaves and another comes into its slot, the same size where it stood: the
        // cascades it is in are drawn again.
        let near = plan.casters[0].cascades;
        slots.apply(&InstanceDeltas { removed: vec![InstanceId(1)], ..InstanceDeltas::default() });
        let left = masks(&mut plan, &KEPT, &packet, &mut slots, 2).iter().fold(0, |all, mask| all | mask);
        assert_eq!(left, near, "drawn without it");
        slots.apply(&InstanceDeltas {
            changed: vec![instance(3, 0, Vec3::ZERO)],
            ..InstanceDeltas::default()
        });
        assert_eq!(slots.meshed(), [0], "into its slot");
        let came = masks(&mut plan, &KEPT, &packet, &mut slots, 2).iter().fold(0, |all, mask| all | mask);
        assert_eq!(came, near, "drawn with it");
        // A texture no caster reads as it casts changed (material 5's): none (M5 Z3a). Before, any
        // texture changed drew every cascade a cut-out caster was in.
        plan.texture_changed(5);
        assert_eq!(masks(&mut plan, &KEPT, &packet, &mut slots, 3), [0, 0, 0]);
        // Material 0's: the cascades the far cube is in, and no others.
        let far = plan.casters[1].cascades;
        assert_ne!(far, plan.casters[0].cascades, "the cubes are in cascades apart");
        plan.texture_changed(0);
        let drawn = masks(&mut plan, &KEPT, &packet, &mut slots, 3).iter().fold(0, |all, mask| all | mask);
        assert_eq!(drawn, far);
        assert_eq!(masks(&mut plan, &KEPT, &packet, &mut slots, 2), [0, 0]);
        // Marking and unmarking what a changed texture leaves stale allocates nothing once warm.
        plan.texture_changed(1);
        let ((), allocated) = sapphire_core::alloc::count_in_scope(|| {
            plan.mark_read_changed(2, true);
            assert_eq!(plan.read_changed, [true, false], "the near cube, through material 1");
            plan.mark_read_changed(2, false);
        });
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(allocated.allocations, 0, "{allocated:?}");
        }
        assert!(plan.read_changed.iter().all(|read| !read) && !plan.any_texture_changed);
        // A mesh or material replaced in place, or the shaders rebuilt: all of them.
        plan.forget_kept();
        assert_eq!(
            masks(&mut plan, &KEPT, &packet, &mut slots, 2).iter().fold(0, |all, mask| all | mask),
            holding
        );
    }

    const HELD: ShadowSettings = ShadowSettings { cache: CascadeCache::Held, ..SETTINGS };

    /// The fits `settings` gives `packet`'s view now, as drawing in turns takes them.
    fn view_fits(settings: &ShadowSettings, packet: &FramePacket) -> Vec<CascadeFit> {
        let camera = &packet.views[0].camera;
        let light = LightSpace::new(fit::quantize(-packet.sun.direction));
        let frustum = Frustum::of(camera);
        let cascades = settings.cascades as usize;
        let splits = fit::split_distances(frustum.near, settings.distance as f32, cascades);
        let mut from = frustum.near;
        splits[..cascades]
            .iter()
            .map(|&to| {
                let sphere = fit::slice_sphere(camera, &frustum, from, to);
                from = to;
                CascadeFit::new(light, sphere, settings.resolution)
            })
            .collect()
    }

    /// A view `x` meters along a walk across the light, looking down the street.
    fn walked(x: f32) -> FramePacket {
        let mut packet = packet(Vec::new());
        let eye = Vec3::new(x, 1.5, 4.0);
        packet.views[0].camera =
            CameraData::look_at(eye, eye + Vec3::new(0.3, -0.4, -4.0), Vec3::Y, 0.75, 1.5, 0.05);
        packet
    }

    #[test]
    fn a_held_cascade_keeps_its_fit_until_the_view_has_moved_a_64th_of_its_width() {
        // A walk of 30 m at 0.1 m a frame (6 m/s at 60 Hz): kept, a cached cascade takes the view's
        // fit on each of its turns; held, only once the view's has moved a 64th of its width, which
        // it never trails by more than that and the frames to its turn.
        let mut slots = near_and_far();
        let (mut kept, mut held) = (ShadowPlan::default(), ShadowPlan::default());
        let (mut kept_fits, mut held_fits) = ([0u32; 4], [0u32; 4]);
        let mut last = [None; 4];
        let step = 0.1;
        for frame in 0..300 {
            let packet = walked(step * frame as f32);
            update(&mut kept, &KEPT, &packet, &mut slots);
            update(&mut held, &HELD, &packet, &mut slots);
            let fits = view_fits(&HELD, &packet);
            for index in 2..4 {
                kept_fits[index] += u32::from(kept.drawn[index].is_some());
                let fit = held.cached[index].expect("fitted");
                held_fits[index] += u32::from(last[index] != Some(fit));
                last[index] = Some(fit);
                let behind = (fit.center.truncate() - fits[index].center.truncate()).abs().max_element();
                let most = HOLD_SHARE * 2.0 * fit.radius + 2.0 * step + fit.texel();
                assert!(behind <= most, "frame {frame}, cascade {index}: {behind} m behind, at most {most}");
            }
            slots.settle_drawn();
        }
        assert!(kept_fits[2..].iter().all(|&fits| fits >= 140), "kept: about every turn, {kept_fits:?}");
        for index in 2..4 {
            assert!(
                held_fits[index] * 3 < kept_fits[index],
                "cascade {index}: held {held_fits:?}, kept {kept_fits:?}"
            );
        }
        // The farthest cascade, about 85 m across here, takes a new fit every 2.7 m or so.
        assert!(held_fits[3] <= 30_u32.div_ceil(2) + 1, "{held_fits:?}");
    }

    #[test]
    fn a_held_cascade_takes_a_new_size_on_its_turn() {
        // The view stands still and widens its lens a little, so the far cascade grows while its
        // place barely moves: held, it takes the wider fit on its turn all the same, as in turns,
        // never keeping one too small for the view. (A step of the light forgets every fit.)
        let lens = |fov: f32| {
            let mut packet = packet(Vec::new());
            let eye = Vec3::new(0.0, 1.5, 4.0);
            packet.views[0].camera =
                CameraData::look_at(eye, eye - Vec3::new(0.0, 0.4, 4.0), Vec3::Y, fov, 1.5, 0.05);
            packet
        };
        let fov = (1..400)
            .map(|step| 0.75 + step as f32 * 0.0005)
            .find(|&fov| {
                let (a, b) = (view_fits(&HELD, &lens(0.75))[3], view_fits(&HELD, &lens(fov))[3]);
                b.radius > a.radius
                    && (a.center.truncate() - b.center.truncate()).abs().max_element() < HOLD_SHARE * a.radius
            })
            .expect("a lens where the far cascade grows in place");
        let mut slots = near_and_far();
        let mut plan = ShadowPlan::default();
        masks(&mut plan, &HELD, &lens(0.75), &mut slots, 4);
        assert_eq!(plan.cached[3], Some(view_fits(&HELD, &lens(0.75))[3]));
        masks(&mut plan, &HELD, &lens(fov), &mut slots, 2);
        assert_eq!(plan.cached[3], Some(view_fits(&HELD, &lens(fov))[3]), "the wider fit");
    }

    #[test]
    fn a_held_cascade_refits_when_the_view_drops_along_the_light() {
        // The sun overhead: a view that drops straight down moves its cascades along the light
        // alone, so a held fit's place never trails the view's, but its depth does. Held, a cached
        // cascade takes the view's fit on its turn once its depth range has left the held one by
        // the share its place may trail by: else its far plane stays above receivers the view sees,
        // which read past it, and casters below it are left out (M5 Z3a).
        let from = |height: f32| {
            let mut packet = packet(Vec::new());
            packet.sun.direction = Vec3::NEG_Y;
            let eye = Vec3::new(0.0, height, 4.0);
            packet.views[0].camera =
                CameraData::look_at(eye, eye + Vec3::new(0.0, -0.4, -4.0), Vec3::Y, 0.75, 1.5, 0.05);
            packet
        };
        let mut slots = near_and_far();
        let mut plan = ShadowPlan::default();
        masks(&mut plan, &HELD, &from(41.5), &mut slots, 4);
        let low = from(1.5);
        masks(&mut plan, &HELD, &low, &mut slots, 4);
        let fits = view_fits(&HELD, &low);
        for (index, fit) in fits.iter().enumerate() {
            let held = plan.cached[index].expect("fitted");
            assert_eq!(held.center.truncate(), fit.center.truncate(), "cascade {index}: in place");
            assert!(
                held.far <= fit.far && held.near >= fit.near,
                "cascade {index}: held from {} to {} m along the light, the view's from {} to {}",
                held.far,
                held.near,
                fit.far,
                fit.near
            );
        }
    }

    /// Whether `fit` holds light-space point `at` for a receiver, as `cascade_lookup` in `frame.wgsl`
    /// reads it: inside the square less its edge texels (3.5, `SHADOW_EDGE_TEXELS`), and not past
    /// its far plane. Returns how far past the square's reach it lies, in meters (0 inside).
    fn outside_by(fit: &CascadeFit, at: Vec3) -> f32 {
        let reach = fit.radius - 3.5 * fit.texel();
        let past = (at.truncate() - fit.center.truncate()).abs().max_element() - reach;
        if at.z < fit.far { f32::INFINITY } else { past.max(0.0) }
    }

    /// The receivers across `camera`'s view out to the shadow distance that its own fits cover and
    /// no cascade does with every cached one held `share` of its width behind, along one of eight
    /// directions: each one's distance from the camera and how far past the last cascade it lies.
    fn uncovered(settings: &ShadowSettings, camera: &CameraData, share: f32) -> Vec<(f32, f32)> {
        let mut packet = packet(Vec::new());
        packet.views[0].camera = *camera;
        let light = LightSpace::new(fit::quantize(-packet.sun.direction));
        let fits = view_fits(settings, &packet);
        let fresh = (settings.cascades - settings.cached_cascades) as usize;
        let (inverse, frustum, reach) =
            (camera.view.inverse(), Frustum::of(camera), settings.distance as f32);
        let mut found = Vec::new();
        for direction in 0..8 {
            // The largest offset along the direction whose larger component is `share` of the
            // width, in whole texels (as the fits snap).
            let angle = direction as f32 * std::f32::consts::FRAC_PI_4;
            let along = Vec2::new(angle.cos(), angle.sin());
            let along = along / along.abs().max_element();
            let held: Vec<CascadeFit> = (fits.iter().enumerate())
                .map(|(index, fit)| {
                    let offset = (along * share * 2.0 * fit.radius / fit.texel()).round() * fit.texel();
                    let center = if index < fresh { fit.center } else { fit.center + offset.extend(0.0) };
                    CascadeFit { center, ..*fit }
                })
                .collect();
            for (u, v) in (0..=40).flat_map(|u| (0..=40).map(move |v| (u, v))) {
                let ray = Vec3::new(
                    (u as f32 / 20.0 - 1.0) * frustum.tangents.x,
                    (v as f32 / 20.0 - 1.0) * frustum.tangents.y,
                    -1.0,
                );
                for step in 0..400 {
                    let depth = frustum.near + (reach - frustum.near) * (step as f32 / 399.0).powi(2);
                    let world = inverse.transform_point3(ray * depth);
                    let distance = world.distance(camera.position);
                    if distance >= reach {
                        break;
                    }
                    let at = light.point(world);
                    let covered = |fits: &[CascadeFit]| fits.iter().any(|fit| outside_by(fit, at) == 0.0);
                    if covered(&fits) && !covered(&held) {
                        found.push((distance, outside_by(held.last().expect("a cascade"), at)));
                    }
                }
            }
        }
        found
    }

    #[test]
    fn a_held_fit_leaves_no_receiver_its_view_fit_covers_bar_a_sliver_in_the_fade() {
        // Points across the view out to the shadow distance, in light space; a receiver takes the
        // first cascade that holds it. Every cached cascade held a 64th of its width behind the
        // view's fit (the most `Held` lets it trail on its turn), along eight directions: whatever
        // the view's fits cover, the held ones still do, bar at most a sliver of the last cascade
        // in the distance's fade. Eight times as far behind, they would not.
        let views = [
            CameraData::look_at(Vec3::new(0.0, 1.5, 4.0), Vec3::new(0.0, 1.0, 0.0), Vec3::Y, 0.75, 1.5, 0.05),
            CameraData::look_at(
                Vec3::new(0.0, 1.7, 0.0),
                Vec3::new(10.0, 1.4, 3.0),
                Vec3::Y,
                0.75,
                16.0 / 9.0,
                0.1,
            ),
            CameraData::look_at(
                Vec3::new(0.0, 12.0, 0.0),
                Vec3::new(5.0, 0.0, -8.0),
                Vec3::Y,
                0.9,
                16.0 / 9.0,
                0.1,
            ),
        ];
        let phone =
            ShadowSettings { cascades: 2, resolution: 1024, distance: 50, cached_cascades: 1, ..HELD };
        for (name, settings) in [("desktop-high", HELD), ("mobile", phone)] {
            let reach = settings.distance as f32;
            let found: Vec<(f32, f32)> =
                views.iter().flat_map(|camera| uncovered(&settings, camera, HOLD_SHARE)).collect();
            for &(distance, past) in &found {
                assert!(
                    distance >= 0.9 * reach && past.is_finite(),
                    "{name}: {distance} m off, {past} m past"
                );
            }
            let worst = found.iter().map(|&(_, past)| past).fold(0.0, f32::max);
            assert!(worst <= 0.005 * reach, "{name}: a sliver of {worst} m");
            eprintln!("{name}: {} receivers uncovered, a sliver of at most {worst:.2} m", found.len());
            let further: usize =
                views.iter().map(|camera| uncovered(&settings, camera, 8.0 * HOLD_SHARE).len()).sum();
            assert!(further > 0, "{name}: an eighth of the width behind leaves receivers uncovered");
        }
    }

    /// `count` instances in a row, each listed as a character with a body of its own.
    fn crowd(count: u64) -> (Vec<MeshInstance>, Vec<CharacterInstance>) {
        let instances: Vec<MeshInstance> =
            (0..count).map(|index| instance(index, 0, Vec3::new(index as f32, 0.0, -2.0))).collect();
        let characters = instances
            .iter()
            .map(|instance| {
                let base = instance.transform.transform_point3(Vec3::ZERO);
                character(instance.id.0, CharacterBody::capsule(base, base + Vec3::Y, 0.25))
            })
            .collect();
        (instances, characters)
    }

    #[test]
    fn characters_past_the_entries_are_environment() {
        // The character buffer stops at the prepass IDs' 16,383 entries: the instances past them
        // shade as the world does, so they cast as the world does (M1 review RS-005).
        let cap = ID_ENTRY_MASK as u64;
        for count in [cap, cap + 1, cap + 117] {
            let (instances, characters) = crowd(count);
            let mut slots = slots(&instances);
            let mut plan = ShadowPlan::default();
            update(&mut plan, &SETTINGS, &packet(characters), &mut slots);
            let listed = (0..count as u32).filter(|&slot| slots.character(slot) != 0).count();
            assert_eq!(listed as u64, count.min(cap), "{count}: the entries there are");
            for slot in 0..count as u32 {
                assert_eq!(plan.is_character(slot), slots.character(slot) != 0, "{count}: slot {slot}");
            }
            assert_eq!(plan.groups.len() as u64, count.min(cap), "{count}: a group per character");
        }
    }

    #[test]
    fn an_instance_listed_again_casts_only_the_body_its_entry_has() {
        // Listed twice in two states, the instance reads its second entry: its first body is no
        // one's, and casts nothing.
        let body = CharacterBody::capsule(Vec3::ZERO, Vec3::Y, 0.25);
        let moved = CharacterBody::capsule(Vec3::X, Vec3::X + Vec3::Y, 0.25);
        let twice = packet(vec![character(1, body), character(1, moved)]);
        let mut one = slots(&[instance(1, 0, Vec3::ZERO)]);
        let mut plan = ShadowPlan::default();
        update(&mut plan, &SETTINGS, &twice, &mut one);
        assert_eq!(plan.maps.len(), 1, "one character, one map");
        let mobile = ShadowSettings { character_shadow: false, ..SETTINGS };
        update(&mut plan, &mobile, &twice, &mut one);
        assert_eq!(plan.uniforms.counts[2], 1, "one capsule");
        assert_eq!(plan.uniforms.capsules[0].base, [1.0, 0.0, 0.0, 0.25], "the last body's");
        // At the last entry there is, the second listing finds no room: the instance keeps its
        // first entry, and casts with that body. A part listed later in the first listing's
        // state shares the entry, room or not.
        let cap = ID_ENTRY_MASK as u64;
        let (mut instances, mut characters) = crowd(cap - 1);
        instances.extend([instance(cap, 0, Vec3::ZERO), instance(cap + 1, 0, Vec3::Y)]);
        characters.extend([character(cap, body), character(cap, moved), character(cap + 1, body)]);
        let mut slots = slots(&instances);
        update(&mut plan, &mobile, &packet(characters), &mut slots);
        let [last, part] = [cap, cap + 1].map(|id| slots.slot(InstanceId(id)).expect("live"));
        assert_eq!([last, part].map(|slot| slots.character(slot)), [ID_ENTRY_MASK; 2], "the last entry");
        let SlotCharacter::Character(Some(group)) = plan.characters[last as usize] else {
            panic!("a character with a body: {:?}", plan.characters[last as usize]);
        };
        assert_eq!(plan.groups[group as usize].body, body, "the body of the entry it reads");
        assert_eq!(plan.characters[part as usize], SlotCharacter::Character(Some(group)), "one character");
        assert!(plan.groups.iter().all(|group| group.body != moved), "its second body is no one's");
    }

    #[test]
    fn more_bodies_than_a_frame_holds_plan_without_panicking() {
        // 70,000 distinct bodies, past the 2¹⁶ groups a 16-bit index held: the frame's
        // characters stop at the entries there are, and so do its groups.
        let (instances, characters) = crowd(70_000);
        let mut slots = slots(&instances);
        let mut plan = ShadowPlan::default();
        update(&mut plan, &SETTINGS, &packet(characters), &mut slots);
        assert_eq!(plan.groups.len(), ID_ENTRY_MASK as usize);
        assert_eq!(plan.maps.len(), MAX_CHARACTER_MAPS);
    }

    /// A frame of named characters standing with their bodies' centers at `centers` (world space),
    /// each a capsule 1.6 m tall, under a sun shining along `sun`, its instance a unit cube at the
    /// center; and the light space it plans in.
    fn party(centers: &[Vec3], sun: Vec3) -> (FramePacket, InstanceSlots, LightSpace) {
        let instances: Vec<MeshInstance> =
            centers.iter().enumerate().map(|(id, &at)| instance(id as u64, 0, at)).collect();
        let characters = centers
            .iter()
            .enumerate()
            .map(|(id, &at)| {
                let body = CharacterBody::capsule(at - 0.55 * Vec3::Y, at + 0.55 * Vec3::Y, 0.25);
                character(id as u64, body)
            })
            .collect();
        let mut packet = packet(characters);
        packet.sun.direction = sun;
        (packet, slots(&instances), LightSpace::new(fit::quantize(-sun)))
    }

    /// The weight receiver `receiver` gives each group's shadow this frame, by group, read by its map
    /// or its capsule: 0 for those it doesn't receive.
    fn weights(plan: &ShadowPlan, receiver: usize) -> Vec<f32> {
        (0..plan.groups.len())
            .map(|group| {
                let (map, capsule) = read_by(plan, receiver, group);
                map + capsule
            })
            .collect()
    }

    /// The weight receiver `receiver` gives group `group`'s shadow this frame read by its map, and
    /// read by its capsule (M6 P1: for a group drawing a map, the spare packed for it).
    fn read_by(plan: &ShadowPlan, receiver: usize, group: usize) -> (f32, f32) {
        let received = plan.received[receiver];
        let (map, capsule) = match plan.groups[group].cast {
            Cast::Map(map) => (Some(u32::from(map)), Some(tail(u32::from(map)))),
            Cast::Capsule(capsule) => (None, Some(u32::from(capsule) | RECEIVED_CAPSULE)),
            Cast::Nothing => (None, None),
        };
        let taken = |caster: Option<u32>| -> f32 {
            (0..MAX_OTHERS)
                .filter(|&slot| caster == Some(received.casters[slot]))
                .map(|slot| received.weights[slot])
                .sum()
        };
        (taken(map), taken(capsule))
    }

    /// The frame's received pairs as [`ShadowStats`] counts them: read from maps, and from capsules.
    fn pairs(plan: &ShadowPlan) -> (u32, u32) {
        (plan.stats.received_from_maps, plan.stats.received_from_capsules)
    }

    /// A point `along` meters toward the light from `from`, and `across` meters across it.
    fn toward(light: LightSpace, from: Vec3, along: f32, across: f32) -> Vec3 {
        from + light.z * along + light.x * across
    }

    #[test]
    fn a_party_under_a_low_sun_receives_each_others_shadows_and_never_its_own() {
        // A low sun from the side: three characters in a row along it, each shading the next.
        let sun = Vec3::new(-1.0, -0.35, 0.0);
        let light = LightSpace::new(fit::quantize(-sun));
        let first = Vec3::new(0.0, 0.8, -3.0);
        let centers = [first, toward(light, first, 1.2, 0.0), toward(light, first, 2.4, 0.0)];
        for (settings, maps) in [(SETTINGS, 3), (ShadowSettings { character_shadow: false, ..SETTINGS }, 0)] {
            let (packet, mut slots, _) = party(&centers, sun);
            let mut plan = ShadowPlan::default();
            update(&mut plan, &settings, &packet, &mut slots);
            assert_eq!(plan.maps.len(), maps);
            // Those toward the light shade a receiver whole, and so does the one just behind it,
            // whose sphere still reaches past the receiver's back; the last, toward the light,
            // takes nothing from the first, wholly behind it. None takes its own.
            let expected = [[0.0, 1.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 0.0]];
            for (receiver, expected) in expected.iter().enumerate() {
                assert_eq!(weights(&plan, receiver), expected, "{receiver} receives");
                let slot = plan.received[receiver].casters[0];
                assert_eq!(slot & RECEIVED_CAPSULE != 0, maps == 0, "tiles on desktop, capsules on phones");
            }
            assert_eq!(pairs(&plan), if maps > 0 { (5, 0) } else { (0, 5) });
        }
    }

    #[test]
    fn no_slots_and_ambient_characters_receive_nothing_and_ambient_ones_cast_capsules() {
        let sun = Vec3::new(-1.0, -0.35, 0.0);
        let light = LightSpace::new(fit::quantize(-sun));
        let first = Vec3::new(0.0, 0.8, -3.0);
        let centers = [first, toward(light, first, 1.2, 0.0)];
        let (packet, mut slots, _) = party(&centers, sun);
        let mut plan = ShadowPlan::default();
        update(&mut plan, &ShadowSettings { others: 0, ..SETTINGS }, &packet, &mut slots);
        assert!(plan.received.iter().all(|received| *received == GpuReceived::default()));
        assert_eq!(pairs(&plan), (0, 0));
        // The second is a crowd's: it draws no map and receives nothing; the first takes its capsule.
        let mut crowd = packet.clone();
        crowd.characters[1].body = crowd.characters[1].body.with_role(ShadowRole::Ambient);
        update(&mut plan, &SETTINGS, &crowd, &mut slots);
        assert_eq!(plan.maps.len(), 1, "the named one's alone");
        assert_eq!(plan.groups[1].cast, Cast::Capsule(0));
        assert_eq!(plan.received[1], GpuReceived::default(), "an ambient character receives none");
        assert_eq!(plan.received[0].casters[0], RECEIVED_CAPSULE, "its capsule");
        assert_eq!(plan.received[0].weights[0], 1.0);
    }

    #[test]
    fn a_caster_falls_on_a_receiver_only_where_its_shadow_can_reach_it() {
        let receiver = (Vec3::ZERO, 1.0);
        let at = |x: f32, z: f32| falls_on(receiver, (Vec3::new(x, 0.0, z), 1.0), 10.0);
        assert_eq!(at(0.0, 2.0), 1.0, "toward the light, over it");
        assert_eq!(at(2.0, 2.0), 0.0, "discs only touching in the light's view");
        assert_eq!(at(1.75, 2.0), 1.0, "overlapping by the band");
        assert!((0.0..1.0).contains(&at(1.9, 2.0)) && at(1.9, 2.0) > 0.0, "fading in between");
        assert_eq!(at(0.0, -2.0), 0.0, "wholly behind it");
        assert_eq!(at(0.0, -1.75), 1.0, "reaching past its back by the band");
        assert_eq!(at(0.0, 12.0), 0.0, "the receiver wholly past its reach");
        assert_eq!(at(0.0, 11.75), 1.0);
    }

    /// The pick never pops (M5 L12): walked in centimetre steps along every edge a caster can cross
    /// (into a receiver's slot past another, into the light's view of it, behind it), no caster's
    /// weight on a receiver moves by more than a smooth fade's step, and each crossing happens.
    #[test]
    fn a_receivers_casters_never_pop_as_they_move() {
        let sun = Vec3::new(-0.8, -0.5, 0.3);
        let light = LightSpace::new(fit::quantize(-sun));
        let receiver = Vec3::new(0.0, 0.8, -4.0);
        let one_slot = ShadowSettings { others: 1, ..SETTINGS };
        // How far a weight may move in a centimetre: the steepest of the fades, smoothstep's slope
        // of 1.5 over the narrower band, with room.
        let most = 1.5 / FALLS_ON_BAND * 0.01 * 1.2;
        let walk = |settings: &ShadowSettings, place: &dyn Fn(f32) -> Vec<Vec3>, steps: usize| {
            let mut plan = ShadowPlan::default();
            let mut before: Option<Vec<f32>> = None;
            let mut seen = Vec::new();
            for step in 0..=steps {
                let (packet, mut slots, _) = party(&place(step as f32 * 0.01), sun);
                update(&mut plan, settings, &packet, &mut slots);
                let now = weights(&plan, 0);
                if let Some(before) = &before {
                    for (caster, (was, is)) in before.iter().zip(&now).enumerate() {
                        assert!((was - is).abs() <= most, "step {step}: caster {caster} {was} to {is}");
                    }
                }
                seen.push(now.clone());
                before = Some(now);
            }
            seen
        };
        // Two casters toward the light and one slot: the far one walks in past the near one.
        let near = toward(light, receiver, 1.5, 0.0);
        let seen =
            walk(&one_slot, &|walked| vec![receiver, near, toward(light, receiver, 3.0 - walked, 0.1)], 250);
        let (first, last) = (&seen[0], &seen[seen.len() - 1]);
        assert!(first[1] == 1.0 && first[2] == 0.0, "the near one first: {first:?}");
        assert!(last[1] == 0.0 && last[2] == 1.0, "then the walker: {last:?}");
        // One caster crossing into the light's view of the receiver, then wholly behind it.
        let seen = walk(&SETTINGS, &|walked| vec![receiver, toward(light, receiver, 1.5, 2.5 - walked)], 150);
        assert!(seen[0][1] == 0.0 && seen[150][1] == 1.0, "{:?} to {:?}", seen[0], seen[150]);
        // (A body just where the receiver's would be one character with it: the walk starts 10 cm off.)
        let seen =
            walk(&SETTINGS, &|walked| vec![receiver, toward(light, receiver, -0.1 - walked, 0.0)], 300);
        assert!(seen[0][1] == 1.0 && seen[300][1] == 0.0, "{:?} to {:?}", seen[0], seen[300]);
    }

    /// A receiver with four casters in a row toward the light, each shading it whole, under a low sun:
    /// its centers, nearest the receiver first.
    fn a_row_of_five() -> (Vec<Vec3>, Vec3) {
        let sun = Vec3::new(-1.0, -0.35, 0.0);
        let light = LightSpace::new(fit::quantize(-sun));
        let first = Vec3::new(0.0, 0.8, -3.0);
        ((0..5).map(|place| toward(light, first, 1.2 * place as f32, 0.0)).collect(), sun)
    }

    /// M6 P1: of a receiver's four slots, the two nearest along the light read their casters' maps
    /// and the two past them their capsules, packed past the capsules that cast, where neither the
    /// world's loop nor the bins reads them; the weights are the pick's own.
    #[test]
    fn a_receiver_reads_maps_up_to_its_cap_and_capsules_past_it() {
        let (centers, sun) = a_row_of_five();
        let (packet, mut slots, _) = party(&centers, sun);
        let mut plan = ShadowPlan::default();
        update(&mut plan, &ShadowSettings { received_maps: 2, ..SETTINGS }, &packet, &mut slots);
        assert_eq!(plan.maps.len(), 5, "a map each");
        let read: Vec<_> = (0..5).map(|group| read_by(&plan, 0, group)).collect();
        assert_eq!(read, [(0.0, 0.0), (1.0, 0.0), (1.0, 0.0), (0.0, 1.0), (0.0, 1.0)], "maps, then capsules");
        assert_eq!(plan.uniforms.counts[2], 0, "none of them casts onto the world");
        for group in [3, 4] {
            let Cast::Map(map) = plan.groups[group].cast else { panic!("{group} draws a map") };
            let caster = tail(u32::from(map));
            assert!(plan.received[0].casters.contains(&caster), "{group} by its tail capsule");
            assert!(caster & !RECEIVED_CAPSULE >= MAX_CAPSULES as u32, "past the casting capsules");
            let spare = plan.uniforms.capsules[MAX_CAPSULES + usize::from(map)];
            let body = packet.characters[group].body;
            assert_eq!(spare.base, body.base.extend(body.radius).to_array(), "{group}'s body");
            assert_eq!(spare.top, body.top.extend(0.0).to_array());
        }
        // Each receiver reads at most two maps, and the stats split the pairs as the slots do.
        let (mut maps, mut capsules) = (0, 0);
        for received in &plan.received {
            let taken: Vec<usize> = (0..MAX_OTHERS).filter(|&slot| received.weights[slot] > 0.0).collect();
            let from_maps =
                taken.iter().filter(|&&slot| received.casters[slot] & RECEIVED_CAPSULE == 0).count();
            assert!(from_maps <= 2, "{received:?}");
            maps += from_maps as u32;
            capsules += (taken.len() - from_maps) as u32;
        }
        assert_eq!(pairs(&plan), (maps, capsules));
        assert!(capsules > 0);
        // None: every caster read by its capsule, as the phones' tiers say, having no maps anyway.
        update(&mut plan, &ShadowSettings { received_maps: 0, ..SETTINGS }, &packet, &mut slots);
        let read: Vec<_> = (0..5).map(|group| read_by(&plan, 0, group)).collect();
        assert_eq!(read, [(0.0, 0.0), (0.0, 1.0), (0.0, 1.0), (0.0, 1.0), (0.0, 1.0)]);
        assert_eq!(pairs(&plan).0, 0);
    }

    /// M6 P1's arm: with the cap at the slots (`--received-maps 4` on Desktop-High), the pick is
    /// before P1's: every caster that draws a map read by it, at the pick's weights, and no capsule
    /// packed past those that cast, so the uniforms are as they were.
    #[test]
    fn a_cap_at_the_slots_reads_every_map_as_before_the_cap() {
        let (centers, sun) = a_row_of_five();
        let (packet, mut slots, _) = party(&centers, sun);
        let mut capped = ShadowPlan::default();
        update(&mut capped, &ShadowSettings { received_maps: 2, ..SETTINGS }, &packet, &mut slots);
        // Past the slots reads as at them (the table's validation refuses it).
        for received_maps in [4, 5] {
            let mut plan = ShadowPlan::default();
            update(&mut plan, &ShadowSettings { received_maps, ..SETTINGS }, &packet, &mut slots);
            assert!(plan.uniforms.capsules.iter().all(|capsule| *capsule == GpuCapsule::default()));
            for (receiver, received) in plan.received.iter().enumerate() {
                assert!(
                    received.casters.iter().all(|caster| caster & RECEIVED_CAPSULE == 0),
                    "{receiver}: maps"
                );
                // The same casters at the same weights, each read by its map where the cap reads its capsule.
                assert_eq!(weights(&plan, receiver), weights(&capped, receiver), "{receiver}");
            }
            let (maps, capsules) = pairs(&capped);
            assert_eq!(pairs(&plan), (maps + capsules, 0));
        }
        let refused = ShadowSettings { received_maps: 5, ..SETTINGS }.validate();
        assert_eq!(refused, Err(("shadows.received_maps", "must be within 0..=4")));
        // A table without it reads every slot a map, as before.
        assert_eq!(ShadowSettings::default_received_maps(), MAX_OTHERS as u32);
    }

    /// M6 P1: a caster crossing from a map slot to a capsule slot never pops. With one map read, a
    /// caster walking toward the light past another trades forms with it: each one's weight, by map
    /// and capsule together, moves by no more than a smooth fade's step, and the two trade at 0.
    #[test]
    fn a_caster_crossing_the_cap_trades_its_map_for_its_capsule_without_popping() {
        let sun = Vec3::new(-0.8, -0.5, 0.3);
        let light = LightSpace::new(fit::quantize(-sun));
        let receiver = Vec3::new(0.0, 0.8, -4.0);
        let near = toward(light, receiver, 1.5, 0.0);
        let settings = ShadowSettings { received_maps: 1, ..SETTINGS };
        // As the pick's own walk allows: smoothstep's slope of 1.5 over the narrower band, with room.
        let most = 1.5 / FALLS_ON_BAND * 0.01 * 1.2;
        let mut plan = ShadowPlan::default();
        let mut before: Option<Vec<f32>> = None;
        let (mut forms, mut least) = (Vec::new(), f32::MAX);
        for step in 0..=250 {
            let walker = toward(light, receiver, 3.0 - step as f32 * 0.01, 0.1);
            let (packet, mut slots, _) = party(&[receiver, near, walker], sun);
            update(&mut plan, &settings, &packet, &mut slots);
            let now = weights(&plan, 0);
            if let Some(before) = &before {
                for (caster, (was, is)) in before.iter().zip(&now).enumerate() {
                    assert!((was - is).abs() <= most, "step {step}: caster {caster} {was} to {is}");
                }
            }
            least = least.min(now[1]).min(now[2]);
            forms.push([1, 2].map(|group| read_by(&plan, 0, group)));
            before = Some(now);
        }
        let (first, last) = (forms[0], forms[forms.len() - 1]);
        assert_eq!(first, [(1.0, 0.0), (0.0, 1.0)], "the near one by its map, the walker by its capsule");
        assert_eq!(last, [(0.0, 1.0), (1.0, 0.0)], "then the other way about");
        assert_eq!(least, 0.0, "they trade at weight 0");
    }

    /// M6 P1 at the capsules' limit (fixes after its review): where those that cast fill all 64, as in
    /// the district fight, a caster past the cap is still read by its capsule in the tail, at the
    /// weight it has with room, and the casting count moving changes no receiver's slots.
    #[test]
    fn with_the_capsules_full_a_caster_past_the_cap_is_read_by_its_tail_capsule() {
        let sun = Vec3::new(-1.0, -0.35, 0.0);
        let light = LightSpace::new(fit::quantize(-sun));
        let first = Vec3::new(0.0, 0.8, -3.0);
        let mut centers = vec![first, toward(light, first, 1.2, 0.0), toward(light, first, 2.4, 0.0)];
        // A crowd off to the side, wholly out of the party's light: each casts a capsule, filling them.
        centers.extend((0..MAX_CAPSULES).map(|place| Vec3::new(0.0, 0.8, -12.0 - place as f32)));
        let (mut packet, mut slots, _) = party(&centers, sun);
        for character in &mut packet.characters[3..] {
            character.body = character.body.with_role(ShadowRole::Ambient);
        }
        let mut plan = ShadowPlan::default();
        for (received_maps, read) in [(0, [(0.0, 1.0); 2]), (1, [(1.0, 0.0), (0.0, 1.0)])] {
            let capped = ShadowSettings { received_maps, ..SETTINGS };
            update(&mut plan, &capped, &packet, &mut slots);
            assert_eq!(plan.uniforms.counts[2] as usize, MAX_CAPSULES, "the crowd's capsules fill them");
            assert_eq!(weights(&plan, 0)[..3], [0.0, 1.0, 1.0], "{received_maps}: as with room");
            assert_eq!([1, 2].map(|group| read_by(&plan, 0, group)), read, "{received_maps}");
            let before = plan.received.clone();
            // One casting capsule fewer moves no receiver's slots.
            let mut fewer = packet.clone();
            fewer.characters.pop();
            update(&mut plan, &capped, &fewer, &mut slots);
            assert_eq!(plan.uniforms.counts[2] as usize, MAX_CAPSULES - 1);
            assert_eq!(plan.received[..3], before[..3], "{received_maps}");
        }
    }

    /// M6 P1, a fix after its review: on Desktop-High's shape (two maps of four slots), each caster fades
    /// against the cap's edge, never by its place among those drawing maps, so no weight pops as map
    /// casters pass each other near the edge, or as a caster crosses the slots' end with capsules
    /// between it and the cap. Each walk holds every weight, by map and capsule together, to a smooth
    /// fade's step, and the two at the edge trade forms at weight 0.
    #[test]
    fn casters_passing_each_other_at_the_caps_edge_never_pop() {
        let sun = Vec3::new(-1.0, -0.35, 0.0);
        let light = LightSpace::new(fit::quantize(-sun));
        let receiver = Vec3::new(0.0, 0.8, -3.0);
        let settings = ShadowSettings { received_maps: 2, ..SETTINGS };
        // Two fades multiplied: their slopes add, smoothstep's 1.5 over the narrowest band each.
        let most = 2.0 * 1.5 / FALLS_ON_BAND.min(TRADE_BAND) * 0.01 * 1.2;
        let at = |along: f32, across: f32| toward(light, receiver, along, across);
        let walk = |name: &str, place: &dyn Fn(f32) -> Vec<Vec3>, crowd: &[usize], steps: usize| {
            let mut plan = ShadowPlan::default();
            let mut before: Option<Vec<f32>> = None;
            let mut least = f32::MAX;
            for step in 0..=steps {
                let (mut packet, mut slots, _) = party(&place(step as f32 * 0.01), sun);
                for &group in crowd {
                    packet.characters[group].body =
                        packet.characters[group].body.with_role(ShadowRole::Ambient);
                }
                update(&mut plan, &settings, &packet, &mut slots);
                let now = weights(&plan, 0);
                if let Some(before) = &before {
                    for (caster, (was, is)) in before.iter().zip(&now).enumerate() {
                        assert!(
                            (was - is).abs() <= most,
                            "{name}, step {step}: caster {caster} {was} to {is}"
                        );
                    }
                }
                least = least.min(now.iter().skip(1).copied().fold(f32::MAX, f32::min));
                before = Some(now);
            }
            least
        };
        // (a) The first and second map casters swap: A walks back past B, C past the cap.
        walk("a", &|walked| vec![receiver, at(1.8 + walked, 0.0), at(2.0, 0.05), at(2.2, -0.05)], &[], 40);
        // (b) The third and fourth swap: D walks in past C.
        let least = walk(
            "b",
            &|walked| vec![receiver, at(1.0, 0.0), at(2.0, 0.05), at(2.2, -0.05), at(2.5 - walked, 0.1)],
            &[],
            40,
        );
        assert!(least < 1.0, "the walk reaches the edge's band");
        // (c) Crowd capsules between the cap and the slots' end: map caster E walks into the slots.
        walk(
            "c",
            &|walked| {
                vec![
                    receiver,
                    at(1.0, 0.0),
                    at(2.0, 0.05),
                    at(2.1, -0.05),
                    at(2.2, 0.1),
                    at(2.6 - walked, -0.1),
                ]
            },
            &[3, 4],
            50,
        );
        // Two map casters level at the edge both read faint: they trade forms at weight 0.
        let least = walk(
            "level",
            &|walked| vec![receiver, at(1.0, 0.0), at(2.1 - walked, 0.05), at(2.0, -0.05)],
            &[],
            20,
        );
        assert!(least < 1e-3, "they trade at weight 0: {least}");
    }

    #[test]
    fn the_plan_classifies_and_groups_by_the_character_buffers_entries() {
        // The cross-check: a frame lists one character in two parts (one state), one instance
        // twice in two states, one character with no body, then one first listed before them
        // all, an instance that isn't drawn and lighting that isn't valid. Each instance casts
        // as the entry it reads makes it, and the groups come in entry order, which is the order
        // the packet first lists their bodies in.
        let at = |x: f32| CharacterBody::capsule(Vec3::new(x, 0.0, -2.0), Vec3::new(x, 1.0, -2.0), 0.25);
        let instances: Vec<MeshInstance> =
            (0..6).map(|id| instance(id, 0, Vec3::new(id as f32, 0.0, -2.0))).collect();
        let mut invalid = character(5, at(5.0));
        invalid.lighting.rim = f32::NAN;
        let characters = vec![
            character(3, at(3.0)),
            character(0, at(0.0)),
            character(1, at(0.0)),
            character(2, at(2.0)),
            character(2, at(7.0)),
            character(4, CharacterBody::default()),
            character(9, at(9.0)),
            invalid,
        ];
        let mut slots = slots(&instances);
        let mut plan = ShadowPlan::default();
        update(&mut plan, &SETTINGS, &packet(characters), &mut slots);
        let bodies: Vec<CharacterBody> = plan.groups.iter().map(|group| group.body).collect();
        assert_eq!(bodies, [at(3.0), at(0.0), at(7.0)]);
        assert_eq!((0..6).map(|slot| slots.character(slot)).collect::<Vec<_>>(), [2, 2, 4, 1, 5, 0]);
        use SlotCharacter::{Character, Environment};
        let expected = [Character(Some(1)), Character(Some(1)), Character(Some(2)), Character(Some(0))];
        assert_eq!(plan.characters[..4], expected);
        assert_eq!(plan.characters[4..6], [Character(None), Environment]);
        for slot in 0..6 {
            assert_eq!(plan.is_character(slot), slots.character(slot) != 0, "slot {slot}");
        }
        assert_eq!(plan.maps.len(), 3, "a map each");
    }

    fn overhead_spot() -> LocalLight {
        LocalLight {
            position: Vec3::new(0.0, 4.0, 0.0),
            color: Vec3::ONE,
            intensity: 2.0,
            range: 8.0,
            kind: LightKind::Spot {
                direction: Vec3::NEG_Y,
                inner_angle: 20f32.to_radians(),
                outer_angle: 40f32.to_radians(),
                shadow: true,
            },
        }
    }

    #[test]
    fn only_a_fully_faded_character_leaves_the_spot_tile() {
        let mut slots = slots(&[instance(1, 0, Vec3::ZERO)]);
        for body in [CharacterBody::default(), CharacterBody::capsule(Vec3::ZERO, Vec3::Y, 0.3)] {
            let mut plan = ShadowPlan::default();
            let mut packet = packet(vec![character(1, body)]);
            packet.lights.push(overhead_spot());
            for opacity in [1.0, 0.5, 0.0, 1.0] {
                packet.characters[0].opacity = opacity;
                plan.choose_spots(&SETTINGS, &packet);
                update(&mut plan, &SETTINGS, &packet, &mut slots);
                assert_eq!(plan.casters[0].spots != 0, opacity > 0.0);
                assert_eq!(plan.spots_drawn().count_ones(), 1, "refresh the tile on every change");
            }
        }
    }

    /// A far cell's swap holds in the spot tiles as in the cascades (M6 J7b): a tile takes a cell's proxy only
    /// when the cell is swapped, and its members only when it isn't; and what the swap leaves out no cascade
    /// counts as looked at.
    #[test]
    fn a_spot_tile_takes_a_cells_proxy_or_its_members_as_the_swap_says() {
        // A lamp over two members of a cell and its proxy, before the camera.
        let instances: Vec<MeshInstance> =
            (0..3).map(|id| instance(id, 0, Vec3::new(id as f32 - 1.0, 0.5, 0.0))).collect();
        let slots = slots(&instances);
        let mut packet = packet(Vec::new());
        packet.lights.push(overhead_spot());
        let meshes = meshes();
        let mut list = DrawList::default();
        for (slot, _) in slots.live() {
            list.commands[0][SurfaceVariant::OPAQUE.index()].push(crate::scene::DrawCommand {
                indices: 0..3,
                first_vertex: 0,
                slot,
                draw_id: slot,
                material: crate::materials::MaterialHandle::from_raw(0),
                mesh: MeshHandle::from_raw(0),
                submesh: 0,
                levels: 1,
                outline: false,
                foliage: 0,
            });
        }
        let mut slots = slots;
        let mut characters = CharacterList::default();
        characters.update(&packet, (&mut slots, &[], &crate::characters::anime_family), false, None);
        let plan_with = |swaps: &[bool]| {
            let culled = crate::view_cull::SlotCull::swapped(swaps);
            let mut plan = ShadowPlan::default();
            plan.choose_spots(&SETTINGS, &packet);
            let cull = CasterCull {
                culled: Culled::new(&culled),
                least_texels: 0.0,
                levels: LevelSettings::ON,
                pose: None,
                field: FieldCasters::NONE,
                terrain: false,
                terrain_hold: None,
                trail: None,
            };
            plan.update(
                &SETTINGS,
                &packet,
                &slots,
                &meshes,
                &|_, _| 0.0,
                &list,
                characters.table(),
                (4096, 2048),
                cull,
                MAX_CAPSULES,
            );
            plan
        };
        // Near: the members cast and the proxy doesn't; far: the proxy alone.
        for (swaps, casting) in
            [([false, false, true], [true, true, false]), ([true, true, false], [false, false, true])]
        {
            let plan = plan_with(&swaps);
            assert_eq!(plan.spots.len(), 1, "the lamp takes a tile");
            for (slot, (&swapped, &casts)) in swaps.iter().zip(&casting).enumerate() {
                let caster = plan.casters[slot];
                assert_eq!(caster.spots != 0, casts, "slot {slot}, {swaps:?}: the tile");
                assert_eq!(caster.cascades != 0, casts, "slot {slot}, {swaps:?}: the cascades");
                if swapped {
                    assert_eq!(caster.left_out(0), Some(Verdict::Swapped), "slot {slot}");
                }
            }
        }
    }

    /// Each cascade draws a caster at the level its own texel says (M5 D4): a quarter of a texel ×
    /// 2^bias of error, times the instance's stretch, with no memory; level 0 for what draws level 0
    /// alone, and in a mode that forces one, that one.
    #[test]
    fn each_cascade_draws_the_level_its_texel_says() {
        let instances: Vec<MeshInstance> =
            (0..40).map(|id| instance(id, 0, Vec3::new(0.0, 0.5, 2.0 - 3.0 * id as f32))).collect();
        let mut slots = slots(&instances);
        let packet = packet(Vec::new());
        let mut characters = CharacterList::default();
        characters.update(&packet, (&mut slots, &[], &crate::characters::anime_family), false, None);
        let mut list = DrawList::default();
        for (slot, _) in slots.live() {
            list.commands[0][SurfaceVariant::OPAQUE.index()].push(crate::scene::DrawCommand {
                indices: 0..3,
                first_vertex: 0,
                slot,
                draw_id: slot,
                material: crate::materials::MaterialHandle::from_raw(0),
                mesh: MeshHandle::from_raw(0),
                submesh: 0,
                levels: 0b11,
                outline: false,
                foliage: 0,
            });
        }
        // Slot 1 draws level 0 alone, as a character's part or foliage would.
        let mut culled = crate::view_cull::SlotCull::at_levels(&[0; 40]);
        culled[1] = crate::view_cull::SlotCull::whole();
        let plan_with = |meshes: &[MeshRecord], levels: LevelSettings| {
            let mut plan = ShadowPlan::default();
            let cull = CasterCull {
                culled: Culled::new(&culled),
                least_texels: 0.0,
                levels,
                pose: None,
                field: FieldCasters::NONE,
                terrain: false,
                terrain_hold: None,
                trail: None,
            };
            let table = characters.table();
            plan.update(
                &SETTINGS,
                &packet,
                &slots,
                meshes,
                &|_, _| 0.0,
                &list,
                table,
                (4096, 2048),
                cull,
                MAX_CAPSULES,
            );
            plan
        };
        let mut meshes = meshes();
        let fits = plan_with(&meshes, LevelSettings::ON).drawn;
        let texel = |index: usize| fits[index].expect("the first frame draws every cascade").texel();
        assert!(texel(0) < texel(1) && texel(1) < texel(3));
        // An error between cascade 0's quarter texel and cascade 1's.
        let error = 0.25 * (texel(0) * texel(1)).sqrt();
        meshes[0].lod_errors = vec![0.0, error];
        // Cascade 0 keeps level 0 and the others take level 1; a bias of −2 (a sixteenth of a
        // texel) keeps level 0 further out; forced off, level 0 everywhere.
        let biased = LevelSettings { bias: -2.0, ..LevelSettings::ON };
        let off = LevelSettings { mode: crate::LevelsMode::Off, bias: 0.0 };
        for (levels, expect) in [(LevelSettings::ON, Some([0, 1, 1, 1])), (biased, None), (off, Some([0; 4]))]
        {
            let plan = plan_with(&meshes, levels);
            let mut seen = [false; MAX_CASCADES];
            for (slot, caster) in plan.casters.iter().enumerate() {
                for (index, fit) in plan.drawn.iter().enumerate() {
                    let Some(fit) = fit else { continue };
                    if caster.cascades & (1 << index) == 0 {
                        assert_eq!(caster.levels[index], 0, "slot {slot}: not drawn into {index}");
                        continue;
                    }
                    let said = levels::cascade_level(&meshes[0].lod_errors, 1.0, fit.texel(), levels.bias);
                    let level = match (slot, expect) {
                        (1, _) => 0,
                        (_, Some(expect)) => expect[index],
                        (_, None) => said,
                    };
                    assert_eq!(caster.levels[index], level, "slot {slot}, cascade {index}, {levels:?}");
                    if slot != 1 && levels.mode == crate::LevelsMode::On {
                        assert_eq!(caster.levels[index], said, "slot {slot}, cascade {index}: its texel's");
                    }
                    seen[index] |= slot != 1;
                }
            }
            assert!(seen.iter().all(|&seen| seen), "a caster in every cascade: {seen:?}");
        }
        // A bias of −2 needs sixteen times cascade 0's texel to take level 1.
        let biased_level =
            |index: usize| levels::cascade_level(&meshes[0].lod_errors, 1.0, texel(index), -2.0);
        assert_eq!(biased_level(0), 0);
        assert_eq!(biased_level(3), u8::from(texel(3) >= 4.0 * (texel(0) * texel(1)).sqrt()));
    }

    /// M6 line 51: the shipped tiers' cascades, fitted by the plan as a frame fits them, take a field kind's canopy
    /// proxy where `FieldSettings::proxy_distance` says, a cascade whose slice of the view begins that far off or
    /// farther: the desktops' last cascade alone, so the ground near the eye never reads the hull's facets (W25's
    /// hard edge), and none of the phones'. At the game camera's 5 cm near plane (`sapphire_stage`'s
    /// `OrbitCamera`, `orbit::NEAR`), where the desktops' last slices begin at 31.7 and 27.0 m, and a cut-in's 2 cm
    /// (`cutin::NEAR`), 28.9 and 24.5 m. A tiers.ron change that moves a slice across the distance (a shorter
    /// shadow distance, another cascade) fails here.
    #[test]
    fn the_shipped_tiers_cast_canopy_proxies_into_the_desktops_last_cascade_alone() {
        let table = crate::quality::TierTable::shipped();
        for near in [0.05, 0.02] {
            let camera = CameraData::look_at(
                Vec3::new(0.0, 1.6, 4.0),
                Vec3::new(0.0, 1.4, 0.0),
                Vec3::Y,
                0.9,
                16.0 / 9.0,
                near,
            );
            let packet = FramePacket { views: vec![ViewData::new(camera)], ..packet(Vec::new()) };
            for id in crate::quality::TierId::ALL {
                let tier = table.get(id);
                let mut plan = ShadowPlan::default();
                update(&mut plan, &tier.shadows, &packet, &mut slots(&[]));
                let cascades = tier.shadows.cascades as usize;
                let starts = &plan.starts[..cascades];
                let distance = tier.foliage_field.proxy_distance;
                let cast = |start: f32| tier.foliage_field.proxies && start >= distance as f32;
                let proxied: Vec<bool> = starts.iter().map(|&start| cast(start)).collect();
                let desktop =
                    matches!(id, crate::quality::TierId::DesktopHigh | crate::quality::TierId::DesktopLow);
                let expected: Vec<bool> =
                    (0..cascades).map(|index| desktop && index + 1 == cascades).collect();
                assert_eq!(
                    proxied, expected,
                    "{id} at a {near} m near plane: its {cascades} cascades' slices begin at {starts:?} m \
                     (shadow distance {} m), and a kind casts its proxy from {distance} m (proxies {})",
                    tier.shadows.distance, tier.foliage_field.proxies,
                );
            }
        }
    }

    /// Held, a held cascade's refit split over two frames (M6 S1b).
    const SPLIT: ShadowSettings = ShadowSettings { refit: CascadeRefit::Split, ..HELD };

    /// A street of static cubes along the walk's view, out into the far cascades.
    fn street() -> InstanceSlots {
        slots(&street_cubes())
    }

    /// [`street`]'s cubes.
    fn street_cubes() -> Vec<MeshInstance> {
        (0..24)
            .map(|index| {
                instance(index, 0, Vec3::new((index % 3) as f32 * 4.0, 0.0, -6.0 - 4.0 * index as f32))
            })
            .collect()
    }

    /// One frame of a walk, as the renderer plans it: its packet, its slots settled after and the next
    /// frame's empty deltas applied.
    fn walk_frame(plan: &mut ShadowPlan, settings: &ShadowSettings, x: f32, slots: &mut InstanceSlots) {
        update(plan, settings, &walked(x), slots);
        slots.settle_drawn();
        slots.apply(&InstanceDeltas::default());
    }

    /// Bit `i`: cascade `i` casts the instance in `slot` this frame, its share of a refit's half alone.
    fn casting(plan: &ShadowPlan, slot: usize) -> u8 {
        plan.casters[slot].cascades & plan.drawn_mask()
    }

    const BALANCED: ShadowSettings = ShadowSettings { refit: CascadeRefit::Balanced, ..HELD };

    #[test]
    fn balanced_the_instances_split_as_they_do_split() {
        // The street's cubes all sway (a wind margin on every static mesh), with no field or terrain casting: balanced
        // (M6 S1f) refits on the frames split does and splits the instances between its halves as split does, cube
        // for cube; it splits only the field's and terrain's casters otherwise, and foliage in a held cascade sways
        // under its texels (the module docs), so the instances that sway may draw in either half.
        let [mut split, mut balanced] =
            [SPLIT, BALANCED].map(|settings| (settings, ShadowPlan::default(), street()));
        let mut halves = 0;
        for frame in 0..300 {
            for (settings, plan, slots) in [&mut split, &mut balanced] {
                update_capped(plan, settings, &walked(0.1 * frame as f32), slots, MAX_CAPSULES, 0.5);
                slots.settle_drawn();
                slots.apply(&InstanceDeltas::default());
            }
            let ((_, split, slots), (_, balanced, _)) = (&split, &balanced);
            assert!(
                balanced.windy.iter().take(slots.len()).all(|&windy| windy),
                "frame {frame}: every cube sways"
            );
            assert_eq!(split.refits, balanced.refits, "frame {frame}");
            halves += split.refits.iter().flatten().count();
            for slot in 0..slots.len() {
                assert_eq!(casting(split, slot), casting(balanced, slot), "frame {frame}, slot {slot}");
            }
        }
        assert!(halves > 20, "{halves} halves drawn");
    }

    /// M6 S1g's line review (L2): Desktop-High's shipped pair, balanced refits (S1f) with the fresh cascades culled to
    /// the receivers in view, down the swaying street with a row of cubes behind the walk: the held cascade refits on
    /// the frames, in the halves and with the casters the fits' cull gives it; the region leaves casters out of the
    /// fresh cascades alone.
    #[test]
    fn a_balanced_refit_culled_to_the_view_holds_what_the_fits_cull_holds() {
        let view = ShadowSettings { caster_cull: super::super::CasterCulling::View, ..BALANCED };
        let fresh = (1u8 << (BALANCED.cascades - BALANCED.cached_cascades)) - 1;
        // The street's cubes, then one every 2 m along the walk, 2.5 m behind the eye.
        let walk = || {
            let behind =
                (0..16).map(|index| instance(100 + index, 0, Vec3::new(2.0 * index as f32, 0.0, 6.5)));
            slots(&street_cubes().into_iter().chain(behind).collect::<Vec<_>>())
        };
        let [mut by_fit, mut to_view] =
            [BALANCED, view].map(|settings| (settings, ShadowPlan::default(), walk()));
        let (mut halves, mut left_out) = (0, 0);
        for frame in 0..300 {
            for (settings, plan, slots) in [&mut by_fit, &mut to_view] {
                update_capped(plan, settings, &walked(0.1 * frame as f32), slots, MAX_CAPSULES, 0.5);
                slots.settle_drawn();
                slots.apply(&InstanceDeltas::default());
            }
            let ((_, by_fit, slots), (_, to_view, _)) = (&by_fit, &to_view);
            assert_eq!(by_fit.refits, to_view.refits, "frame {frame}");
            halves += to_view.refits.iter().flatten().count();
            for slot in 0..slots.len() {
                let (fit, view) = (&by_fit.casters[slot], &to_view.casters[slot]);
                assert_eq!(fit.cascades & !fresh, view.cascades & !fresh, "frame {frame}, slot {slot}: held");
                assert_eq!(view.culled & !fresh, 0, "frame {frame}, slot {slot}: a held cascade culled");
                left_out += view.culled.count_ones();
            }
        }
        assert!(halves > 20, "{halves} halves drawn");
        assert!(left_out > 0, "the region left nothing out");
    }

    #[test]
    fn a_balanced_refit_stands_while_the_field_and_terrain_it_listed_do() {
        // The walk, balanced, with the field and terrain casting (M6 S1f): each first half's second follows on its
        // next turn, under the same serial, while what its first half listed stands; the field's turn moving, a
        // terrain tile edited or the eye moving past the margin between them draws the refit whole instead, and a
        // move inside the margin doesn't. Split takes no note of them.
        for case in ["still", "field", "edits", "far", "near", "split"] {
            let (mut plan, mut slots) = (ShadowPlan::default(), street());
            let settings = if case == "split" { SPLIT } else { BALANCED };
            let (mut firsts, mut seconds) = (0, 0);
            let mut serial = None;
            for frame in 0..300 {
                let x = 0.1 * frame as f32;
                let step = frame as u64;
                let hold = TerrainHold {
                    // The eye moves 0.2 m over a refit's two frames: inside a 1 m margin, past a 0.15 m one.
                    eye: Vec2::new(x, 0.0),
                    margin: if case == "far" { 0.15 } else { 1.0 },
                    edits: if case == "edits" { step } else { 0 },
                };
                let field = FieldCasters {
                    placed: true,
                    turn: if matches!(case, "field" | "split") { step } else { 0 },
                    ..FieldCasters::NONE
                };
                let cull = CasterCull { field, terrain: true, terrain_hold: Some(hold), ..CasterCull::NONE };
                update_culled(&mut plan, &settings, &walked(x), &mut slots, (MAX_CAPSULES, 0.0), cull);
                slots.settle_drawn();
                slots.apply(&InstanceDeltas::default());
                let halves = plan.balanced_halves();
                if settings == SPLIT {
                    assert_eq!(halves, BalancedHalves::default(), "{case}: split balances nothing");
                }
                if let Some(index) = (0..4).find(|&index| plan.refits[index] == Some(RefitHalf::Second)) {
                    seconds += 1;
                    if settings == BALANCED {
                        assert_eq!(halves.second.map(|(at, _)| at), Some(index), "{case}, frame {frame}");
                        assert_eq!(halves.second.map(|(_, serial)| serial), serial, "{case}, frame {frame}");
                    }
                }
                if let Some(index) = (0..4).find(|&index| plan.refits[index] == Some(RefitHalf::First)) {
                    firsts += 1;
                    if settings == BALANCED {
                        let (at, fit, number) = halves.first.expect("a balanced first half");
                        assert_eq!((at, Some(fit)), (index, plan.drawn[index]), "{case}, frame {frame}");
                        assert!(
                            serial.is_none_or(|last| number > last),
                            "{case}, frame {frame}: a new serial"
                        );
                        serial = Some(number);
                    }
                }
            }
            assert!(firsts > 10, "{case}: {firsts} refits split");
            if matches!(case, "still" | "near" | "split") {
                assert!(firsts - seconds <= 1, "{case}: {firsts} first halves, {seconds} second");
            } else {
                assert_eq!(seconds, 0, "{case}: each drawn whole on its second turn");
            }
        }
    }

    #[test]
    fn a_held_cascades_refit_spans_two_frames_and_receivers_read_the_old_fit_until_the_swap() {
        // The walk of `a_held_cascade_keeps_its_fit_until_the_view_has_moved_a_64th_of_its_width`, split: each
        // held refit draws its first half into the refit map with receivers on the old fit, and its next turn its
        // second, receivers taking the new fit with it, the old fit and map read till then; one refit at a time. A
        // held fit then trails the view by a turn more than whole, two where its turn waited for another's.
        let (mut slots, mut whole_slots) = (street(), street());
        let (mut plan, mut whole) = (ShadowPlan::default(), ShadowPlan::default());
        let step = 0.1;
        let (mut firsts, mut seconds) = (0, 0);
        let mut pending: Option<(usize, CascadeFit, usize)> = None;
        let mut before = [GpuCascade::default(); MAX_CASCADES];
        for frame in 0..300 {
            let x = step * frame as f32;
            walk_frame(&mut plan, &SPLIT, x, &mut slots);
            walk_frame(&mut whole, &HELD, x, &mut whole_slots);
            assert!(whole.refits.iter().all(Option::is_none), "drawn whole, no halves");
            let halves_now = plan.refits.iter().flatten().count();
            assert!(halves_now <= 1, "frame {frame}: one half a frame, {:?}", plan.refits);
            if let Some((index, fit, since)) = pending.take() {
                if plan.refits[index] == Some(RefitHalf::Second) {
                    assert_eq!(since, 2, "frame {frame}: on its next turn");
                    assert_eq!(plan.drawn[index], Some(fit), "frame {frame}: under the first half's fit");
                    assert_eq!(plan.cached[index], Some(fit), "frame {frame}: receivers take it");
                    assert_eq!(plan.uniforms.cascades[index].area, area(&fit), "frame {frame}");
                    seconds += 1;
                } else {
                    assert!(since < 2, "frame {frame}: the second half follows on its next turn");
                    assert_eq!(plan.drawn[index], None, "frame {frame}: not its turn");
                    assert_ne!(plan.cached[index], Some(fit), "frame {frame}: receivers keep the old fit");
                    assert_eq!(plan.uniforms.cascades[index], before[index], "frame {frame}: as before");
                    assert_eq!(plan.refits.iter().flatten().count(), 0, "frame {frame}: one refit at a time");
                    pending = Some((index, fit, since + 1));
                }
            }
            for index in 0..4 {
                if plan.refits[index] == Some(RefitHalf::First) {
                    let fit = plan.drawn[index].expect("drawn");
                    assert_ne!(plan.cached[index], Some(fit), "frame {frame}: receivers keep the old fit");
                    assert_eq!(
                        plan.uniforms.cascades[index], before[index],
                        "frame {frame}: as last frame read it"
                    );
                    assert_eq!(
                        plan.kept_fit(index),
                        plan.cached[index],
                        "frame {frame}: the map holds the old"
                    );
                    assert!(index >= 2, "a held cascade alone");
                    assert_eq!(pending, None, "frame {frame}: one refit at a time");
                    pending = Some((index, fit, 1));
                    firsts += 1;
                }
                if frame > 0 {
                    let held = plan.cached[index].expect("fitted");
                    let fits = view_fits(&SPLIT, &walked(x));
                    let behind = (held.center.truncate() - fits[index].center.truncate()).abs().max_element();
                    let most = HOLD_SHARE * 2.0 * held.radius + 7.0 * step + held.texel();
                    assert!(
                        behind <= most,
                        "frame {frame}, cascade {index}: {behind} m behind, at most {most}"
                    );
                }
            }
            assert_eq!(plan.stats.refit_halves, plan.refits.iter().flatten().count() as u32, "frame {frame}");
            before = plan.uniforms.cascades;
        }
        assert!(firsts > 10, "{firsts} refits split");
        assert_eq!(plan.stats.refits_split, seconds);
        assert!(firsts - seconds <= 1, "{firsts} first halves, {seconds} second");
    }

    #[test]
    fn a_refits_two_halves_draw_each_caster_once_about_half_each() {
        // Every first half and its second: what each casts into the cascade apart, together what the new fit holds,
        // which a plan drawing it whole on the first half's frame draws where it drew the same fit; the first about
        // half of it.
        let (mut slots, mut whole_slots) = (street(), street());
        let (mut plan, mut whole) = (ShadowPlan::default(), ShadowPlan::default());
        let mut first: Option<(usize, Vec<bool>, Vec<bool>)> = None;
        let (mut checked, mut matched) = (0, 0);
        for frame in 0..300 {
            let x = 0.1 * frame as f32;
            walk_frame(&mut plan, &SPLIT, x, &mut slots);
            walk_frame(&mut whole, &HELD, x, &mut whole_slots);
            let drawn = plan.drawn_mask();
            let draws: u32 = plan.casters.iter().map(|caster| (caster.cascades & drawn).count_ones()).sum();
            let omitted: u32 = plan.split_out.iter().map(|bits| (bits & drawn).count_ones()).sum();
            assert_eq!(plan.stats.caster_draws, draws, "frame {frame}");
            assert_eq!(plan.stats.culled_draws + draws + omitted, slots.len() as u32 * drawn.count_ones());
            if let Some((index, drew, all)) = first.take() {
                if plan.refits[index].is_none() {
                    // Between its halves.
                    first = Some((index, drew, all));
                    continue;
                }
                let bit = 1 << index;
                assert_eq!(plan.refits[index], Some(RefitHalf::Second));
                let second: Vec<bool> =
                    (0..slots.len()).map(|slot| casting(&plan, slot) & bit != 0).collect();
                for slot in 0..slots.len() {
                    assert!(!(drew[slot] && second[slot]), "frame {frame}: slot {slot} drawn twice");
                    assert_eq!(drew[slot] || second[slot], all[slot], "frame {frame}: slot {slot}");
                }
                checked += 1;
            }
            let Some(index) = (0..4).find(|&index| plan.refits[index] == Some(RefitHalf::First)) else {
                continue;
            };
            let bit = 1 << index;
            let drew: Vec<bool> = (0..slots.len()).map(|slot| casting(&plan, slot) & bit != 0).collect();
            // What the new fit holds: as the whole plan casts it where that drew the same fit this frame (its turn
            // didn't wait for another's half), else the first half and what it left out.
            let all: Vec<bool> = if whole.drawn[index] == plan.drawn[index] {
                matched += 1;
                (0..slots.len()).map(|slot| whole.casters[slot].cascades & bit != 0).collect()
            } else {
                (0..slots.len()).map(|slot| drew[slot] || plan.split_out[slot] & bit != 0).collect()
            };
            let (half, whole_count) =
                (drew.iter().filter(|&&d| d).count(), all.iter().filter(|&&a| a).count());
            assert!(
                whole_count >= 2 && half * 2 >= whole_count && half * 2 <= whole_count + 1,
                "{half} of {whole_count}"
            );
            first = Some((index, drew, all));
        }
        assert!(checked > 10, "{checked} refits checked");
        assert!(matched > 5, "{matched} against the whole plan's");
    }

    #[test]
    fn a_refits_halves_take_the_same_casters_whatever_slots_and_mesh_handles_they_took() {
        // The street of three meshes, built twice: once in order, once with its instances added the other way round
        // (other slots) and its two last meshes' handles swapped, as streaming that lands in another order gives
        // them. Each frame's halves take the same casters, by where they stand.
        let street = |swapped: bool| {
            let mut cubes: Vec<MeshInstance> = (0..24u64)
                .map(|index| {
                    let meshes = if swapped { [0, 3, 2] } else { [0, 2, 3] };
                    let at = Vec3::new((index % 3) as f32 * 4.0, 0.0, -6.0 - 4.0 * index as f32);
                    instance(index, meshes[index as usize % 3], at)
                })
                .collect();
            if swapped {
                cubes.reverse();
            }
            slots(&cubes)
        };
        let (mut slots, mut other_slots) = (street(false), street(true));
        let (mut plan, mut other) = (ShadowPlan::default(), ShadowPlan::default());
        // Per cascade, where the instances it casts this frame stand.
        let cast = |plan: &ShadowPlan, slots: &InstanceSlots| -> Vec<Vec<[i32; 3]>> {
            (0..MAX_CASCADES)
                .map(|index| {
                    let mut places: Vec<[i32; 3]> = slots
                        .live()
                        .filter(|&(slot, _)| casting(plan, slot as usize) & (1 << index) != 0)
                        .map(|(slot, _)| {
                            let at = slots.transform(slot).expect("live").w_axis;
                            [at.x as i32, at.y as i32, at.z as i32]
                        })
                        .collect();
                    places.sort_unstable();
                    places
                })
                .collect()
        };
        let (mut firsts, mut seconds) = (0, 0);
        for frame in 0..300 {
            let x = 0.1 * frame as f32;
            walk_frame(&mut plan, &SPLIT, x, &mut slots);
            walk_frame(&mut other, &SPLIT, x, &mut other_slots);
            assert_eq!(plan.refits, other.refits, "frame {frame}");
            assert_eq!(cast(&plan, &slots), cast(&other, &other_slots), "frame {frame}: {:?}", plan.refits);
            firsts += plan.refits.iter().filter(|&&half| half == Some(RefitHalf::First)).count();
            seconds += plan.refits.iter().filter(|&&half| half == Some(RefitHalf::Second)).count();
        }
        assert!(firsts > 10 && seconds > 10, "{firsts} first halves, {seconds} second");
    }

    #[test]
    fn a_change_in_a_refits_first_half_draws_its_second_whole() {
        // A first half's instance moved or left, between its halves or on its second's frame, or every kept map
        // forgotten before the second: its second turn draws the fit whole into its layer. A lost frame forgets the
        // refit with the cascades it drew, its first half among them, and keeps it when it drew none of it.
        // Something moving by itself in the new fit draws it whole at once.
        let first_frame = |plan: &mut ShadowPlan, slots: &mut InstanceSlots| {
            for frame in 0..300 {
                walk_frame(plan, &SPLIT, 0.1 * frame as f32, slots);
                if let Some(index) = (0..4).find(|&index| plan.refits[index] == Some(RefitHalf::First)) {
                    return (frame, index);
                }
            }
            panic!("no refit split");
        };
        let next =
            |plan: &mut ShadowPlan, slots: &mut InstanceSlots, frame: usize, deltas: InstanceDeltas| {
                slots.apply(&deltas);
                update(plan, &SPLIT, &walked(0.1 * (frame + 1) as f32), slots);
            };
        // As it was: nothing between, then the second half on its next turn.
        let (mut plan, mut slots) = (ShadowPlan::default(), street());
        let (frame, index) = first_frame(&mut plan, &mut slots);
        next(&mut plan, &mut slots, frame, InstanceDeltas::default());
        assert_eq!((plan.refits[index], plan.drawn[index]), (None, None), "between its halves");
        next(&mut plan, &mut slots, frame + 1, InstanceDeltas::default());
        assert_eq!(plan.refits[index], Some(RefitHalf::Second));
        // A first half's instance moved, or gone, between its halves or on its second's frame.
        for (gone, between) in [(false, true), (true, true), (false, false), (true, false)] {
            let (mut plan, mut slots) = (ShadowPlan::default(), street());
            let (frame, index) = first_frame(&mut plan, &mut slots);
            let slot = (0..slots.len())
                .find(|&slot| casting(&plan, slot) & (1 << index) != 0)
                .expect("a first half");
            let id = InstanceId(slot as u64);
            let deltas = if gone {
                InstanceDeltas { removed: vec![id], ..InstanceDeltas::default() }
            } else {
                let moved = instance(slot as u64, 0, Vec3::new(1.0, 0.0, -6.0 - 4.0 * slot as f32));
                InstanceDeltas { changed: vec![moved], ..InstanceDeltas::default() }
            };
            let (now, then) = if between {
                (deltas, InstanceDeltas::default())
            } else {
                (InstanceDeltas::default(), deltas)
            };
            next(&mut plan, &mut slots, frame, now);
            next(&mut plan, &mut slots, frame + 1, then);
            let case = format!("gone {gone}, between {between}");
            assert_eq!(plan.refits[index], None, "{case}: drawn whole");
            assert!(plan.drawn[index].is_some(), "{case}");
            assert_eq!(plan.cached[index], plan.drawn[index], "{case}: receivers take it");
            assert_eq!(plan.stats.refit_halves, 0, "{case}");
        }
        // Every kept map forgotten.
        let (mut plan, mut slots) = (ShadowPlan::default(), street());
        let (frame, index) = first_frame(&mut plan, &mut slots);
        plan.forget_kept();
        next(&mut plan, &mut slots, frame, InstanceDeltas::default());
        next(&mut plan, &mut slots, frame + 1, InstanceDeltas::default());
        assert_eq!((plan.refits[index], plan.drawn[index].is_some()), (None, true), "forgotten: whole");
        // A lost frame: the cascade drawn whole on the next.
        let (mut plan, mut slots) = (ShadowPlan::default(), street());
        let (frame, index) = first_frame(&mut plan, &mut slots);
        plan.not_drawn();
        next(&mut plan, &mut slots, frame, InstanceDeltas::default());
        assert_eq!((plan.refits[index], plan.drawn[index].is_some()), (None, true), "lost: whole");
        // A lost frame between the halves drew nothing of the refit: the second half still comes on its turn.
        let (mut plan, mut slots) = (ShadowPlan::default(), street());
        let (frame, index) = first_frame(&mut plan, &mut slots);
        next(&mut plan, &mut slots, frame, InstanceDeltas::default());
        plan.not_drawn();
        next(&mut plan, &mut slots, frame + 1, InstanceDeltas::default());
        assert_eq!(plan.refits[index], Some(RefitHalf::Second), "lost between: the second half");
        // Something moving by itself in the new fit: whole at once, on the first half's frame.
        let mut slots = street();
        let deformed = slots.len() as u32;
        slots.apply(&InstanceDeltas {
            changed: vec![instance(99, 1, Vec3::ZERO)],
            ..InstanceDeltas::default()
        });
        slots.set_posed(deformed, Some(Sphere { center: Vec3::ZERO, radius: 500.0 }));
        let mut plan = ShadowPlan::default();
        for frame in 0..300 {
            walk_frame(&mut plan, &SPLIT, 0.1 * frame as f32, &mut slots);
            assert!(plan.refits.iter().all(Option::is_none), "frame {frame}: {:?}", plan.refits);
        }
    }

    #[test]
    fn whole_refits_and_the_cache_short_of_held_never_split() {
        // `Whole` draws as before (the probe's before); a cache that doesn't hold never splits, whatever it says.
        for settings in [HELD, ShadowSettings { refit: CascadeRefit::Split, ..KEPT }] {
            let (mut plan, mut slots) = (ShadowPlan::default(), street());
            for frame in 0..300 {
                walk_frame(&mut plan, &settings, 0.1 * frame as f32, &mut slots);
                assert!(plan.refits.iter().all(Option::is_none), "{:?}, frame {frame}", settings.cache);
            }
            assert_eq!(plan.stats.refits_split, 0);
        }
        assert_eq!(SPLIT.refit_bytes(), 2048 * 2048 * 4);
        assert_eq!(HELD.refit_bytes(), 0);
    }
}
