//! What a body profile's cook says of its fit, `<name>.physique.report.json` beside the profile: how much of the
//! skin the capsules hold and how near they lie to it, which anchors had to look for theirs or lie off their
//! capsules, which palms had to be guessed, which limits the kind's clips pushed out, and which clip turns a joint
//! further than a body goes. It is for whoever tunes the body's document. Nothing else reads it, and no pack holds it.

use std::collections::BTreeMap;

use sapphire_body::{ANCHORS, FitSource, SegmentId};
use serde::Serialize;

use super::Made;
use super::anchors::{Found, touches};
use super::fit::{Coverage, Fitted};
use super::limits::{ACROBAT, Limit, Part, Widened};

/// The share of the skin's vertices a body's capsules are to hold, but for its hands: one round capsule can't be
/// both as wide and as thin as a palm.
pub const LEAST_INSIDE: f64 = 0.9;
/// How far the middle vertex is to be from its capsules, at most.
pub const MOST_MEDIAN: f64 = 0.005;
/// How far from its capsule an anchor lies before the report names it: one that a body stands or holds on, and
/// another.
const FAR: [f64; 2] = [0.01, 0.014];
/// How far apart a left and a right anchor lay before the report names them.
const APART: f64 = 0.01;
/// How far off its forearm's line a hand may rest before the report names it. A wrist's limits start where it rests,
/// and widen to `ACROBAT` past what a healthy one does from straight. Where it rests further off than that, a healthy
/// wrist can go past the widest its limit gets. The arm's roll is right all the same: it's about the forearm's length.
const BENT: f64 = ACROBAT;
/// The segments that have a palm's side.
const ARMS: [SegmentId; 6] = [
    SegmentId::LeftUpperArm,
    SegmentId::RightUpperArm,
    SegmentId::LeftForearm,
    SegmentId::RightForearm,
    SegmentId::LeftHand,
    SegmentId::RightHand,
];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    fit: FitSource,
    /// Whether 90% of the skin's vertices are inside, the hands' left out.
    holds_skin: bool,
    /// Whether the middle vertex is within 5 mm of the surface.
    lies_on_skin: bool,
    skin: Held,
    skin_without_hands: Held,
    /// How many of the mesh's vertices aren't the body's: hair, eyes, and what the document says.
    left_out: usize,
    segments: BTreeMap<String, Held>,
    /// Anchors whose ray missed, so that they are on the nearest vertex or on the capsule itself.
    anchors_missed: Vec<&'static str>,
    /// Anchors far off their capsules ([`FAR`]), in millimetres: outside above zero.
    anchors_far_mm: BTreeMap<&'static str, f64>,
    /// Left anchors that lay over 10 mm from their right ones before the two were averaged.
    anchors_uneven_mm: BTreeMap<&'static str, f64>,
    /// The parts of an arm that rest pointing ahead or back, so that their palm was taken to be underneath: a hand's
    /// capsule and anchors and its wrist's limits go by it.
    palms_guessed: Vec<SegmentId>,
    /// Hands that rest further off their forearm's line than [`BENT`], in degrees.
    hands_bent: BTreeMap<String, f64>,
    clips: usize,
    /// Limits that a clip goes past, by segment.
    limits: BTreeMap<String, Passed>,
    /// Where clips turn a joint further than a body goes, so no limit follows them: each clip's worst.
    clips_past_limits: Vec<TooFar>,
}

/// How well capsules hold some of the skin.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
struct Held {
    vertices: usize,
    inside_percent: f64,
    median_mm: f64,
    /// The same of its area, which a mesh's crowded corners don't weigh on.
    area_inside_percent: f64,
    area_median_mm: f64,
}

/// A limit that clips go past, in degrees: a swing's four bounds and a twist's two, which of a hand are the whole
/// turn's, or a hinge's bend, how far it strays sideways, and its turn.
#[derive(Clone, Debug, PartialEq, Serialize)]
struct Passed {
    /// The document or the ragdoll's set it, so it stays. The ragdoll's sets a hinge's bend alone, and its turn may
    /// still widen.
    locked: bool,
    from: Vec<f64>,
    reached: Vec<f64>,
    to: Vec<f64>,
}

/// A clip's furthest turn of a joint past any limit, in degrees.
#[derive(Clone, Debug, PartialEq, Serialize)]
struct TooFar {
    joint: String,
    clip: String,
    tick: u16,
    part: &'static str,
    /// Past a half turn where the bound it's nearest to is on round through one.
    angle: f64,
    limit: f64,
}

/// To a hundredth, so that a reader can compare two.
fn round(value: f64) -> f64 {
    let hundredths = (value * 100.0).round() / 100.0;
    // Not a negative zero.
    hundredths + 0.0
}

impl Held {
    fn of(fitted: &Fitted) -> Self {
        let percent = |coverage: &Coverage| round(coverage.share() * 100.0);
        let millimetres = |coverage: &Coverage| round(coverage.median * 1e3);
        Self {
            vertices: fitted.vertices.points,
            inside_percent: percent(&fitted.vertices),
            median_mm: millimetres(&fitted.vertices),
            area_inside_percent: percent(&fitted.area),
            area_median_mm: millimetres(&fitted.area),
        }
    }
}

impl Report {
    /// Of `made`, whose limits the clips named `clips` widened.
    pub fn of(made: &Made, clips: &[&str]) -> Self {
        let whole = Fitted::of(&made.skin, SegmentId::ALL, &made.capsules);
        let handless: Vec<SegmentId> = SegmentId::ALL.iter().copied().filter(|&id| !id.is_hand()).collect();
        let handless = Fitted::of(&made.skin, &handless, &made.capsules);
        let anchors = || ANCHORS.into_iter().zip(&made.places);
        let far = |anchor: usize, value: f64| {
            (value.abs() > FAR[usize::from(!touches(anchor))]).then(|| round(value * 1e3))
        };
        Self {
            fit: made.physique.fit,
            holds_skin: handless.vertices.share() >= LEAST_INSIDE,
            lies_on_skin: handless.vertices.points > 0 && handless.vertices.median <= MOST_MEDIAN,
            skin: Held::of(&whole),
            skin_without_hands: Held::of(&handless),
            left_out: made.skin.left_out,
            segments: SegmentId::ALL
                .iter()
                .map(|&id| (id, Fitted::of(&made.skin, &[id], &made.capsules)))
                .filter(|(_, fitted)| fitted.vertices.points > 0)
                .map(|(id, fitted)| (format!("{id:?}"), Held::of(&fitted)))
                .collect(),
            anchors_missed: anchors()
                .filter(|(_, place)| matches!(place.found, Found::Nearest | Found::Capsule))
                .map(|(name, _)| name)
                .collect(),
            anchors_far_mm: anchors()
                .enumerate()
                .filter_map(|(anchor, (name, place))| Some((name, far(anchor, place.offset)?)))
                .collect(),
            anchors_uneven_mm: anchors()
                .filter(|(name, place)| name.ends_with("_l") && place.apart > APART)
                .map(|(name, place)| (name, round(place.apart * 1e3)))
                .collect(),
            palms_guessed: ARMS.into_iter().filter(|&id| made.body.palm_is_guessed(id)).collect(),
            hands_bent: [SegmentId::LeftHand, SegmentId::RightHand]
                .into_iter()
                .filter_map(|id| Some((id, made.skin.hand_bends(&made.body, id)?)))
                .filter(|&(_, bends)| bends > BENT)
                .map(|(id, bends)| (format!("{id:?}"), round(bends.to_degrees())))
                .collect(),
            clips: clips.len(),
            limits: SegmentId::ALL
                .iter()
                .zip(&made.limits)
                .filter(|(_, limit)| limit.passed())
                .map(|(id, limit)| (format!("{id:?}"), Passed::of(limit)))
                .collect(),
            clips_past_limits: SegmentId::ALL
                .iter()
                .zip(&made.limits)
                .flat_map(|(id, limit)| limit.past.iter().map(move |past| (id, past)))
                .map(|(id, past)| TooFar {
                    joint: format!("{id:?}"),
                    clip: clips[past.clip].to_owned(),
                    tick: past.tick,
                    part: match past.part {
                        Part::Swing => "swing",
                        Part::Twist => "twist",
                        Part::WholeTurn => "whole turn",
                        Part::Bend => "bend",
                        Part::Sideways => "sideways",
                        Part::Turn => "turn",
                    },
                    angle: round(past.angle.to_degrees()),
                    limit: round(past.most.to_degrees()),
                })
                .collect(),
        }
    }

    /// As its file holds it.
    pub fn to_json(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).expect("a report of numbers and names");
        text.push('\n');
        text
    }

    /// What the cook says of a body whose capsules hold too little of its skin, or whose hands rest bent, if it is
    /// one. How near its capsules lie to its skin is the report's alone: on a mesh of clothes and armour a round
    /// capsule seldom gets that near.
    pub fn note(&self) -> Option<String> {
        if self.fit == FitSource::RigOnly {
            return Some(
                "its body profile has the skeleton's proportions alone: its mesh has too little skin".into(),
            );
        }
        let mut notes = Vec::new();
        if !self.holds_skin {
            notes.push(format!(
                "its body profile's capsules hold {} % of its skin's vertices but for the hands', where a body aims at 90 %",
                self.skin_without_hands.inside_percent
            ));
        }
        for (hand, bends) in &self.hands_bent {
            notes.push(format!(
                "its {hand} rests {bends}° off its forearm's line, where its wrist's limits start: they want one that rests straight"
            ));
        }
        (!notes.is_empty()).then(|| notes.join("; "))
    }
}

impl Passed {
    fn of(limit: &Widened) -> Self {
        let degrees =
            |values: &[f64]| values.iter().map(|value| round(value.to_degrees())).collect::<Vec<_>>();
        let numbers = |limit: &Limit| match limit {
            Limit::Swing { swing, twist, .. } => degrees(&[&swing[..], &twist[..]].concat()),
            Limit::Hinge { range, slack, turn, .. } => {
                degrees(&[range[0], range[1], *slack, turn[0], turn[1]])
            }
            Limit::Free => Vec::new(),
        };
        let reach = &limit.reach;
        let reached = match limit.seed {
            Limit::Swing { .. } => degrees(&[&reach.swing[..], &reach.twist[..]].concat()),
            Limit::Hinge { .. } => {
                let [least, most, one, other] = reach.swing;
                degrees(&[least, most, other.max(-one), reach.twist[0], reach.twist[1]])
            }
            Limit::Free => Vec::new(),
        };
        Self {
            locked: limit.bound.locked,
            from: numbers(&limit.seed),
            reached,
            to: numbers(&limit.bound.limit),
        }
    }
}
