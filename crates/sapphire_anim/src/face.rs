//! The face (M5 C5): a character's expression presets on its morph targets, as a layer after the pose.
//!
//! A [`FaceLayer`] is bound once to a character's rig ([`FaceLayer::new`]) and then shows what it's asked:
//! an expression preset at a weight, blended in from whatever it showed before ([`FaceLayer::show`]), and
//! back to the character's resting expression when nothing asks any more ([`FaceLayer::hand_back`]). It
//! writes nothing of its own into the pose: [`FaceLayer::apply`] takes the morph weights the pose made, the
//! graph's procedural blink and any clip's keys among them, and turns them into what's drawn. So it runs
//! after the graph, in presentation, and leaves a body the simulation solved exactly as it was.
//!
//! - **Its own clock.** [`FaceLayer::advance`] moves it by whatever its owner says, real seconds in a fight,
//!   so a face goes on blending while a cutscene or a conversation holds the simulation. A clock that
//!   doesn't move, with nothing asked, changes nothing: [`FaceLayer::take_moved`] says false, and the bits it
//!   would write are the bits it wrote.
//! - **Overrides, as VRM 1.0 has them.** An expression that overrides the blink, the look or the mouth turns
//!   that family down while it shows: `block` entirely once it shows at all, `blend` by its own weight, and
//!   several add up to all of it. The family's presets the layer shows go down by that much, and so do the
//!   family's morph targets as the pose made them, which is how the graph's procedural blink and an
//!   expression-driven look are turned down: the pose's weights on a family's targets are that family's
//!   doing as long as no clip keys them. The graph's eyes (M6 A22) are turned down so when the rig's look-at
//!   weighs expressions; when it turns eye bones, which aren't morphs, [`FaceLayer::look_kept`] says how far
//!   for the graph to turn them.
//! - **The resting expression** is in the pose's own rest weights (a character holds a soft face at rest), so
//!   the layer takes it out before it adds what it shows: an expression replaces the face rather than
//!   piling on it. At rest, with no mouth, the layer is idle, and [`FaceLayer::apply`] leaves the pose's
//!   weights to the bit.
//! - **The mouth** ([`Mouth`]): five viseme weights at a playhead, or an openness that drives `aa`. As much
//!   as it speaks, it replaces the mouth presets the expression shows, and the expression's mouth override
//!   turns it down as it does them. A voice line's comes from its sound's cooked curve at the voice's
//!   playhead (M5 C6, [`Mouth::said`]), which its owner reads and sets each frame: a playhead that doesn't
//!   move sets the same bits, so a held line moves nothing.
//! - **A timeline's face lane** (M6 A23): curves, each a preset's weight now ([`FaceLayer::set_curves`]), and a
//!   clip of morph weights alone at a moment ([`FaceLayer::set_clip`]), which its owner samples and sets each
//!   frame, over the face the pose and the order make, by one rule. A curve's preset shows at the curve's
//!   weight in place of the order's, and a clip's morph target at the clip's weight in place of the pose's.
//!   The mouth's visemes win while a line speaks: a curve or clip on the mouth gives way to the line as much as
//!   it speaks, as an order's mouth does, and a curve's mouth override (a smile's, which VRM lets shut the
//!   mouth) never turns the line's visemes down, so a smile keeps the mouth moving by the line while its other
//!   morphs stay; it turns down the rest of the mouth as VRM says.
//!   The blink and the eyes stay the graph's unless the lane names them: a curve of a blink or look preset, or
//!   a clip keying one of their morph targets, takes the blink's morphs from the pose while it shows, and turns
//!   the graph's look down by the lane's look weight, its morphs and ([`FaceLayer::look_kept`]) its eye bones
//!   alike. A clip's targets are turned
//!   down by their family's overrides, as the pose's are. An order's overrides are as they were.
//!
//! Binding allocates; nothing else does.

use sapphire_assets::clip::ArchivedClip;
use sapphire_assets::mouth::MouthSample;
use sapphire_assets::rig::{
    ArchivedCharacterRig, ExpressionBinds, ExpressionOverride, ExpressionPreset, MaterialColorBind,
    TextureTransformBind,
};
use sapphire_core::Name;

/// How many presets VRM 1.0 has: what a face's weights are held by, in [`ExpressionPreset::ALL`]'s order.
pub const PRESETS: usize = 18;
const _: () = assert!(ExpressionPreset::ALL.len() == PRESETS);

/// How many of a rig's custom expressions a face can show, after its presets (M6 A21): every one a rig
/// may hold, since a rig with more is refused at cook and at load
/// ([`MAX_CUSTOM_EXPRESSIONS`](sapphire_assets::rig::MAX_CUSTOM_EXPRESSIONS)).
pub const CUSTOMS: usize = sapphire_assets::rig::MAX_CUSTOM_EXPRESSIONS;

/// Every expression a face can show: the presets, in [`ExpressionPreset::ALL`]'s order, then the customs.
const SHOWN: usize = PRESETS + CUSTOMS;

/// How many visemes a [`Mouth`] holds.
pub const VISEMES: usize = 5;

/// The visemes' presets, in a [`Mouth`]'s order.
pub const VISEME_PRESETS: [ExpressionPreset; VISEMES] = [
    ExpressionPreset::Aa,
    ExpressionPreset::Ih,
    ExpressionPreset::Ou,
    ExpressionPreset::Ee,
    ExpressionPreset::Oh,
];

/// The families an expression can override, in the order [`Bound::overrides`] holds them.
const BLINK: usize = 0;
const LOOK: usize = 1;
const MOUTH: usize = 2;
const FAMILIES: usize = 3;

/// The family of the expression at `index` among the [`SHOWN`], if any: a custom expression's is none.
fn family_at(index: usize) -> Option<usize> {
    ExpressionPreset::ALL.get(index).copied().and_then(family_of)
}

/// The family `preset` belongs to, if any.
fn family_of(preset: ExpressionPreset) -> Option<usize> {
    use ExpressionPreset::{
        Aa, Blink, BlinkLeft, BlinkRight, Ee, Ih, LookDown, LookLeft, LookRight, LookUp, Oh, Ou,
    };
    match preset {
        Blink | BlinkLeft | BlinkRight => Some(BLINK),
        LookUp | LookDown | LookLeft | LookRight => Some(LOOK),
        Aa | Ih | Ou | Ee | Oh => Some(MOUTH),
        _ => None,
    }
}

/// The preset whose VRM name hashes to `name`.
#[must_use]
pub fn preset_named(name: Name) -> Option<ExpressionPreset> {
    ExpressionPreset::ALL.iter().copied().find(|preset| Name::new(preset.name()) == name)
}

/// What a mouth does at a moment, from outside the face: lip-sync's visemes, or a voice's envelope. Each
/// weight is 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mouth {
    /// `aa`, `ih`, `ou`, `ee` and `oh`, as [`VISEME_PRESETS`] orders them.
    pub visemes: [f32; VISEMES],
}

impl Mouth {
    /// Saying nothing.
    pub const CLOSED: Self = Self { visemes: [0.0; VISEMES] };

    /// Open by `openness`, 0 to 1, with no shape: an envelope drives `aa`.
    #[must_use]
    pub fn open(openness: f32) -> Self {
        Self { visemes: [openness, 0.0, 0.0, 0.0, 0.0] }.checked()
    }

    /// What a voice's cooked mouth curve says at a moment (M5 C6): its visemes, which share out its envelope.
    #[must_use]
    pub fn said(sample: MouthSample) -> Self {
        const _: () = assert!(sapphire_assets::mouth::VISEMES == VISEMES);
        Self { visemes: sample.visemes }.checked()
    }

    /// Each weight within 0 to 1, and anything not a number nothing.
    #[must_use]
    pub fn checked(self) -> Self {
        Self { visemes: self.visemes.map(|weight| if weight > 0.0 { weight.min(1.0) } else { 0.0 }) }
    }

    /// How much it speaks: its weights together, at most 1.
    fn speaking(&self) -> f32 {
        self.visemes.iter().sum::<f32>().min(1.0)
    }
}

/// An expression for the face to show, from whatever decides it: a timeline's face key, a conversation's
/// line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceOrder {
    /// Which asking this is: the same key again changes nothing, and a new one starts a blend.
    pub key: u64,
    /// The expression, by its VRM name's hash: a preset's (`happy`, `blinkLeft`) or one of the rig's custom
    /// expressions' (M6 A21). A name that's neither shows nothing new.
    pub expression: Name,
    /// 0 to 1.
    pub weight: f32,
    /// Seconds from what it showed before to this, smoothly: 0 is at once.
    pub blend: f32,
    /// Seconds since the order was given, as its giver counts: a key the playhead passed a frame ago starts
    /// its blend a frame in, so a face lands where its timeline says whatever the frame rate.
    pub since: f32,
}

/// A face clip a [`FaceLayer`] won't play (M6 A23), which its owner counts and lets go of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FaceClipError {
    /// It moves joints, which a face clip leaves to the body's row.
    #[error("a face clip keys morph weights alone, and this one moves joints")]
    MovesJoints,
    /// Its weights were cooked for another mesh.
    #[error("a face clip of {clip} morph targets doesn't fit a mesh of {mesh}")]
    Mesh { clip: u32, mesh: usize },
    /// The character's graph has no clip block of its name, or its clip isn't loaded.
    #[error("the character's graph has no clip of the face clip's name loaded")]
    Missing,
}

/// One expression as the character's rig binds it.
#[derive(Clone, Debug)]
struct Bound {
    /// Morph targets and their weights at full.
    targets: Vec<(u16, f32)>,
    /// Its material binds at full (M6 A21): colors and UV transforms, which [`FaceLayer::binds`] resolves.
    colors: Vec<MaterialColorBind>,
    transforms: Vec<TextureTransformBind>,
    /// The weight snaps to 0 or 1, at 0.5.
    binary: bool,
    /// What it does to the blink, look and mouth families, by [`BLINK`], [`LOOK`] and [`MOUTH`].
    overrides: [ExpressionOverride; FAMILIES],
}

impl Default for Bound {
    /// A preset the rig lacks: no targets or binds, overriding nothing.
    fn default() -> Self {
        Self {
            targets: Vec::new(),
            colors: Vec::new(),
            transforms: Vec::new(),
            binary: false,
            overrides: [ExpressionOverride::None; FAMILIES],
        }
    }
}

/// See the [module docs](self).
#[derive(Clone, Debug)]
pub struct FaceLayer {
    /// By [`ExpressionPreset`], all [`PRESETS`] of them, then the rig's custom expressions, [`SHOWN`] places in
    /// all: a preset the rig lacks binds nothing, nor does a custom place past the rig's.
    presets: Vec<Bound>,
    /// The custom expressions' names' hashes, in their places after the presets (M6 A21).
    customs: Vec<Name>,
    /// The morph targets each family's presets bind, each once.
    family_targets: [Vec<u16>; FAMILIES],
    /// Every morph target any preset binds, each once: what [`Self::apply`] keeps within 0 to 1.
    targets: Vec<u16>,
    /// The weights the pose's rest weights hold: the face nobody's asked for.
    rest: [f32; SHOWN],
    /// The blend's two ends, and when it started on this clock, over how long.
    from: [f32; SHOWN],
    to: [f32; SHOWN],
    started: f64,
    blend: f32,
    /// The layer's own clock, in seconds.
    now: f64,
    /// Last request key, including one for an unknown name.
    order: Option<u64>,
    controlled: bool,
    /// How much of the blend's starting weight comes from rest, not an order.
    rest_from: f32,
    mouth: Mouth,
    /// The weight each expression's face curve gives it now, by [`ExpressionPreset`] then custom: `None` for no
    /// curve (M6 A23).
    curves: [Option<f32>; SHOWN],
    /// The face clip's morph weights now, by target, each once: empty for none (M6 A23). Holds the mesh's
    /// targets from binding on, so setting it allocates nothing; `clip_next` is where a new frame's samples go.
    clip: Vec<(u16, f32)>,
    clip_next: Vec<(u16, f32)>,
    /// The mesh's morph targets: what a face clip must have been cooked for.
    morph_targets: usize,
    /// Whether what it would write has changed since [`Self::take_moved`] last said.
    moved: bool,
}

impl FaceLayer {
    /// The layer for a character whose rig is `rig` and whose mesh has `morph_targets`, resting with `rest`
    /// as the pose's rest weights hold it, if any. `None` for a rig with no expressions: a face with nothing
    /// to show. Binds of targets past the mesh's are left out, as the graph's blink leaves them; a read rig
    /// holds at most [`CUSTOMS`] custom expressions.
    #[must_use]
    pub fn new(
        rig: &ArchivedCharacterRig,
        morph_targets: usize,
        rest: Option<(ExpressionPreset, f32)>,
    ) -> Option<Self> {
        let mut presets = vec![Bound::default(); SHOWN];
        let mut customs = Vec::new();
        let mut any = false;
        for expression in rig.expressions.iter() {
            let index = match expression.preset.as_ref().copied() {
                Some(preset) => preset as usize,
                None if customs.len() < CUSTOMS => {
                    customs.push(Name::new(expression.name.as_str()));
                    PRESETS + customs.len() - 1
                }
                None => continue,
            };
            any = true;
            presets[index] = Bound {
                targets: expression
                    .morph_targets
                    .iter()
                    .map(|bind| (bind.target.to_native() as usize, bind.weight.to_native()))
                    .filter(|&(target, _)| target < morph_targets)
                    .map(|(target, weight)| (target as u16, weight))
                    .collect(),
                colors: expression
                    .material_colors
                    .iter()
                    .map(|bind| MaterialColorBind {
                        slot: bind.slot.to_native(),
                        color: bind.color,
                        value: bind.value.map(|value| value.to_native()),
                    })
                    .collect(),
                transforms: expression
                    .texture_transforms
                    .iter()
                    .map(|bind| TextureTransformBind {
                        slot: bind.slot.to_native(),
                        scale: bind.scale.map(|value| value.to_native()),
                        offset: bind.offset.map(|value| value.to_native()),
                    })
                    .collect(),
                binary: expression.binary,
                overrides: [
                    expression.override_blink,
                    expression.override_look_at,
                    expression.override_mouth,
                ],
            };
        }
        if !any {
            return None;
        }
        let mut family_targets: [Vec<u16>; FAMILIES] = Default::default();
        let mut targets = Vec::new();
        for (index, bound) in presets.iter().enumerate() {
            for &(target, _) in &bound.targets {
                if let Some(family) = family_at(index) {
                    family_targets[family].push(target);
                }
                targets.push(target);
            }
        }
        for list in family_targets.iter_mut().chain([&mut targets]) {
            list.sort_unstable();
            list.dedup();
        }
        let mut resting = [0.0; SHOWN];
        if let Some((preset, weight)) = rest {
            resting[preset as usize] = if weight.is_finite() { weight.clamp(0.0, 1.0) } else { 0.0 };
        }
        Some(Self {
            presets,
            customs,
            family_targets,
            targets,
            rest: resting,
            from: resting,
            to: resting,
            started: 0.0,
            blend: 0.0,
            now: 0.0,
            order: None,
            controlled: false,
            rest_from: 1.0,
            mouth: Mouth::CLOSED,
            curves: [None; SHOWN],
            clip: Vec::with_capacity(morph_targets),
            clip_next: Vec::with_capacity(morph_targets),
            morph_targets,
            moved: false,
        })
    }

    /// Moves its clock on by `seconds`: real time in a fight, nothing in a pause. Nonsense moves nothing.
    pub fn advance(&mut self, seconds: f32) {
        if !(seconds > 0.0 && seconds.is_finite()) {
            return;
        }
        if !self.settled() {
            self.moved = true;
        }
        self.now += f64::from(seconds);
    }

    /// Shows `order`, blending from what it shows now, unless it's the order it shows already.
    pub fn show(&mut self, order: FaceOrder) {
        if self.order == Some(order.key) {
            return;
        }
        self.order = Some(order.key);
        let Some(index) = self.index_named(order.expression) else { return };
        let mut to = [0.0; SHOWN];
        to[index] = if order.weight > 0.0 { order.weight.min(1.0) } else { 0.0 };
        let since = if order.since > 0.0 { f64::from(order.since) } else { 0.0 };
        self.blend_to(to, order.blend, since, true);
    }

    /// Goes back to the resting expression over `blend` seconds, if anything was asked of it.
    pub fn hand_back(&mut self, blend: f32) {
        self.order = None;
        if self.controlled {
            self.blend_to(self.rest, blend, 0.0, false);
        }
    }

    /// The mouth from outside the face from now on: [`Mouth::CLOSED`] for none.
    pub fn set_mouth(&mut self, mouth: Mouth) {
        let mouth = mouth.checked();
        if mouth.visemes.map(f32::to_bits) != self.mouth.visemes.map(f32::to_bits) {
            self.mouth = mouth;
            self.moved = true;
        }
    }

    /// The weights a timeline's face curves give their expressions now (M6 A23), by each expression's VRM
    /// name's hash: the curves that drive nothing at the moment left out. A name that's no preset nor one of the
    /// rig's custom expressions drives nothing, a weight is held within 0 to 1, and an expression named twice
    /// takes the later. Allocates nothing.
    pub fn set_curves(&mut self, curves: impl IntoIterator<Item = (Name, f32)>) {
        let mut driven = [None; SHOWN];
        for (name, weight) in curves {
            if let Some(index) = self.index_named(name) {
                driven[index] = Some(if weight > 0.0 { weight.min(1.0) } else { 0.0 });
            }
        }
        if driven.map(|weight| weight.map(f32::to_bits)) != self.curves.map(|weight| weight.map(f32::to_bits))
        {
            self.curves = driven;
            self.moved = true;
        }
    }

    /// The face clip a timeline plays now (M6 A23), `seconds` into it, held at its last frame past its end, or
    /// `None` for none. A clip that moves joints or was cooked for another mesh is refused, and the layer plays
    /// none. Allocates nothing.
    pub fn set_clip(&mut self, clip: Option<(&ArchivedClip, f32)>) -> Result<(), FaceClipError> {
        self.clip_next.clear();
        let refused = clip.and_then(|(clip, _)| Self::refusal(clip, self.morph_targets));
        if let (Some((clip, seconds)), None) = (clip, refused) {
            let rate = f32::from(clip.rate.to_native());
            let ticks = f32::from(clip.ticks.to_native());
            let position = if seconds > 0.0 { (seconds * rate).min(ticks) } else { 0.0 };
            for track in clip.weights.iter() {
                let weight = clip.weight(track, position);
                self.clip_next
                    .push((track.target.to_native(), if weight > 0.0 { weight.min(1.0) } else { 0.0 }));
            }
        }
        let same = self.clip.len() == self.clip_next.len()
            && self
                .clip
                .iter()
                .zip(&self.clip_next)
                .all(|(a, b)| a.0 == b.0 && a.1.to_bits() == b.1.to_bits());
        if !same {
            std::mem::swap(&mut self.clip, &mut self.clip_next);
            self.moved = true;
        }
        refused.map_or(Ok(()), Err)
    }

    /// Why `clip` can't play as a face clip on a mesh of `morph_targets`, if it can't.
    fn refusal(clip: &ArchivedClip, morph_targets: usize) -> Option<FaceClipError> {
        let joints = !clip.rotations.is_empty()
            || !clip.translations.is_empty()
            || !clip.scales.is_empty()
            || clip.root.is_some();
        if joints {
            return Some(FaceClipError::MovesJoints);
        }
        let count = clip.morph_target_count.to_native();
        (count as usize != morph_targets).then_some(FaceClipError::Mesh { clip: count, mesh: morph_targets })
    }

    /// Whether what it writes has changed since this was last asked, which it then forgets: what decides
    /// whether a frame with no new pose writes the morphs again.
    pub fn take_moved(&mut self) -> bool {
        std::mem::take(&mut self.moved)
    }

    /// Whether it leaves the pose's weights as they are: at rest, with no blend running, no mouth and no face
    /// lane.
    #[must_use]
    pub fn is_idle(&self) -> bool {
        !self.controlled
            && self.settled()
            && self.mouth.speaking() == 0.0
            && self.curves.iter().all(Option::is_none)
            && self.clip.is_empty()
    }

    /// Each preset's weight now, by [`ExpressionPreset`]: the blend's, before overrides and the mouth.
    #[must_use]
    pub fn weights(&self) -> [f32; PRESETS] {
        let blended = self.blended();
        std::array::from_fn(|preset| blended[preset])
    }

    /// Each expression's weight now, presets then customs: the blend's, before overrides and the mouth.
    fn blended(&self) -> [f32; SHOWN] {
        let share = self.share();
        if share >= 1.0 {
            return self.to;
        }
        std::array::from_fn(|index| {
            let from = self.from[index];
            from + (self.to[index] - from) * share
        })
    }

    /// The place among the [`SHOWN`] of the preset or custom expression whose name hashes to `name`.
    fn index_named(&self, name: Name) -> Option<usize> {
        preset_named(name)
            .map(|preset| preset as usize)
            .or_else(|| self.customs.iter().position(|&custom| custom == name).map(|at| PRESETS + at))
    }

    /// The material binds of what the face shows now (M6 A21): each expression's color and UV binds at the
    /// weight its morphs show at, binary ones snapped and the overrides' and the mouth's turns taken, resolved
    /// by VRM's rule ([`ExpressionBinds::resolve`]). At rest, the resting expression's. Allocates nothing.
    #[must_use]
    pub fn binds(&self) -> ExpressionBinds {
        let (shown, _) = self.drawn();
        ExpressionBinds::resolve(
            self.presets
                .iter()
                .zip(shown)
                .map(|(bound, weight)| (&bound.colors[..], &bound.transforms[..], weight)),
        )
    }

    /// Each expression's weight as it draws, the overrides' turns and the mouth's taken, and how much of each
    /// family the overrides keep, by [`BLINK`], [`LOOK`] and [`MOUTH`].
    fn drawn(&self) -> ([f32; SHOWN], [f32; FAMILIES]) {
        let mut shown = self.shown();
        let (overridden, curves_mouth) = self.overridden(&shown);
        let mut kept_by = [1.0_f32; FAMILIES];
        for (family, overridden) in overridden.into_iter().enumerate() {
            let kept = 1.0 - overridden.min(1.0);
            kept_by[family] = kept;
            if kept >= 1.0 {
                continue;
            }
            for (&preset, weight) in ExpressionPreset::ALL.iter().zip(&mut shown) {
                if family_of(preset) == Some(family) {
                    *weight *= kept;
                }
            }
            // A face curve's mouth override (a smile's) turns down everything of the mouth but the line's own
            // visemes, which only the order's overrides turn down, as before the face lane (M6 A23).
            let speaking = self.mouth.speaking();
            if family == MOUTH && curves_mouth > 0.0 && speaking > 0.0 {
                let kept_by_order = 1.0 - (overridden - curves_mouth).min(1.0);
                let unmixed = self.shown_unmixed();
                for (preset, &said) in VISEME_PRESETS.iter().zip(&self.mouth.visemes) {
                    let own = unmixed[*preset as usize] * (1.0 - speaking) * kept;
                    shown[*preset as usize] = (own + said * kept_by_order).min(1.0);
                }
            }
        }
        (shown, kept_by)
    }

    /// Turns `weights`, the morph weights the pose made, into what the face shows. Allocates nothing, and
    /// leaves them to the bit while [`Self::is_idle`].
    pub fn apply(&self, weights: &mut [f32]) {
        if self.is_idle() {
            return;
        }
        let (shown, kept_by) = self.drawn();
        let (blinks, looks) = (self.lane_blinks(), self.lane_look());
        // The resting expression out, since what's shown replaces it.
        for (&rest, bound) in self.rest.iter().zip(&self.presets) {
            if rest > 0.0 {
                for &(target, share) in &bound.targets {
                    weights[usize::from(target)] -= rest * share;
                }
            }
        }
        for (family, &kept) in kept_by.iter().enumerate() {
            // The graph's blink goes while the face lane names it; its look gives way by as much as the lane looks,
            // as the eye bones do ([`Self::look_kept`]), so a look curve at 0 leaves the graph's saccades whole.
            let pose_kept = match family {
                BLINK if blinks => 0.0,
                LOOK => kept * (1.0 - looks),
                _ => kept,
            };
            if pose_kept < 1.0 {
                for &target in &self.family_targets[family] {
                    weights[usize::from(target)] *= pose_kept;
                }
            }
        }
        // The face clip's morphs in place of the pose's, turned down by their family's overrides as the pose's
        // are, and the mouth's only as much as no line speaks.
        let silent = 1.0 - self.mouth.speaking();
        for &(target, weight) in &self.clip {
            let mut weight = weight;
            for (family, &kept) in kept_by.iter().enumerate() {
                if self.family_targets[family].binary_search(&target).is_ok() {
                    weight *= if family == MOUTH { kept * silent } else { kept };
                }
            }
            weights[usize::from(target)] = weight;
        }
        for (index, (&weight, bound)) in shown.iter().zip(&self.presets).enumerate() {
            if weight <= 0.0 {
                continue;
            }
            // A clip already replaced the pose, including the underlying rest. Keep
            // explicit orders (even for the same preset), curves and speech over it.
            let mut baseline = 0.0;
            if !self.clip.is_empty() && self.rest[index] > 0.0 && self.curves[index].is_none() {
                baseline = self.rest[index] * self.rest_share();
                if bound.binary {
                    let full = self.blended()[index];
                    baseline = f32::from(full >= 0.5 && full - baseline < 0.5);
                }
                if let Some(family) = family_at(index) {
                    baseline *= kept_by[family];
                    if family == MOUTH {
                        baseline *= silent;
                    }
                }
            }
            for &(target, share) in &bound.targets {
                let replaces_rest = baseline > 0.0 && self.clip.iter().any(|&(key, _)| key == target);
                let contribution = if replaces_rest { (weight - baseline).max(0.0) } else { weight };
                weights[usize::from(target)] += contribution * share;
            }
        }
        for &target in &self.targets {
            let weight = &mut weights[usize::from(target)];
            *weight = weight.clamp(0.0, 1.0);
        }
    }

    /// How much of the graph's look what it shows leaves, 0 to 1: 1 with no look override showing, 0 under a
    /// `block`, less by a `blend`'s weight, and less again by the face lane's look weight, the most a look curve
    /// or a clip on a look target draws (M6 A23). [`Self::apply`] turns the pose's look morphs down by it, and a
    /// look-at that turns eye bones takes it from here (M6 A22, `GraphPlayer::set_eyes_share`), so both kinds of
    /// rig keep the same share of the graph's eyes. Allocates nothing.
    #[must_use]
    pub fn look_kept(&self) -> f32 {
        if self.is_idle() {
            return 1.0;
        }
        (1.0 - self.overridden(&self.shown()).0[LOOK].min(1.0)) * (1.0 - self.lane_look())
    }

    /// How much the face lane looks (M6 A23): the most a curve of a look preset draws (its weight after a binary
    /// preset's snap), or a clip on a look morph target, now, 0 to 1. The graph's look gives way to it as much.
    fn lane_look(&self) -> f32 {
        let drawn = self.shown_unmixed();
        let curves = ExpressionPreset::ALL
            .iter()
            .zip(&self.curves)
            .filter(|&(&preset, curve)| curve.is_some() && family_of(preset) == Some(LOOK))
            .map(|(&preset, _)| drawn[preset as usize]);
        let clip = self
            .clip
            .iter()
            .filter(|(target, _)| self.family_targets[LOOK].binary_search(target).is_ok())
            .map(|&(_, weight)| weight);
        curves.chain(clip).fold(0.0_f32, f32::max).min(1.0)
    }

    /// Whether the face lane names the blink (M6 A23): a curve of a blink preset, or a clip keying a blink morph
    /// target, at any weight. The graph's blink is then the lane's.
    fn lane_blinks(&self) -> bool {
        let curves = ExpressionPreset::ALL
            .iter()
            .zip(&self.curves)
            .any(|(&preset, curve)| curve.is_some() && family_of(preset) == Some(BLINK));
        curves || self.clip.iter().any(|(target, _)| self.family_targets[BLINK].binary_search(target).is_ok())
    }

    /// Each preset's weight as it shows: the blend's, the face curves' in place of theirs, binary ones snapped,
    /// and the mouth over the visemes.
    fn shown(&self) -> [f32; SHOWN] {
        let mut shown = self.shown_unmixed();
        let speaking = self.mouth.speaking();
        if speaking > 0.0 {
            for (preset, &said) in VISEME_PRESETS.iter().zip(&self.mouth.visemes) {
                let weight = &mut shown[*preset as usize];
                *weight = (*weight * (1.0 - speaking) + said).min(1.0);
            }
        }
        shown
    }

    /// Each preset's weight as it shows before the mouth: the blend's, the face curves' in place of theirs, and
    /// binary ones snapped.
    fn shown_unmixed(&self) -> [f32; SHOWN] {
        let mut shown = self.blended();
        for (weight, curve) in shown.iter_mut().zip(&self.curves) {
            if let Some(curve) = curve {
                *weight = *curve;
            }
        }
        for (weight, bound) in shown.iter_mut().zip(&self.presets) {
            if bound.binary {
                *weight = if *weight >= 0.5 { 1.0 } else { 0.0 };
            }
        }
        shown
    }

    /// How much each family is overridden by what `shown` shows, by [`BLINK`], [`LOOK`] and [`MOUTH`]: 1 or
    /// more is all of it. And how much of the mouth's is the face curves' (M6 A23), which spares a line's visemes.
    fn overridden(&self, shown: &[f32; SHOWN]) -> ([f32; FAMILIES], f32) {
        let mut curves_mouth = 0.0;
        let mut overridden = [0.0_f32; FAMILIES];
        for ((&weight, bound), curve) in shown.iter().zip(&self.presets).zip(&self.curves) {
            if weight <= 0.0 {
                continue;
            }
            for (family, rule) in bound.overrides.iter().enumerate() {
                let by = match rule {
                    ExpressionOverride::None => 0.0,
                    ExpressionOverride::Block => 1.0,
                    ExpressionOverride::Blend => weight,
                };
                overridden[family] += by;
                if family == MOUTH && curve.is_some() {
                    curves_mouth += by;
                }
            }
        }
        (overridden, curves_mouth)
    }

    fn rest_share(&self) -> f32 {
        let to = if self.controlled { 0.0 } else { 1.0 };
        self.rest_from + (to - self.rest_from) * self.share()
    }

    fn blend_to(&mut self, to: [f32; SHOWN], blend: f32, since: f64, controlled: bool) {
        self.from = self.blended();
        self.rest_from = self.rest_share();
        self.controlled = controlled;
        self.to = to;
        self.blend = if blend > 0.0 && blend.is_finite() { blend } else { 0.0 };
        self.started = self.now - since;
        self.moved = true;
    }

    /// How far through its blend, eased: 1 once it's over.
    fn share(&self) -> f32 {
        if self.blend <= 0.0 {
            return 1.0;
        }
        let through = ((self.now - self.started) / f64::from(self.blend)) as f32;
        if through >= 1.0 {
            return 1.0;
        }
        let through = through.max(0.0);
        through * through * (3.0 - 2.0 * through)
    }

    fn settled(&self) -> bool {
        self.share() >= 1.0
    }
}

#[cfg(test)]
mod tests {
    use sapphire_assets::rig::{CharacterRig, ColorTarget, Expression, MaterialColor, MorphTargetWeight};

    use super::*;

    /// The morph targets the test rig binds: one a preset, as the character's VRM has them.
    const NEUTRAL: u16 = 0;
    const FUN: u16 = 1;
    const JOY: u16 = 2;
    const ANGRY: u16 = 3;
    const EYE_CLOSE: u16 = 4;
    const MOUTH_A: u16 = 5;
    const MOUTH_O: u16 = 6;
    const SURPRISED: u16 = 7;
    const TARGETS: usize = 9;
    /// The material slots the custom expressions bind, and the blush's color.
    const EYES: u32 = 2;
    const SKIN: u32 = 0;
    const BLUSH: [f32; 4] = [1.0, 0.6, 0.6, 1.0];

    fn expression(preset: ExpressionPreset, target: u16, overrides: [ExpressionOverride; 3]) -> Expression {
        Expression {
            name: preset.name().to_owned(),
            preset: Some(preset),
            binary: false,
            override_blink: overrides[0],
            override_look_at: overrides[1],
            override_mouth: overrides[2],
            morph_targets: vec![MorphTargetWeight { target: u32::from(target), weight: 1.0 }],
            material_colors: Vec::new(),
            texture_transforms: Vec::new(),
        }
    }

    /// The character's VRM's presets, in miniature: `happy` blends the blink and the mouth down, `surprised`
    /// the mouth alone, and `angry` overrides nothing.
    fn rig() -> sapphire_serialize::cooked::AlignedVec {
        use ExpressionOverride::{Blend, Block, None as Free};
        let expressions = vec![
            expression(ExpressionPreset::Happy, JOY, [Blend, Free, Blend]),
            expression(ExpressionPreset::Angry, ANGRY, [Free; 3]),
            expression(ExpressionPreset::Relaxed, FUN, [Free; 3]),
            expression(ExpressionPreset::Surprised, SURPRISED, [Free, Free, Block]),
            expression(ExpressionPreset::Aa, MOUTH_A, [Free; 3]),
            expression(ExpressionPreset::Oh, MOUTH_O, [Free; 3]),
            expression(ExpressionPreset::Blink, EYE_CLOSE, [Free; 3]),
            expression(ExpressionPreset::Neutral, NEUTRAL, [Free; 3]),
            // Two custom expressions with material binds alone (M6 A21): an eye swap, binary, and a blush.
            Expression {
                name: "starEyes".to_owned(),
                preset: None,
                binary: true,
                override_blink: Block,
                override_look_at: Free,
                override_mouth: Free,
                morph_targets: Vec::new(),
                material_colors: Vec::new(),
                texture_transforms: vec![TextureTransformBind {
                    slot: EYES,
                    scale: [0.5; 2],
                    offset: [0.5, 0.0],
                }],
            },
            Expression {
                name: "blush".to_owned(),
                preset: None,
                binary: false,
                override_blink: Free,
                override_look_at: Free,
                override_mouth: Free,
                morph_targets: Vec::new(),
                material_colors: vec![MaterialColorBind {
                    slot: SKIN,
                    color: MaterialColor::Base,
                    value: BLUSH,
                }],
                texture_transforms: Vec::new(),
            },
        ];
        let rig = CharacterRig {
            morph_target_count: TARGETS as u32,
            material_slot_count: 3,
            expressions,
            ..CharacterRig::default()
        };
        rig.to_cooked().expect("it archives")
    }

    const REST: (ExpressionPreset, f32) = (ExpressionPreset::Relaxed, 0.35);

    fn layer() -> FaceLayer {
        let bytes = rig();
        let rig = CharacterRig::read(&bytes).expect("it reads");
        FaceLayer::new(rig, TARGETS, Some(REST)).expect("it has presets")
    }

    /// The pose's weights at rest: the resting expression, a blink half shut and a sleeve morph a clip keys.
    fn posed() -> [f32; TARGETS] {
        let mut weights = [0.0; TARGETS];
        weights[usize::from(FUN)] = 0.35;
        weights[usize::from(EYE_CLOSE)] = 0.5;
        weights[8] = 0.25;
        weights
    }

    fn order(key: u64, expression: &str, weight: f32, blend: f32) -> FaceOrder {
        FaceOrder { key, expression: Name::new(expression), weight, blend, since: 0.0 }
    }

    fn applied(layer: &FaceLayer) -> [f32; TARGETS] {
        let mut weights = posed();
        layer.apply(&mut weights);
        weights
    }

    fn bits(weights: [f32; TARGETS]) -> [u32; TARGETS] {
        weights.map(f32::to_bits)
    }

    #[test]
    fn with_nothing_asked_the_pose_is_drawn_to_the_bit() {
        let mut layer = layer();
        assert!(layer.is_idle());
        assert_eq!(bits(applied(&layer)), bits(posed()), "the blink and the rest as the graph made them");
        layer.advance(1.0);
        assert!(!layer.take_moved());
        assert_eq!(bits(applied(&layer)), bits(posed()));
        // Shown, then handed back and settled: idle again, so to the bit again.
        layer.show(order(1, "angry", 1.0, 0.2));
        layer.advance(0.5);
        layer.hand_back(0.2);
        layer.advance(0.5);
        assert!(layer.is_idle());
        assert_eq!(bits(applied(&layer)), bits(posed()));
    }

    #[test]
    fn an_expression_replaces_the_resting_face() {
        let mut layer = layer();
        layer.show(order(1, "angry", 1.0, 0.0));
        let weights = applied(&layer);
        assert_eq!(weights[usize::from(ANGRY)], 1.0);
        assert!(
            weights[usize::from(FUN)].abs() < 1e-7,
            "the rest's taken out: {}",
            weights[usize::from(FUN)]
        );
        assert_eq!(weights[usize::from(EYE_CLOSE)], 0.5, "angry overrides no blink");
        assert_eq!(weights[8], 0.25, "a target no preset binds is the pose's");
    }

    #[test]
    fn happy_blends_the_blink_and_the_mouth_away_by_its_weight() {
        let mut layer = layer();
        layer.show(order(1, "happy", 0.6, 0.0));
        layer.set_mouth(Mouth::open(1.0));
        let weights = applied(&layer);
        assert!((weights[usize::from(JOY)] - 0.6).abs() < 1e-6);
        assert!((weights[usize::from(EYE_CLOSE)] - 0.5 * 0.4).abs() < 1e-6, "{}", weights[4]);
        assert!((weights[usize::from(MOUTH_A)] - 0.4).abs() < 1e-6, "{}", weights[5]);
        layer.show(order(2, "happy", 1.0, 0.0));
        let weights = applied(&layer);
        assert_eq!((weights[usize::from(EYE_CLOSE)], weights[usize::from(MOUTH_A)]), (0.0, 0.0));
    }

    /// The graph's eyes (M6 A22) as the look family: an expression that blocks the look holds them at rest,
    /// one that blends it scales them by its weight, on the look expressions' morphs and in what the layer
    /// says is kept, which a look-at of eye bones turns by.
    #[test]
    fn a_look_override_turns_the_eyes_down() {
        use ExpressionOverride::{Blend, Block, None as Free};
        const LOOK_LEFT: u16 = 8;
        let rig = CharacterRig {
            morph_target_count: TARGETS as u32,
            expressions: vec![
                expression(ExpressionPreset::Happy, JOY, [Free, Blend, Free]),
                expression(ExpressionPreset::Angry, ANGRY, [Free, Block, Free]),
                expression(ExpressionPreset::LookLeft, LOOK_LEFT, [Free; 3]),
            ],
            ..CharacterRig::default()
        }
        .to_cooked()
        .expect("it archives");
        let mut layer = FaceLayer::new(CharacterRig::read(&rig).expect("it reads"), TARGETS, None)
            .expect("it has presets");
        // The eyes looking left, as the graph's gaze weighs the expression.
        let looking = |layer: &FaceLayer| {
            let mut weights = [0.0; TARGETS];
            weights[usize::from(LOOK_LEFT)] = 0.6;
            layer.apply(&mut weights);
            weights[usize::from(LOOK_LEFT)]
        };
        assert_eq!((looking(&layer), layer.look_kept()), (0.6, 1.0), "idle, the gaze is the graph's");
        layer.show(order(1, "angry", 0.2, 0.0));
        assert_eq!((looking(&layer), layer.look_kept()), (0.0, 0.0), "blocked, at rest");
        layer.show(order(2, "happy", 0.5, 0.0));
        assert!((looking(&layer) - 0.3).abs() < 1e-6, "blended by its weight: {}", looking(&layer));
        assert_eq!(layer.look_kept(), 0.5);
    }

    #[test]
    fn a_block_shuts_its_family_while_it_shows_at_all() {
        let mut layer = layer();
        layer.show(order(1, "surprised", 0.1, 0.0));
        layer.set_mouth(Mouth::open(1.0));
        let weights = applied(&layer);
        assert_eq!(weights[usize::from(MOUTH_A)], 0.0);
        assert_eq!(weights[usize::from(EYE_CLOSE)], 0.5, "the blink's free");
    }

    #[test]
    fn a_mouth_replaces_the_expressions_own_as_much_as_it_speaks() {
        let mut resting = layer();
        let mut layer = layer();
        layer.show(order(1, "oh", 1.0, 0.0));
        assert_eq!(applied(&layer)[usize::from(MOUTH_O)], 1.0);
        layer.set_mouth(Mouth { visemes: [0.25, 0.0, 0.0, 0.0, 0.0] });
        let weights = applied(&layer);
        assert!((weights[usize::from(MOUTH_O)] - 0.75).abs() < 1e-6);
        assert!((weights[usize::from(MOUTH_A)] - 0.25).abs() < 1e-6);
        // At rest a mouth alone moves only the mouth, and leaves the resting face as it was.
        resting.set_mouth(Mouth::open(0.5));
        assert!(!resting.is_idle());
        let weights = applied(&resting);
        assert!((weights[usize::from(MOUTH_A)] - 0.5).abs() < 1e-6);
        assert!((weights[usize::from(FUN)] - 0.35).abs() < 1e-6);
        assert!(Mouth::open(f32::NAN).visemes.iter().all(|&weight| weight == 0.0));
    }

    #[test]
    fn a_blend_eases_on_its_own_clock_and_starts_as_late_as_its_order() {
        let mut late = layer();
        let mut layer = layer();
        layer.show(order(1, "angry", 1.0, 0.4));
        assert!(layer.take_moved());
        assert_eq!(layer.weights()[ExpressionPreset::Angry as usize], 0.0);
        layer.advance(0.2);
        let half = layer.weights();
        assert!((half[ExpressionPreset::Angry as usize] - 0.5).abs() < 1e-6, "smooth: half at half time");
        assert!((half[ExpressionPreset::Relaxed as usize] - 0.175).abs() < 1e-6);
        assert!(layer.take_moved());
        layer.advance(0.3);
        assert_eq!(layer.weights()[ExpressionPreset::Angry as usize], 1.0);
        assert!(layer.take_moved(), "the frame that finished the blend moved");
        layer.advance(0.3);
        assert!(!layer.take_moved(), "settled");
        // The same order again is nothing new.
        layer.show(order(1, "angry", 1.0, 0.4));
        assert!(!layer.take_moved());
        // An order given 0.2 s ago is half through a 0.4 s blend already.
        late.show(FaceOrder { since: 0.2, ..order(1, "angry", 1.0, 0.4) });
        assert!((late.weights()[ExpressionPreset::Angry as usize] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_frozen_clock_writes_the_same_bits_and_says_nothing_moved() {
        let mut layer = layer();
        layer.show(order(1, "happy", 1.0, 0.5));
        layer.advance(0.1);
        assert!(layer.take_moved());
        let held = bits(applied(&layer));
        for _ in 0..10 {
            layer.advance(0.0);
            layer.advance(f32::NAN);
            layer.advance(-1.0);
            layer.show(order(1, "happy", 1.0, 0.5));
            assert!(!layer.take_moved());
            assert_eq!(bits(applied(&layer)), held);
        }
    }

    /// A voice's cooked curve read at its playhead (M5 C6): closed, then `aa`, then `oh`, then closed.
    #[test]
    fn a_cooked_curve_opens_and_closes_the_mouth_at_the_playhead() {
        use sapphire_assets::mouth::{MOUTH_RATE, MouthCurve, MouthFrame};
        let full = MouthFrame { open: 255, visemes: [255, 0, 0, 0, 0] };
        let round = MouthFrame { open: 255, visemes: [0, 0, 0, 0, 255] };
        let curve = MouthCurve { frames: vec![MouthFrame::default(), full, round, MouthFrame::default()] };
        let at = |frame: f32| Mouth::said(curve.at(frame / MOUTH_RATE as f32));
        let mut layer = layer();
        let said = |layer: &mut FaceLayer, frame: f32| {
            layer.set_mouth(at(frame));
            applied(layer)
        };
        assert_eq!(bits(said(&mut layer, 0.0)), bits(posed()), "closed at the start: the pose to the bit");
        assert!(layer.is_idle());
        let open = said(&mut layer, 1.0);
        assert_eq!((open[usize::from(MOUTH_A)], open[usize::from(MOUTH_O)]), (1.0, 0.0));
        let between = said(&mut layer, 1.5);
        assert!((between[usize::from(MOUTH_A)] - 0.5).abs() < 1e-6);
        assert!((between[usize::from(MOUTH_O)] - 0.5).abs() < 1e-6);
        assert_eq!(said(&mut layer, 2.0)[usize::from(MOUTH_O)], 1.0);
        // A held playhead sets the same bits, so nothing moves.
        assert!(layer.take_moved());
        let held = bits(applied(&layer));
        for _ in 0..5 {
            layer.advance(0.0);
            assert_eq!(bits(said(&mut layer, 2.0)), held);
            assert!(!layer.take_moved());
        }
        // Over an expression, as the mouth input mixes: happy at 0.6 turns it down to 0.4.
        layer.show(order(1, "happy", 0.6, 0.0));
        assert!((said(&mut layer, 1.0)[usize::from(MOUTH_A)] - 0.4).abs() < 1e-6);
        layer.hand_back(0.0);
        // Past its end, and before its start, the mouth is shut.
        for frame in [3.0, 4.0, 100.0, -1.0, f32::NAN] {
            assert_eq!(bits(said(&mut layer, frame)), bits(posed()), "at frame {frame}");
        }
    }

    fn curves(layer: &mut FaceLayer, curves: &[(&str, f32)]) {
        layer.set_curves(curves.iter().map(|&(name, weight)| (Name::new(name), weight)));
    }

    /// M6 A23: a curve shows its preset at its weight in place of what the order gives it, leaving the rest of the
    /// order as it was; curves set again at the same weights move nothing, and with none the layer is idle again.
    #[test]
    fn a_curve_shows_its_preset_in_place_of_the_orders() {
        let mut layer = layer();
        layer.show(order(1, "angry", 1.0, 0.0));
        curves(&mut layer, &[("happy", 0.3), ("angry", 0.5)]);
        let weights = applied(&layer);
        assert!((weights[usize::from(JOY)] - 0.3).abs() < 1e-6);
        assert!((weights[usize::from(ANGRY)] - 0.5).abs() < 1e-6, "in place of the order's 1");
        assert!(layer.take_moved());
        curves(&mut layer, &[("happy", 0.3), ("angry", 0.5), ("grin", 1.0)]);
        assert!(!layer.take_moved(), "the same weights, and a name that's no preset drives nothing");
        let mut resting = self::layer();
        curves(&mut resting, &[("happy", 0.4)]);
        assert!(!resting.is_idle());
        curves(&mut resting, &[]);
        resting.advance(1.0);
        assert!(resting.is_idle());
        assert_eq!(bits(applied(&resting)), bits(posed()));
    }

    /// M6 A23's rule for the mouth: a smile as a curve keeps the mouth moving by the line, where the same smile as
    /// an order shuts it by its weight (the VRM's mouth override), and a curve on a viseme gives way to the line
    /// as much as it speaks, as an order's does. Silent, the curve's override is the VRM's again.
    #[test]
    fn a_smile_curve_keeps_the_mouth_moving_by_the_line() {
        let mut layer = layer();
        curves(&mut layer, &[("happy", 1.0)]);
        layer.set_mouth(Mouth::open(1.0));
        let weights = applied(&layer);
        assert_eq!((weights[usize::from(JOY)], weights[usize::from(MOUTH_A)]), (1.0, 1.0));
        assert_eq!(weights[usize::from(EYE_CLOSE)], 0.0, "the smile's other override, the blink's, stays");
        let mut ordered = self::layer();
        ordered.show(order(1, "happy", 1.0, 0.0));
        ordered.set_mouth(Mouth::open(1.0));
        assert_eq!(applied(&ordered)[usize::from(MOUTH_A)], 0.0, "an order's smile shuts it, as before");
        // A quiet line is the line's all the same.
        layer.set_mouth(Mouth::open(0.05));
        let quiet = applied(&layer)[usize::from(MOUTH_A)];
        assert!((quiet - 0.05).abs() < 1e-6, "the line's `aa`, not shut by the smile: {quiet}");
        // A curve on `oh` under a line saying `aa` at 0.5: the curve's half gives way.
        let mut said = self::layer();
        curves(&mut said, &[("oh", 0.6)]);
        said.set_mouth(Mouth::open(0.5));
        let weights = applied(&said);
        assert!(
            (weights[usize::from(MOUTH_O)] - 0.3).abs() < 1e-6
                && (weights[usize::from(MOUTH_A)] - 0.5).abs() < 1e-6
        );
    }

    /// M6 A23: the graph's blink and eyes stay the pose's under a curve that doesn't name them, and are the lane's
    /// under one that does.
    #[test]
    fn the_blink_and_eyes_stay_the_graphs_unless_the_lane_names_them() {
        let mut layer = layer();
        curves(&mut layer, &[("angry", 1.0)]);
        assert_eq!(applied(&layer)[usize::from(EYE_CLOSE)], 0.5, "the graph's half-shut blink");
        curves(&mut layer, &[("angry", 1.0), ("blink", 0.2)]);
        assert!((applied(&layer)[usize::from(EYE_CLOSE)] - 0.2).abs() < 1e-6, "the curve's, not 0.5 + 0.2");
        curves(&mut layer, &[("angry", 1.0), ("blink", 0.0)]);
        assert_eq!(applied(&layer)[usize::from(EYE_CLOSE)], 0.0, "a curve at 0 still holds the eyes open");
        assert_eq!(layer.look_kept(), 1.0);
        curves(&mut layer, &[("lookLeft", 0.0)]);
        assert_eq!(layer.look_kept(), 1.0, "a look curve at 0 leaves the eye bones the graph's");
        curves(&mut layer, &[("lookLeft", 0.75)]);
        assert!((layer.look_kept() - 0.25).abs() < 1e-6, "and takes them as much as it looks");
    }

    /// M6 A23: the graph's look gives way to the face lane by the lane's look weight, its morphs on an expression
    /// look-at rig and its eye bones on a bone one alike: a look curve at 0 leaves both whole, one at 0.75 a
    /// quarter of both, and a binary look preset's curve looks by what it draws, snapped.
    #[test]
    fn the_graphs_look_gives_way_by_the_lanes_look_weight() {
        let look = |binary: bool| {
            let mut left = expression(ExpressionPreset::LookLeft, 0, [ExpressionOverride::None; 3]);
            left.binary = binary;
            let rig =
                CharacterRig { morph_target_count: 2, expressions: vec![left], ..CharacterRig::default() };
            rig.to_cooked().expect("it archives")
        };
        let (smooth, binary) = (look(false), look(true));
        let looked = |bytes: &[u8], weight: f32| {
            let mut layer =
                FaceLayer::new(CharacterRig::read(bytes).expect("it reads"), 2, None).expect("a face");
            curves(&mut layer, &[("lookLeft", weight)]);
            // The graph's saccade, on the look target.
            let mut weights = [0.4, 0.0];
            layer.apply(&mut weights);
            (weights[0], layer.look_kept())
        };
        assert_eq!(looked(&smooth, 0.0), (0.4, 1.0), "at 0, the graph's look morph and its bones whole");
        let (morph, bones) = looked(&smooth, 0.75);
        assert!(
            (morph - (0.4 * 0.25 + 0.75)).abs() < 1e-6 && (bones - 0.25).abs() < 1e-6,
            "{morph}, {bones}"
        );
        assert_eq!(
            looked(&binary, 0.3),
            (0.4, 1.0),
            "a binary preset at 0.3 draws nothing, and takes nothing"
        );
    }

    /// A clip of morph weights alone, as the clip importer cooks one: `keys` at ticks 0 and 30 of 60 a second for
    /// each target, on a mesh of `targets`.
    fn face_clip(targets: u32, keys: &[(u16, [f32; 2])]) -> sapphire_serialize::cooked::AlignedVec {
        use sapphire_assets::clip::{Clip, WeightRange, WeightTrack};
        let mut clip = Clip { morph_target_count: targets, rate: 60, ticks: 30, ..Clip::default() };
        for (index, &(target, values)) in keys.iter().enumerate() {
            let range = WeightRange::enclosing(values);
            clip.weights.push(WeightTrack { target, count: 2, first: 2 * index as u32, range });
            clip.weight_ticks.extend([0, 30]);
            clip.weight_keys.extend(values.map(|value| range.encode(value)));
        }
        clip.to_cooked().expect("it archives")
    }

    fn read(bytes: &[u8]) -> &ArchivedClip {
        sapphire_assets::clip::Clip::read(bytes).expect("it reads")
    }

    #[test]
    fn a_clip_replaces_only_the_resting_share_even_during_handoffs() {
        let mut layer = layer();
        let clip = face_clip(TARGETS as u32, &[(FUN, [0.0, 0.4])]);
        let smile = |layer: &FaceLayer| applied(layer)[usize::from(FUN)];
        layer.set_clip(Some((read(&clip), 0.0))).unwrap();
        assert_eq!(smile(&layer), 0.0);
        layer.set_clip(Some((read(&clip), 0.5))).unwrap();
        assert!((smile(&layer) - 0.4).abs() < 0.001);
        layer.show(order(1, "relaxed", 0.4, 1.0));
        layer.advance(0.5);
        assert!((smile(&layer) - 0.6).abs() < 0.001);
        layer.hand_back(1.0);
        layer.advance(0.5);
        assert!((smile(&layer) - 0.5).abs() < 0.001);
        layer.advance(0.5);
        assert!((smile(&layer) - 0.4).abs() < 0.001);
        curves(&mut layer, &[("relaxed", 0.3)]);
        assert!((smile(&layer) - 0.7).abs() < 0.001);
        assert_eq!(applied(&layer)[8], posed()[8]);
    }

    #[test]
    fn unknown_orders_stay_idle_and_nonfinite_rest_is_neutral() {
        let bytes = rig();
        let mut layer =
            FaceLayer::new(CharacterRig::read(&bytes).unwrap(), TARGETS, Some((REST.0, f32::NAN))).unwrap();
        layer.show(order(1, "missing", 1.0, 1.0));
        layer.show(order(1, "angry", 1.0, 1.0));
        assert!(layer.is_idle());
        layer.show(order(2, "angry", 1.0, 1.0));
        layer.advance(0.5);
        assert!(!layer.is_idle());
        assert!(layer.weights().iter().all(|weight| weight.is_finite()));
        layer.hand_back(0.5);
        layer.advance(0.5);
        assert_eq!(layer.weights(), [0.0; PRESETS]);
    }

    /// M6 A23: a face clip's morphs show in place of the pose's, held at its end; on a blink target it takes the
    /// blink from the graph; on the mouth it gives way to a line; one that moves joints or doesn't fit is refused.
    #[test]
    fn a_face_clip_plays_its_morphs_over_the_pose() {
        let mut layer = layer();
        let wince = face_clip(TARGETS as u32, &[(ANGRY, [0.0, 0.8]), (8, [0.0, 1.0])]);
        layer.set_clip(Some((read(&wince), 0.25))).expect("a face clip");
        let weights = applied(&layer);
        assert!((weights[usize::from(ANGRY)] - 0.4).abs() < 1e-3, "half-way: {}", weights[3]);
        assert!((weights[8] - 0.5).abs() < 1e-3, "in place of the pose's 0.25: {}", weights[8]);
        assert_eq!(weights[usize::from(EYE_CLOSE)], 0.5, "the blink's the graph's");
        assert!(layer.take_moved());
        layer.set_clip(Some((read(&wince), 0.25))).unwrap();
        assert!(!layer.take_moved(), "the same moment moves nothing");
        layer.set_clip(Some((read(&wince), 9.0))).unwrap();
        assert!((applied(&layer)[usize::from(ANGRY)] - 0.8).abs() < 1e-3, "held at its end");

        let shut = face_clip(TARGETS as u32, &[(EYE_CLOSE, [1.0, 1.0]), (MOUTH_A, [1.0, 1.0])]);
        layer.set_clip(Some((read(&shut), 0.0))).unwrap();
        layer.set_mouth(Mouth { visemes: [0.0, 0.0, 0.0, 0.0, 0.5] });
        let weights = applied(&layer);
        assert!((weights[usize::from(EYE_CLOSE)] - 1.0).abs() < 1e-3, "the clip's blink");
        assert!((weights[usize::from(MOUTH_A)] - 0.5).abs() < 1e-3, "its `aa` gives way by half to the line");
        assert!((weights[usize::from(MOUTH_O)] - 0.5).abs() < 1e-3, "which says `oh`");
        // Under a smile, which blends the blink away, the clip's blink goes down as a curve's would.
        let mut smiling = self::layer();
        curves(&mut smiling, &[("happy", 1.0)]);
        smiling.set_clip(Some((read(&shut), 0.0))).unwrap();
        assert_eq!(applied(&smiling)[usize::from(EYE_CLOSE)], 0.0, "the smile's blink override, on the clip");
        smiling.set_clip(None).unwrap();
        curves(&mut smiling, &[("happy", 1.0), ("blink", 1.0)]);
        assert_eq!(applied(&smiling)[usize::from(EYE_CLOSE)], 0.0, "as on a curve");

        layer.set_clip(None).unwrap();
        layer.set_mouth(Mouth::CLOSED);
        assert!(layer.is_idle());
        let other = face_clip(4, &[(1, [0.0, 1.0])]);
        assert_eq!(
            layer.set_clip(Some((read(&other), 0.1))),
            Err(FaceClipError::Mesh { clip: 4, mesh: TARGETS })
        );
        assert!(layer.is_idle(), "a refused clip plays nothing");
        use sapphire_assets::clip::{Clip, PackedRotation, RotationTrack};
        let body = Clip {
            skeleton: Some(sapphire_assets::AssetId::from_bytes([1; 16])),
            joint_count: 1,
            morph_target_count: TARGETS as u32,
            rate: 60,
            rotations: vec![RotationTrack { joint: 0, count: 1, first: 0 }],
            rotation_ticks: vec![0],
            rotation_keys: vec![PackedRotation::encode([0.0, 0.0, 0.0, 1.0])],
            ..Clip::default()
        };
        let body = body.to_cooked().unwrap();
        assert_eq!(layer.set_clip(Some((read(&body), 0.0))), Err(FaceClipError::MovesJoints));
    }

    #[test]
    fn a_name_thats_no_preset_shows_nothing_new() {
        let mut layer = layer();
        layer.show(order(1, "grin", 1.0, 0.0));
        assert_eq!(bits(applied(&layer)), bits(posed()));
        assert_eq!(preset_named(Name::new("blinkLeft")), Some(ExpressionPreset::BlinkLeft));
    }

    /// A custom expression shows by its name as a preset does (M6 A21), and its material binds resolve at the
    /// weight it shows at: none at rest, all at 1, a share between, a binary one snapped at 0.5; the overrides
    /// it carries turn its family down as a preset's do.
    #[test]
    fn custom_expressions_show_their_binds_by_weight() {
        let mut layer = layer();
        assert!(layer.binds().is_empty(), "the rest binds nothing");
        layer.show(order(1, "blush", 0.0, 0.0));
        assert!(layer.binds().is_empty(), "nor an expression at 0");
        layer.show(order(2, "blush", 1.0, 0.0));
        let binds = layer.binds();
        assert_eq!(binds.slots().len(), 1);
        assert_eq!(
            (binds.slots()[0].slot, binds.slots()[0].colors[0]),
            (SKIN, ColorTarget { value: BLUSH, weight: 1.0 })
        );
        // Blended in over a second: a share of the way, on the layer's clock.
        layer.show(order(3, "blush", 0.0, 0.0));
        layer.show(FaceOrder { blend: 1.0, ..order(4, "blush", 1.0, 0.0) });
        layer.advance(0.5);
        assert_eq!(layer.binds().slots()[0].colors[0].weight, 0.5, "halfway, eased");

        // The binary swap: nothing below 0.5, all of it from there.
        layer.show(order(5, "starEyes", 0.49, 0.0));
        assert!(layer.binds().is_empty());
        let weights = applied(&layer);
        assert_eq!(weights[usize::from(EYE_CLOSE)], 0.5, "snapped to 0, it blocks no blink");
        layer.show(order(6, "starEyes", 0.5, 0.0));
        let eyes = layer.binds().slots()[0];
        assert_eq!(
            (eyes.slot, eyes.uv_scale, eyes.uv_offset, eyes.uv_weight),
            (EYES, [0.5; 2], [0.5, 0.0], 1.0)
        );
        assert_eq!(applied(&layer)[usize::from(EYE_CLOSE)], 0.0, "shown, its block shuts the blink");

        // Two at once on a face curve each: both slots.
        layer.set_curves([(Name::new("blush"), 0.25), (Name::new("starEyes"), 1.0)]);
        let both = layer.binds();
        assert_eq!(both.slots().len(), 2);
        assert!(both.slots().iter().any(|slot| slot.slot == SKIN && slot.colors[0].weight == 0.25));
        layer.set_curves([]);
        layer.hand_back(0.0);
        assert!(layer.binds().is_empty(), "handed back to the rest");
    }

    #[test]
    fn a_rig_with_no_presets_has_no_face() {
        let bytes = CharacterRig::default().to_cooked().unwrap();
        assert!(FaceLayer::new(CharacterRig::read(&bytes).unwrap(), 4, None).is_none());
    }
}
