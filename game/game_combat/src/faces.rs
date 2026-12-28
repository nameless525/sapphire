//! Fighters' faces on a fight's stage (M5 C5): what each fighter's face layer (`sapphire_anim::FaceLayer`) is
//! asked to show each frame, and the real seconds it moves by.
//!
//! A timeline's face key for the fighter's role comes first; past it, the face a conversation's line set for
//! that role, held until a later line sets it again or the conversation ends; past both, the fighter's own
//! resting face, which it blends back to. The faces run on real time, held by a pause and not by a cutscene
//! or a conversation that holds the simulation, so a face changes while the fight stands still. None of this
//! reaches the simulation: a fighter's morphs are drawn with its face over them, and its pose's own stay the
//! simulation's.
//!
//! A voiced line moves one face's mouth (M5 C6): the role its `mouth` names gets the voice's cooked mouth
//! curve, read where the audio system says the voice has got to. A pause holds the voice and so the mouth; a
//! line cut by the next, or by the conversation's end, shuts it, as does a voice that has run out.

use std::sync::Arc;

use sapphire_anim::{FaceLayer, FaceOrder, Mouth};
use sapphire_core::Name;
use sapphire_dialogue::{Dialogue, DialogueView};
use sapphire_sequencer::FaceCue;
use sapphire_stage::audio::Said;
use sapphire_timeline::DEFAULT_FACE_BLEND;

/// Set in a timeline's orders' keys, and in a conversation's, so that no key of one is ever the other's.
const FROM_TIMELINE: u64 = 1 << 63;
const FROM_DIALOGUE: u64 = 1 << 62;

/// What a timeline's face key asks, for the `generation`th timeline the stage has shown: a timeline played
/// again starts its faces again.
pub(crate) fn timeline_order(generation: u32, cue: FaceCue) -> FaceOrder {
    FaceOrder {
        key: FROM_TIMELINE | (u64::from(generation) << 32) | u64::from(cue.key),
        expression: cue.expression,
        weight: cue.weight,
        blend: cue.blend,
        since: cue.since,
    }
}

/// Photo mode's hold on the player's face (M6 W18): over every other order while it holds, then let go once.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum HeldFace {
    #[default]
    None,
    Hold(FaceOrder),
    /// Let go on the next frame the face is driven: what's under it shows at once, with no blend, since photo
    /// mode stands in a pause, where a face's time doesn't move.
    Release,
}

/// [`drive`] with photo mode's `held` over `order`: a hold shows at once, and a release puts back `order`, or the
/// rest, at once.
pub(crate) fn drive_held(face: &mut FaceLayer, dt: f32, held: HeldFace, order: Option<FaceOrder>) {
    match held {
        HeldFace::None => drive(face, dt, order),
        HeldFace::Hold(held) => drive(face, dt, Some(held)),
        HeldFace::Release => {
            face.advance(dt);
            match order {
                Some(order) => face.show(FaceOrder { blend: 0.0, ..order }),
                None => face.hand_back(0.0),
            }
        }
    }
}

/// Moves `face` on by `dt` real seconds and asks it for `order`, or back to rest with none.
pub(crate) fn drive(face: &mut FaceLayer, dt: f32, order: Option<FaceOrder>) {
    face.advance(dt);
    match order {
        Some(order) => face.show(order),
        None => face.hand_back(DEFAULT_FACE_BLEND),
    }
}

/// The faces the open conversation's lines have set, by role, and whose mouth the line shown moves.
#[derive(Clone, Debug, Default)]
pub(crate) struct DialogueFaces {
    held: Vec<(Name, FaceOrder)>,
    first_line: Option<u64>,
    /// The line they were last followed at, by the runner's count of lines shown.
    line: Option<u64>,
    /// The role the line shown names for its voice's mouth (M5 C6), and that line, by the same count.
    mouth: Option<(Name, u64)>,
}

impl DialogueFaces {
    /// Reserve for the largest conversation before its first frame. Visiting a line more than once
    /// replaces existing roles, so the total face count across its branches is an upper bound.
    pub(crate) fn prepare(&mut self, dialogues: &[Arc<Dialogue>]) {
        self.clear();
        self.held.reserve(
            dialogues
                .iter()
                .map(|dialogue| {
                    dialogue
                        .presentation
                        .nodes
                        .iter()
                        .filter_map(|node| node.say.as_ref())
                        .map(|say| say.faces.len())
                        .sum::<usize>()
                })
                .max()
                .unwrap_or(0),
        );
    }

    fn clear(&mut self) {
        self.held.clear();
        self.first_line = None;
        self.line = None;
        self.mouth = None;
    }

    pub(crate) fn begin(&mut self, first_line: Option<u64>) {
        if self.first_line != first_line {
            self.clear();
            self.first_line = first_line;
        }
    }

    /// Follows the conversation: a new line's faces take their roles' places, and with none open every face is
    /// let go. Allocates nothing.
    pub(crate) fn follow(&mut self, view: Option<&DialogueView<'_>>, lines_shown: u64) {
        let Some(view) = view else {
            self.clear();
            return;
        };
        if self.line == Some(lines_shown) {
            return;
        }
        self.line = Some(lines_shown);
        self.mouth = view.mouth.map(|role| (Name::from_u64(role), lines_shown));
        for (index, face) in view.faces.iter().enumerate() {
            let role = Name::from_u64(face.role);
            let order = FaceOrder {
                key: FROM_DIALOGUE | ((lines_shown << 3 | index as u64) & !(FROM_TIMELINE | FROM_DIALOGUE)),
                expression: Name::from_u64(face.expression),
                weight: face.weight,
                blend: face.blend,
                since: 0.0,
            };
            if let Some((_, current)) = self.held.iter_mut().find(|(held, _)| *held == role) {
                *current = order;
            } else {
                self.held.push((role, order));
            }
        }
    }

    /// The faces held, with their roles.
    pub(crate) fn held(&self) -> impl Iterator<Item = (Name, FaceOrder)> + '_ {
        self.held.iter().copied()
    }

    /// The role whose mouth moves, and how (M5 C6): the line shown's role, with `said`'s mouth if the voice
    /// speaking is that line's, and shut if it isn't, or there's none, as before it starts, after it ends, or
    /// with no audio device. Every other face's mouth is shut.
    pub(crate) fn mouth(&self, said: Option<Said>) -> Option<(Name, Mouth)> {
        let (role, line) = self.mouth?;
        let mouth =
            said.filter(|said| said.serial == line).map_or(Mouth::CLOSED, |said| Mouth::said(said.mouth));
        Some((role, mouth))
    }
}

#[cfg(test)]
mod tests {
    use sapphire_dialogue::CookedFace;

    use super::*;

    fn view(faces: &[CookedFace]) -> DialogueView<'_> {
        DialogueView { speaker: "", line: "", vo: None, faces, mouth: None, choices: [None; 4], next: true }
    }

    fn face(role: &str, expression: &str) -> CookedFace {
        CookedFace {
            role: Name::new(role).as_u64(),
            expression: Name::new(expression).as_u64(),
            weight: 1.0,
            blend: 0.2,
        }
    }

    #[test]
    fn photo_modes_face_shows_and_lets_go_at_once_in_a_pause() {
        use sapphire_assets::rig::{
            CharacterRig, Expression, ExpressionOverride, ExpressionPreset, MorphTargetWeight,
        };
        let expression = |name: &str, preset, target| Expression {
            name: name.to_owned(),
            preset: Some(preset),
            binary: false,
            override_blink: ExpressionOverride::None,
            override_look_at: ExpressionOverride::None,
            override_mouth: ExpressionOverride::None,
            morph_targets: vec![MorphTargetWeight { target, weight: 1.0 }],
            material_colors: Vec::new(),
            texture_transforms: Vec::new(),
        };
        let rig = CharacterRig {
            morph_target_count: 2,
            expressions: vec![
                expression("happy", ExpressionPreset::Happy, 0),
                expression("surprised", ExpressionPreset::Surprised, 1),
            ],
            ..CharacterRig::default()
        };
        let rig = rig.to_cooked().expect("cooked");
        let mut face = FaceLayer::new(CharacterRig::read(&rig).expect("a rig"), 2, None).expect("a face");
        let held = |name: &str| FaceOrder {
            key: 1 << 61 | (Name::new(name).as_u64() >> 3),
            expression: Name::new(name),
            weight: 1.0,
            blend: 0.0,
            since: 0.0,
        };
        let line = FaceOrder { key: FROM_DIALOGUE | 7, blend: 0.2, ..held("surprised") };
        let weight = |face: &FaceLayer, shown: ExpressionPreset| face.weights()[shown as usize];
        // The fight paused: no face's time moves (`face_dt` is 0) all the while.
        drive_held(&mut face, 0.0, HeldFace::Hold(held("happy")), None);
        assert_eq!(weight(&face, ExpressionPreset::Happy), 1.0, "held at once");
        // Stepped round to "her own": the rest, at once.
        drive_held(&mut face, 0.0, HeldFace::Release, None);
        assert!(face.weights().iter().all(|&weight| weight == 0.0), "her own face, the next frame");
        drive_held(&mut face, 0.0, HeldFace::None, None);
        assert!(face.weights().iter().all(|&weight| weight == 0.0), "and it stays");
        // Held over a line's face, then left: the line's, at once, though the line blends.
        drive_held(&mut face, 0.0, HeldFace::Hold(held("happy")), Some(line));
        assert_eq!(weight(&face, ExpressionPreset::Happy), 1.0);
        drive_held(&mut face, 0.0, HeldFace::Release, Some(line));
        assert_eq!(
            (weight(&face, ExpressionPreset::Happy), weight(&face, ExpressionPreset::Surprised)),
            (0.0, 1.0),
            "the line's face"
        );
        drive_held(&mut face, 0.0, HeldFace::None, Some(line));
        assert_eq!(weight(&face, ExpressionPreset::Surprised), 1.0);
    }

    #[test]
    fn a_lines_faces_hold_until_another_line_sets_that_role_or_it_ends() {
        let mut faces = DialogueFaces::default();
        let first = [face("hero", "happy"), face("foe", "angry")];
        faces.follow(Some(&view(&first)), 1);
        let held: Vec<_> = faces.held().collect();
        assert_eq!(held.len(), 2);
        let hero_key = held[0].1.key;
        // A line with no faces keeps them, and the same line again is nothing new.
        faces.follow(Some(&view(&[])), 2);
        faces.follow(Some(&view(&first)), 2);
        assert_eq!(faces.held().count(), 2);
        assert_eq!(faces.held().next().unwrap().1.key, hero_key);
        // A later line sets the hero's again, with a new key: a new blend.
        faces.follow(Some(&view(&[face("hero", "sad")])), 3);
        let hero = faces.held().find(|(role, _)| *role == Name::new("hero")).unwrap().1;
        assert_eq!(hero.expression, Name::new("sad"));
        assert_ne!(hero.key, hero_key);
        assert_eq!(faces.held().count(), 2);
        faces.follow(None, 3);
        assert_eq!(faces.held().count(), 0);
    }

    #[test]
    fn every_role_holds_until_a_new_conversation_opens() {
        let mut faces = DialogueFaces::default();
        faces.begin(Some(1));
        faces.follow(Some(&view(&[face("a", "sad"), face("b", "sad"), face("c", "sad")])), 1);
        faces.begin(Some(1));
        faces.follow(Some(&view(&[face("hero", "happy"), face("boss", "angry")])), 2);
        assert_eq!(faces.held().count(), 5);
        faces.begin(Some(3));
        faces.follow(Some(&view(&[face("guide", "sad")])), 3);
        assert_eq!(faces.held().map(|(name, _)| name).collect::<Vec<_>>(), [Name::new("guide")]);
    }

    /// M5 C6: the mouth is the line shown's, and only its own voice's opens it.
    #[test]
    fn a_lines_voice_moves_only_its_roles_mouth_and_only_its_own() {
        use sapphire_assets::mouth::MouthSample;
        let open = MouthSample { open: 1.0, visemes: [0.8, 0.0, 0.0, 0.0, 0.2] };
        let said = |serial| Some(Said { serial, mouth: open });
        let mut faces = DialogueFaces::default();
        let voiced = |mouth| DialogueView { mouth, ..view(&[]) };
        faces.follow(Some(&voiced(Some(Name::new("foe").as_u64()))), 1);
        assert_eq!(faces.mouth(said(1)), Some((Name::new("foe"), Mouth::said(open))));
        // The line before's voice, a voice that's ended, or none: shut.
        for heard in [said(0), None] {
            assert_eq!(faces.mouth(heard), Some((Name::new("foe"), Mouth::CLOSED)));
        }
        // A line that names no mouth, or a conversation's end, moves none.
        faces.follow(Some(&voiced(None)), 2);
        assert_eq!(faces.mouth(said(2)), None);
        faces.follow(Some(&voiced(Some(Name::new("foe").as_u64()))), 3);
        faces.follow(None, 3);
        assert_eq!(faces.mouth(said(3)), None);
    }

    #[test]
    fn a_timelines_keys_are_apart_from_a_conversations_and_from_another_runs() {
        let cue = FaceCue { expression: Name::new("happy"), weight: 1.0, blend: 0.2, key: 1, since: 0.0 };
        let (one, two) = (timeline_order(1, cue), timeline_order(2, cue));
        assert_ne!(one.key, two.key);
        let mut faces = DialogueFaces::default();
        faces.follow(Some(&view(&[face("hero", "happy")])), 1);
        let said = faces.held().next().unwrap().1;
        assert!(said.key != one.key && said.key & FROM_TIMELINE == 0 && one.key & FROM_DIALOGUE == 0);
    }
}
