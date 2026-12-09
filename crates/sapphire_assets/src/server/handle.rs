//! Handles to loaded assets: [`Handle`] (strong, ref-counted), [`WeakHandle`] (generational, `Copy`)
//! and [`UntypedHandle`] (strong, of any kind).

use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use sapphire_bytecode::{ArchivedScriptChunk, ScriptChunk};
use sapphire_colliders::{ArchivedColliderSet, ColliderSet};
use sapphire_dialogue::{ArchivedDialogue, Dialogue};
use sapphire_moves::{ArchivedEnemy, ArchivedMoveSet, ArchivedPlayable, Enemy, MoveSet, Playable};
use sapphire_navmesh::{ArchivedNavMesh, NavMesh};
use sapphire_serialize::cooked::access_unchecked;
use sapphire_timeline::{ArchivedTimeline, Timeline};
use sapphire_zone::{ArchivedEncounter, ArchivedZone, Encounter, Zone};

use crate::clip::{ArchivedClip, Clip};
use crate::cue::{ArchivedCue, Cue};
use crate::effect_sheet::{ArchivedEffectSheet, EffectSheet};
use crate::effects::{ArchivedEffects, Effects};
use crate::font::{ArchivedFont, ArchivedFontChains, Font, FontChains};
use crate::graph::v2::program::{ArchivedGraphProgram, GraphProgram};
use crate::material::{ArchivedMaterial, Material};
use crate::mesh::{ArchivedMesh, Mesh};
use crate::mix::{ArchivedMix, Mix};
use crate::motion::{ArchivedMotion, Motion};
use crate::probes::{ArchivedProbeGrid, ProbeGrid};
use crate::reflections::{ArchivedReflectionProbes, ReflectionProbes};
use crate::rig::{ArchivedCharacterRig, CharacterRig};
use crate::score::{ArchivedScore, Score};
use crate::skeleton::{ArchivedSkeleton, Skeleton};
use crate::sound::{ArchivedSound, Sound};
use crate::texture::Texture;
use crate::texture_level::{ArchivedTextureLevel, TextureLevel};
use crate::ui::{ArchivedUiDocument, UiDocument};
use crate::voice::{ArchivedVoiceLines, VoiceLines};
use crate::{AssetId, AssetKind};

slotmap::new_key_type! {
    /// An asset's slot in its server: an index and a generation. A slot's generation changes
    /// when its asset is unloaded, so a key to an unloaded asset never finds another.
    pub(crate) struct SlotKey;
}

/// A kind of asset handles can be typed with: [`Mesh`], [`TextureAsset`], [`Material`],
/// [`CharacterRig`], [`ProbeGrid`], [`Skeleton`], [`Clip`], [`ColliderSet`], [`Zone`], [`Timeline`], [`Sound`],
/// [`Cue`], [`MoveSet`], [`Font`], [`FontChains`], [`UiDocument`], [`Dialogue`].
pub trait Asset: sealed::Sealed + 'static {
    const KIND: AssetKind;
    /// How a loaded asset of this kind is read: in place, borrowing its bytes.
    type View<'a>;

    /// Reads `bytes` as this kind.
    ///
    /// # Safety
    ///
    /// `bytes` must have passed [`AssetKind::references`] for [`Self::KIND`] (which runs this
    /// kind's full check) and be unchanged since. The asset server keeps decoded bytes immutable
    /// behind an `Arc` from that check on.
    #[doc(hidden)]
    unsafe fn view(bytes: &[u8]) -> Self::View<'_>;
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for crate::mesh::Mesh {}
    impl Sealed for crate::material::Material {}
    impl Sealed for crate::rig::CharacterRig {}
    impl Sealed for crate::probes::ProbeGrid {}
    impl Sealed for crate::skeleton::Skeleton {}
    impl Sealed for crate::clip::Clip {}
    impl Sealed for sapphire_colliders::ColliderSet {}
    impl Sealed for sapphire_zone::Zone {}
    impl Sealed for sapphire_zone::Encounter {}
    impl Sealed for sapphire_navmesh::NavMesh {}
    impl Sealed for sapphire_timeline::Timeline {}
    impl Sealed for sapphire_bytecode::ScriptChunk {}
    impl Sealed for sapphire_dialogue::Dialogue {}
    impl Sealed for sapphire_moves::Enemy {}
    impl Sealed for sapphire_moves::Playable {}
    impl Sealed for crate::motion::Motion {}
    impl Sealed for sapphire_zone::Ambient {}
    impl Sealed for sapphire_zone::Foliage {}
    impl Sealed for sapphire_zone::ScatterSet {}
    impl Sealed for sapphire_zone::WaterMesh {}
    impl Sealed for crate::variant::Variant {}
    impl Sealed for sapphire_zone::TerrainTile {}
    impl Sealed for sapphire_zone::TerrainLayers {}
    impl Sealed for sapphire_zone::ShelterTile {}
    impl Sealed for sapphire_zone::Ambience {}
    impl Sealed for crate::ragdoll::CookedRagdoll {}
    impl Sealed for crate::sound::Sound {}
    impl Sealed for crate::cue::Cue {}
    impl Sealed for crate::score::Score {}
    impl Sealed for crate::voice::VoiceLines {}
    impl Sealed for crate::mix::Mix {}
    impl Sealed for crate::effects::Effects {}
    impl Sealed for crate::effect_sheet::EffectSheet {}
    impl Sealed for sapphire_moves::MoveSet {}
    impl Sealed for crate::graph::v2::GraphProgram {}
    impl Sealed for sapphire_strings::StringTable {}
    impl Sealed for crate::font::Font {}
    impl Sealed for crate::font::FontChains {}
    impl Sealed for crate::ui::UiDocument {}
    impl Sealed for super::TextureAsset {}
    impl Sealed for crate::texture_level::TextureLevel {}
    impl Sealed for crate::reflections::ReflectionProbes {}
}

impl Asset for CharacterRig {
    const KIND: AssetKind = AssetKind::Rig;
    type View<'a> = &'a ArchivedCharacterRig;

    unsafe fn view(bytes: &[u8]) -> &ArchivedCharacterRig {
        // SAFETY: as for meshes: `CharacterRig::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<CharacterRig>(bytes) }
            .expect("the envelope was checked when the rig was decoded")
    }
}

impl Asset for Skeleton {
    const KIND: AssetKind = AssetKind::Skeleton;
    type View<'a> = &'a ArchivedSkeleton;

    unsafe fn view(bytes: &[u8]) -> &ArchivedSkeleton {
        // SAFETY: as for meshes: `Skeleton::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<Skeleton>(bytes) }
            .expect("the envelope was checked when the skeleton was decoded")
    }
}

impl Asset for Clip {
    const KIND: AssetKind = AssetKind::Clip;
    type View<'a> = &'a ArchivedClip;

    unsafe fn view(bytes: &[u8]) -> &ArchivedClip {
        // SAFETY: as for meshes: `Clip::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<Clip>(bytes) }
            .expect("the envelope was checked when the clip was decoded")
    }
}

impl Asset for ProbeGrid {
    const KIND: AssetKind = AssetKind::ProbeGrid;
    type View<'a> = &'a ArchivedProbeGrid;

    unsafe fn view(bytes: &[u8]) -> &ArchivedProbeGrid {
        // SAFETY: as for meshes: `ProbeGrid::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<ProbeGrid>(bytes) }
            .expect("the envelope was checked when the probe grid was decoded")
    }
}

impl Asset for Zone {
    const KIND: AssetKind = AssetKind::Zone;
    type View<'a> = &'a ArchivedZone;

    unsafe fn view(bytes: &[u8]) -> &ArchivedZone {
        // SAFETY: as for meshes: `Zone::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<Zone>(bytes) }
            .expect("the envelope was checked when the zone was decoded")
    }
}

impl Asset for Encounter {
    const KIND: AssetKind = AssetKind::Encounter;
    type View<'a> = &'a ArchivedEncounter;

    unsafe fn view(bytes: &[u8]) -> &ArchivedEncounter {
        // SAFETY: as for meshes: `Encounter::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<Encounter>(bytes) }
            .expect("the envelope was checked when the encounter was decoded")
    }
}

impl Asset for NavMesh {
    const KIND: AssetKind = AssetKind::NavMesh;
    type View<'a> = &'a ArchivedNavMesh;

    unsafe fn view(bytes: &[u8]) -> &ArchivedNavMesh {
        // SAFETY: as for meshes: `NavMesh::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<NavMesh>(bytes) }
            .expect("the envelope was checked when the navmesh was decoded")
    }
}

impl Asset for Timeline {
    const KIND: AssetKind = AssetKind::Timeline;
    type View<'a> = &'a ArchivedTimeline;

    unsafe fn view(bytes: &[u8]) -> &ArchivedTimeline {
        // SAFETY: as for meshes: `Timeline::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<Timeline>(bytes) }
            .expect("the envelope was checked when the timeline was decoded")
    }
}

impl Asset for ScriptChunk {
    const KIND: AssetKind = AssetKind::Script;
    type View<'a> = &'a ArchivedScriptChunk;

    unsafe fn view(bytes: &[u8]) -> &ArchivedScriptChunk {
        // SAFETY: as for meshes: `ScriptChunk::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<ScriptChunk>(bytes) }
            .expect("the envelope was checked when the script was decoded")
    }
}

impl Asset for Dialogue {
    const KIND: AssetKind = AssetKind::Dialogue;
    type View<'a> = &'a ArchivedDialogue;

    unsafe fn view(bytes: &[u8]) -> &ArchivedDialogue {
        // SAFETY: as for meshes: `Dialogue::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<Dialogue>(bytes) }
            .expect("the envelope was checked when the dialogue was decoded")
    }
}

impl Asset for Enemy {
    const KIND: AssetKind = AssetKind::Enemy;
    type View<'a> = &'a ArchivedEnemy;

    unsafe fn view(bytes: &[u8]) -> &ArchivedEnemy {
        // SAFETY: as for meshes: `Enemy::from_cooked` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<Enemy>(bytes) }
            .expect("the envelope was checked when the enemy was decoded")
    }
}

impl Asset for Playable {
    const KIND: AssetKind = AssetKind::Playable;
    type View<'a> = &'a ArchivedPlayable;

    unsafe fn view(bytes: &[u8]) -> &ArchivedPlayable {
        // SAFETY: as for meshes: `Playable::from_cooked` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<Playable>(bytes) }
            .expect("the envelope was checked when the playable kind was decoded")
    }
}

impl Asset for sapphire_zone::Ambient {
    const KIND: AssetKind = AssetKind::Ambient;
    type View<'a> = &'a sapphire_zone::ArchivedAmbient;

    unsafe fn view(bytes: &[u8]) -> &sapphire_zone::ArchivedAmbient {
        // SAFETY: as for meshes: `Ambient::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<sapphire_zone::Ambient>(bytes) }
            .expect("the envelope was checked when the ambient characters were decoded")
    }
}

impl Asset for sapphire_zone::Foliage {
    const KIND: AssetKind = AssetKind::Foliage;
    type View<'a> = &'a sapphire_zone::ArchivedFoliage;

    unsafe fn view(bytes: &[u8]) -> &sapphire_zone::ArchivedFoliage {
        // SAFETY: as for meshes: `Foliage::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<sapphire_zone::Foliage>(bytes) }
            .expect("the envelope was checked when the foliage was decoded")
    }
}

impl Asset for sapphire_zone::ScatterSet {
    const KIND: AssetKind = AssetKind::Scatter;
    type View<'a> = &'a sapphire_zone::ArchivedScatterSet;

    unsafe fn view(bytes: &[u8]) -> &sapphire_zone::ArchivedScatterSet {
        // SAFETY: as for meshes: `ScatterSet::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<sapphire_zone::ScatterSet>(bytes) }
            .expect("the envelope was checked when the scatter set was decoded")
    }
}

impl Asset for sapphire_zone::WaterMesh {
    const KIND: AssetKind = AssetKind::WaterMesh;
    type View<'a> = &'a sapphire_zone::ArchivedWaterMesh;

    unsafe fn view(bytes: &[u8]) -> &sapphire_zone::ArchivedWaterMesh {
        // SAFETY: as for meshes: `WaterMesh::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<sapphire_zone::WaterMesh>(bytes) }
            .expect("the envelope was checked when the water mesh was decoded")
    }
}

impl Asset for sapphire_zone::TerrainTile {
    const KIND: AssetKind = AssetKind::TerrainTile;
    type View<'a> = &'a sapphire_zone::ArchivedTerrainTile;

    unsafe fn view(bytes: &[u8]) -> &sapphire_zone::ArchivedTerrainTile {
        // SAFETY: as for meshes: `TerrainTile::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<sapphire_zone::TerrainTile>(bytes) }
            .expect("the envelope was checked when the terrain tile was decoded")
    }
}

impl Asset for sapphire_zone::ShelterTile {
    const KIND: AssetKind = AssetKind::Shelter;
    type View<'a> = &'a sapphire_zone::ArchivedShelterTile;

    unsafe fn view(bytes: &[u8]) -> &sapphire_zone::ArchivedShelterTile {
        // SAFETY: as for meshes: `ShelterTile::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<sapphire_zone::ShelterTile>(bytes) }
            .expect("the envelope was checked when the shelter tile was decoded")
    }
}

impl Asset for sapphire_zone::Ambience {
    const KIND: AssetKind = AssetKind::Ambience;
    type View<'a> = &'a sapphire_zone::ArchivedAmbience;

    unsafe fn view(bytes: &[u8]) -> &sapphire_zone::ArchivedAmbience {
        // SAFETY: as for meshes: `Ambience::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<sapphire_zone::Ambience>(bytes) }
            .expect("the envelope was checked when the ambience was decoded")
    }
}

impl Asset for sapphire_zone::TerrainLayers {
    const KIND: AssetKind = AssetKind::TerrainLayers;
    type View<'a> = &'a sapphire_zone::ArchivedTerrainLayers;

    unsafe fn view(bytes: &[u8]) -> &sapphire_zone::ArchivedTerrainLayers {
        // SAFETY: as for meshes: `TerrainLayers::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<sapphire_zone::TerrainLayers>(bytes) }
            .expect("the envelope was checked when the terrain layers were decoded")
    }
}

impl Asset for crate::ragdoll::CookedRagdoll {
    const KIND: AssetKind = AssetKind::Ragdoll;
    type View<'a> = &'a crate::ragdoll::ArchivedCookedRagdoll;

    unsafe fn view(bytes: &[u8]) -> &crate::ragdoll::ArchivedCookedRagdoll {
        // SAFETY: as for meshes: `CookedRagdoll::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<crate::ragdoll::CookedRagdoll>(bytes) }
            .expect("the envelope was checked when the ragdoll profile was decoded")
    }
}

impl Asset for crate::variant::Variant {
    const KIND: AssetKind = AssetKind::Variant;
    type View<'a> = &'a crate::variant::ArchivedVariant;

    unsafe fn view(bytes: &[u8]) -> &crate::variant::ArchivedVariant {
        // SAFETY: as for meshes: `Variant::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<crate::variant::Variant>(bytes) }
            .expect("the envelope was checked when the variant was decoded")
    }
}

impl Asset for ColliderSet {
    const KIND: AssetKind = AssetKind::Colliders;
    type View<'a> = &'a ArchivedColliderSet;

    unsafe fn view(bytes: &[u8]) -> &ArchivedColliderSet {
        // SAFETY: as for meshes: `ColliderSet::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<ColliderSet>(bytes) }
            .expect("the envelope was checked when the collider set was decoded")
    }
}

impl Asset for Sound {
    const KIND: AssetKind = AssetKind::Sound;
    type View<'a> = &'a ArchivedSound;

    unsafe fn view(bytes: &[u8]) -> &ArchivedSound {
        // SAFETY: as for meshes: `Sound::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<Sound>(bytes) }
            .expect("the envelope was checked when the sound was decoded")
    }
}

impl Asset for Score {
    const KIND: AssetKind = AssetKind::Score;
    type View<'a> = &'a ArchivedScore;

    unsafe fn view(bytes: &[u8]) -> &ArchivedScore {
        // SAFETY: as for meshes: `Score::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<Score>(bytes) }
            .expect("the envelope was checked when the score was decoded")
    }
}

impl Asset for TextureLevel {
    const KIND: AssetKind = AssetKind::TextureLevel;
    type View<'a> = &'a ArchivedTextureLevel;

    unsafe fn view(bytes: &[u8]) -> &ArchivedTextureLevel {
        // SAFETY: as for meshes: `TextureLevel::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<TextureLevel>(bytes) }
            .expect("the envelope was checked when the texture level was decoded")
    }
}

impl Asset for ReflectionProbes {
    const KIND: AssetKind = AssetKind::ReflectionProbes;
    type View<'a> = &'a ArchivedReflectionProbes;

    unsafe fn view(bytes: &[u8]) -> &ArchivedReflectionProbes {
        // SAFETY: as for meshes: `ReflectionProbes::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<ReflectionProbes>(bytes) }
            .expect("the envelope was checked when the reflection probes were decoded")
    }
}

impl Asset for Motion {
    const KIND: AssetKind = AssetKind::Motion;
    type View<'a> = &'a ArchivedMotion;

    unsafe fn view(bytes: &[u8]) -> &ArchivedMotion {
        // SAFETY: as for meshes: `Motion::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<Motion>(bytes) }
            .expect("the envelope was checked when the character motion was decoded")
    }
}

impl Asset for Mix {
    const KIND: AssetKind = AssetKind::Mix;
    type View<'a> = &'a ArchivedMix;

    unsafe fn view(bytes: &[u8]) -> &ArchivedMix {
        // SAFETY: as for meshes: `Mix::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<Mix>(bytes) }.expect("the envelope was checked when the mix was decoded")
    }
}

impl Asset for Effects {
    const KIND: AssetKind = AssetKind::Effects;
    type View<'a> = &'a ArchivedEffects;

    unsafe fn view(bytes: &[u8]) -> &ArchivedEffects {
        // SAFETY: as for meshes: `Effects::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<Effects>(bytes) }
            .expect("the envelope was checked when the effects library was decoded")
    }
}

impl Asset for EffectSheet {
    const KIND: AssetKind = AssetKind::EffectSheet;
    type View<'a> = &'a ArchivedEffectSheet;

    unsafe fn view(bytes: &[u8]) -> &ArchivedEffectSheet {
        // SAFETY: as for meshes: `EffectSheet::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<EffectSheet>(bytes) }
            .expect("the envelope was checked when the effect sheet was decoded")
    }
}

impl Asset for VoiceLines {
    const KIND: AssetKind = AssetKind::VoiceLines;
    type View<'a> = &'a ArchivedVoiceLines;

    unsafe fn view(bytes: &[u8]) -> &ArchivedVoiceLines {
        // SAFETY: as for meshes: `VoiceLines::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<VoiceLines>(bytes) }
            .expect("the envelope was checked when the voice lines were decoded")
    }
}

impl Asset for Cue {
    const KIND: AssetKind = AssetKind::Cue;
    type View<'a> = &'a ArchivedCue;

    unsafe fn view(bytes: &[u8]) -> &ArchivedCue {
        // SAFETY: as for meshes: `Cue::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<Cue>(bytes) }.expect("the envelope was checked when the cue was decoded")
    }
}

impl Asset for Font {
    const KIND: AssetKind = AssetKind::Font;
    type View<'a> = &'a ArchivedFont;

    unsafe fn view(bytes: &[u8]) -> &ArchivedFont {
        // SAFETY: as for meshes: `Font::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<Font>(bytes) }
            .expect("the envelope was checked when the font was decoded")
    }
}

impl Asset for FontChains {
    const KIND: AssetKind = AssetKind::FontChains;
    type View<'a> = &'a ArchivedFontChains;

    unsafe fn view(bytes: &[u8]) -> &ArchivedFontChains {
        // SAFETY: as for meshes: `FontChains::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<FontChains>(bytes) }
            .expect("the envelope was checked when the font chains were decoded")
    }
}

impl Asset for UiDocument {
    const KIND: AssetKind = AssetKind::Ui;
    type View<'a> = &'a ArchivedUiDocument;

    unsafe fn view(bytes: &[u8]) -> &ArchivedUiDocument {
        // SAFETY: as for meshes: `UiDocument::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<UiDocument>(bytes) }
            .expect("the envelope was checked when the document was decoded")
    }
}

impl Asset for MoveSet {
    const KIND: AssetKind = AssetKind::MoveSet;
    type View<'a> = &'a ArchivedMoveSet;

    unsafe fn view(bytes: &[u8]) -> &ArchivedMoveSet {
        // SAFETY: as for meshes: `MoveSet::from_cooked` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<MoveSet>(bytes) }
            .expect("the envelope was checked when the move set was decoded")
    }
}

impl Asset for GraphProgram {
    const KIND: AssetKind = AssetKind::AnimGraph;
    type View<'a> = &'a ArchivedGraphProgram;

    unsafe fn view(bytes: &[u8]) -> &ArchivedGraphProgram {
        // SAFETY: as for meshes: `GraphProgram::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<GraphProgram>(bytes) }
            .expect("the envelope was checked when the graph was decoded")
    }
}

impl Asset for sapphire_strings::StringTable {
    const KIND: AssetKind = AssetKind::Strings;
    /// The cooked bytes: a table isn't read in place, so [`StringTable::read`] makes one to hold.
    ///
    /// [`StringTable::read`]: sapphire_strings::StringTable::read
    type View<'a> = &'a [u8];

    unsafe fn view(bytes: &[u8]) -> &[u8] {
        bytes
    }
}

impl Asset for Mesh {
    const KIND: AssetKind = AssetKind::Mesh;
    type View<'a> = &'a ArchivedMesh;

    unsafe fn view(bytes: &[u8]) -> &ArchivedMesh {
        // SAFETY: the caller guarantees `Mesh::read` accepted these bytes, unchanged since, and
        // that check includes the envelope and the full bytecheck walk.
        unsafe { access_unchecked::<Mesh>(bytes) }
            .expect("the envelope was checked when the mesh was decoded")
    }
}

impl Asset for Material {
    const KIND: AssetKind = AssetKind::Material;
    type View<'a> = &'a ArchivedMaterial;

    unsafe fn view(bytes: &[u8]) -> &ArchivedMaterial {
        // SAFETY: as for meshes: `Material::read` accepted these bytes, unchanged since.
        unsafe { access_unchecked::<Material>(bytes) }
            .expect("the envelope was checked when the material was decoded")
    }
}

/// The texture kind, for typed handles: a loaded texture reads as a [`Texture`], which borrows
/// its levels from the asset's bytes.
#[derive(Debug)]
pub enum TextureAsset {}

impl Asset for TextureAsset {
    const KIND: AssetKind = AssetKind::Texture;
    type View<'a> = Texture<'a>;

    unsafe fn view(bytes: &[u8]) -> Texture<'_> {
        // Parsing a KTX2 header and level index costs little, so it is simply repeated.
        Texture::from_ktx2(bytes).expect("the texture was checked when it was decoded")
    }
}

/// What every strong handle to one asset shares. The server keeps one reference itself, so the
/// asset has users while the count is above one.
#[derive(Debug)]
pub(crate) struct HandleInner {
    pub(crate) key: SlotKey,
    pub(crate) id: AssetId,
    pub(crate) kind: AssetKind,
}

/// A strong reference to an asset of any kind. While one exists, its asset stays loaded.
///
/// Cloning bumps an atomic count and dropping lowers it, so handles can be held and dropped on
/// any thread, inside the fixed step too: nothing allocates or sends a message (rule R6). The
/// asset server notices unused assets when it next updates.
#[derive(Clone)]
pub struct UntypedHandle {
    pub(crate) inner: Arc<HandleInner>,
}

impl UntypedHandle {
    pub fn id(&self) -> AssetId {
        self.inner.id
    }

    pub fn kind(&self) -> AssetKind {
        self.inner.kind
    }

    /// The handle typed as `T`, if its asset is of that kind.
    pub fn typed<T: Asset>(self) -> Option<Handle<T>> {
        (self.inner.kind == T::KIND).then_some(Handle { untyped: self, _kind: PhantomData })
    }

    pub(crate) fn key(&self) -> SlotKey {
        self.inner.key
    }
}

impl PartialEq for UntypedHandle {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl Eq for UntypedHandle {}

impl fmt::Debug for UntypedHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "UntypedHandle({} {})", self.inner.kind, self.inner.id)
    }
}

/// A strong, typed reference to an asset (spec §5.10): it keeps the asset loaded, and the asset
/// server reads it through it ([`AssetServer::get`](super::AssetServer::get)). One pointer, and
/// cheap to clone (see [`UntypedHandle`]). [`Self::downgrade`] gives the `Copy` [`WeakHandle`].
pub struct Handle<T: Asset> {
    untyped: UntypedHandle,
    _kind: PhantomData<fn() -> T>,
}

impl<T: Asset> Handle<T> {
    pub(crate) fn new(untyped: UntypedHandle) -> Self {
        debug_assert_eq!(untyped.kind(), T::KIND);
        Self { untyped, _kind: PhantomData }
    }

    pub fn id(&self) -> AssetId {
        self.untyped.id()
    }

    /// A weak handle to the same asset, which doesn't keep it loaded.
    pub fn downgrade(&self) -> WeakHandle<T> {
        WeakHandle { key: self.untyped.key(), _kind: PhantomData }
    }

    pub fn untyped(&self) -> &UntypedHandle {
        &self.untyped
    }

    pub fn into_untyped(self) -> UntypedHandle {
        self.untyped
    }

    pub(crate) fn key(&self) -> SlotKey {
        self.untyped.key()
    }
}

impl<T: Asset> Clone for Handle<T> {
    fn clone(&self) -> Self {
        Self { untyped: self.untyped.clone(), _kind: PhantomData }
    }
}

impl<T: Asset> PartialEq for Handle<T> {
    fn eq(&self, other: &Self) -> bool {
        self.untyped == other.untyped
    }
}

impl<T: Asset> Eq for Handle<T> {}

impl<T: Asset> fmt::Debug for Handle<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Handle<{}>({})", T::KIND, self.id())
    }
}

/// A weak, typed reference to an asset: an index and a generation, `Copy`, 8 bytes. It doesn't
/// keep its asset loaded; once the asset is unloaded it resolves to nothing, even after its slot
/// is reused ([`AssetServer::upgrade`](super::AssetServer::upgrade)).
pub struct WeakHandle<T: Asset> {
    pub(crate) key: SlotKey,
    _kind: PhantomData<fn() -> T>,
}

impl<T: Asset> Clone for WeakHandle<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Asset> Copy for WeakHandle<T> {}

impl<T: Asset> PartialEq for WeakHandle<T> {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl<T: Asset> Eq for WeakHandle<T> {}

impl<T: Asset> fmt::Debug for WeakHandle<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WeakHandle<{}>({:?})", T::KIND, self.key)
    }
}
