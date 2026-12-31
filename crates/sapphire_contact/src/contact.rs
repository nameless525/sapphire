//! One contact: what touches what, how, and how firmly.

use std::ops::BitOr;

use sapphire_body::AnchorId;
use sapphire_math::Vec3;
use thiserror::Error;

use crate::keys::{ContactId, MemberKey, PatchId, PropAnchorId, PropKey};
use crate::load::ContactLoad;

/// Which way a contact with the world looks for its surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ProbeDir {
    /// Straight down: a foot on whatever floor is there.
    Down,
    /// Out along the other end's surface normal: a palm on the wall it faces.
    AlongNormal,
    /// Along a unit vector in the group's frame.
    Dir(Vec3),
}

/// One of the two things a contact joins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ContactEnd {
    /// A point on a member's body.
    Anchor { member: MemberKey, anchor: AnchorId },
    /// Somewhere on a prop's flat patch: at `uv`, or wherever the other end comes nearest.
    PropPatch { prop: PropKey, patch: PatchId, uv: Option<[f32; 2]> },
    /// A named point on a prop.
    PropAnchor { prop: PropKey, anchor: PropAnchorId },
    /// The first surface of the world along `dir`, within `reach` metres.
    World { dir: ProbeDir, reach: f32 },
}

/// What an end is, without where on it: two contacts between the same things are the same contact asked for
/// twice, however far each reaches. Compared as whole numbers, so any two ends have one order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct EndIdentity([u32; 5]);

/// The body or prop an end is on, or the world.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Owner {
    Member(MemberKey),
    Prop(PropKey),
    World,
}

impl ContactEnd {
    pub(crate) fn identity(&self) -> EndIdentity {
        EndIdentity(match *self {
            Self::Anchor { member, anchor } => {
                [0, member.slot() as u32, member.generation(), anchor.number().into(), 0]
            }
            Self::PropPatch { prop, patch, .. } => {
                [1, prop.slot() as u32, prop.generation(), patch.number().into(), 0]
            }
            Self::PropAnchor { prop, anchor } => {
                [2, prop.slot() as u32, prop.generation(), anchor.number().into(), 0]
            }
            Self::World { dir: ProbeDir::Down, .. } => [3, 0, 0, 0, 0],
            Self::World { dir: ProbeDir::AlongNormal, .. } => [3, 1, 0, 0, 0],
            Self::World { dir: ProbeDir::Dir(dir), .. } => {
                [3, 2, dir.x.to_bits(), dir.y.to_bits(), dir.z.to_bits()]
            }
        })
    }

    pub(crate) const fn owner(&self) -> Owner {
        match *self {
            Self::Anchor { member, .. } => Owner::Member(member),
            Self::PropPatch { prop, .. } | Self::PropAnchor { prop, .. } => Owner::Prop(prop),
            Self::World { .. } => Owner::World,
        }
    }

    /// The end with each number checked and each zero positive, so equal ends are equal bit for bit.
    fn checked(self) -> Result<Self, ContactError> {
        let number = |value: f32| if value.is_finite() { Ok(value + 0.0) } else { Err(ContactError::End) };
        Ok(match self {
            Self::PropPatch { prop, patch, uv: Some([u, v]) } => {
                Self::PropPatch { prop, patch, uv: Some([number(u)?, number(v)?]) }
            }
            Self::World { dir, reach } => {
                let dir = match dir {
                    ProbeDir::Dir(dir) if !(dir.is_finite() && dir.is_normalized()) => {
                        return Err(ContactError::End);
                    }
                    // Straight down has one name.
                    ProbeDir::Dir(dir) if dir == Vec3::NEG_Y => ProbeDir::Down,
                    ProbeDir::Dir(dir) => ProbeDir::Dir(dir + Vec3::ZERO),
                    ProbeDir::Down | ProbeDir::AlongNormal => dir,
                };
                if number(reach)? <= 0.0 {
                    return Err(ContactError::End);
                }
                Self::World { dir, reach }
            }
            Self::Anchor { .. } | Self::PropPatch { uv: None, .. } | Self::PropAnchor { .. } => self,
        })
    }
}

/// What a contact does, in the order a group keeps its contacts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ContactKind {
    /// Rests on something: held at the gap, and never through it.
    Support,
    /// Holds something, from both sides.
    Grip,
    /// Lies against something and may slide.
    Touch,
    /// Only keeps two things apart.
    KeepOut,
}

/// One of a contact's two ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Endpoint {
    A,
    B,
}

/// Declares an enum stored as its place in the list, with the check for a stored byte.
macro_rules! tagged {
    ($(#[$doc:meta])* $name:ident, $what:literal { $($(#[$variant_doc:meta])* $variant:ident,)* }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[repr(u8)]
        pub enum $name { $($(#[$variant_doc])* $variant,)* }

        impl $name {
            /// Every value, each at the place its byte names.
            pub const ALL: [Self; [$(Self::$variant),*].len()] = [$(Self::$variant),*];
        }

        impl TryFrom<u8> for $name {
            type Error = UnknownTag;

            /// The value a stored byte names (`value as u8` is the way back).
            fn try_from(tag: u8) -> Result<Self, UnknownTag> {
                Self::ALL.get(usize::from(tag)).copied().ok_or(UnknownTag { what: $what, tag })
            }
        }
    };
}

/// A stored byte that names no value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error("{tag} is no {what}")]
pub struct UnknownTag {
    what: &'static str,
    tag: u8,
}

tagged! {
    /// How a member holds its whole body, which picks how firmly each part answers a push. Stored as a byte, so
    /// the order never changes.
    PostureClass, "posture" {
        Standing,
        BentOver,
        Kneeling,
        AllFours,
        Seated,
        Straddling,
        Supine,
        Prone,
        SideLying,
        Carried,
    }
}

tagged! {
    /// How the thing at one end of a contact is held up by it. Stored as a byte, so the order never changes.
    SupportMode, "support mode" {
        /// Not held up by this contact.
        Free,
        Grounded,
        Braced,
        /// Resting on something that gives, such as a bed.
        SoftPatch,
        HeldByPartner,
        /// Leaning on a wall. The feet may be grounded by contacts of their own.
        WallBraced,
        Bound,
    }
}

/// What a contact asks for besides its kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ContactFlags(u8);

impl ContactFlags {
    pub const NONE: Self = Self(0);
    /// Holds the point it first touched, with no sliding.
    pub const PIN_TANGENT: Self = Self(1);
    /// Turns the acting part to face the surface.
    pub const ALIGN_NORMAL: Self = Self(1 << 1);
    /// Matches the target's whole orientation.
    pub const ALIGN_FRAME: Self = Self(1 << 2);
    /// Not optional: a tick whose other mandatory contacts contradict it, or leave it no room, is refused.
    pub const REQUIRED: Self = Self(1 << 3);
    /// Carries its member's weight. Only a support may, and it's as mandatory as [`Self::REQUIRED`].
    pub const LOAD_BEARING: Self = Self(1 << 4);

    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Those that say how exactly the acting part is held, and so what that costs a solver.
    const EXACT: Self = Self(Self::PIN_TANGENT.0 | Self::ALIGN_NORMAL.0 | Self::ALIGN_FRAME.0);

    /// These but for the `others`.
    pub(crate) const fn without(self, others: Self) -> Self {
        Self(self.0 & !others.0)
    }
}

impl BitOr for ContactFlags {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// When a grip lets go by force. Fixed for as long as the grip lasts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BreakRule {
    force: f32,
    ticks: u8,
    hint: Option<f32>,
}

impl BreakRule {
    /// A grip that breaks after `ticks` (1 or 2) ticks in a row over `force` newtons, or, where no force is
    /// measured, over the posing solver's own unitless `hint` when there is one.
    pub fn new(force: f32, ticks: u8, hint: Option<f32>) -> Result<Self, ContactError> {
        let positive = |value: f32| value.is_finite() && value > 0.0;
        if positive(force) && (1..=2).contains(&ticks) && hint.is_none_or(positive) {
            Ok(Self { force, ticks, hint })
        } else {
            Err(ContactError::BreakRule)
        }
    }

    #[must_use]
    pub const fn force(self) -> f32 {
        self.force
    }

    #[must_use]
    pub const fn ticks(self) -> u8 {
        self.ticks
    }

    #[must_use]
    pub const fn hint(self) -> Option<f32> {
        self.hint
    }
}

/// A contact as it's written down. [`Contact::new`] checks it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContactSpec {
    pub id: ContactId,
    /// Which use of the number this is. Each new acquisition takes a higher one.
    pub generation: u32,
    pub a: ContactEnd,
    pub b: ContactEnd,
    pub kind: ContactKind,
    /// The end that acts: the foot of a support, the hand of a grip. It must be on a body. A support and a grip
    /// have one, a touch may, and a keep-out, which moves neither side in particular, doesn't.
    pub effector_end: Option<Endpoint>,
    /// How `a` and `b` are held up by this contact.
    pub support_modes: [SupportMode; 2],
    /// The distance to hold between the two skins, in metres. Negative presses them together.
    pub gap: f32,
    /// How far off the gap still counts as met, in metres.
    pub tolerance: f32,
    /// How far a touch may slide, in metres.
    pub slide: f32,
    /// How firmly it's wanted. What it has is [`crate::Row::weight`].
    pub weight: ContactLoad,
    /// Higher wins, among contacts from the same [`crate::Source`].
    pub priority: u8,
    pub flags: ContactFlags,
    /// For a grip that force can break.
    pub breaks: Option<BreakRule>,
}

/// A contact that makes sense, written one way: whichever end was given as `a`, equal contacts come out equal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact(ContactSpec);

impl Contact {
    /// Checks a contact and puts its ends in order. When they swap, the acting end and the support modes go with
    /// them, so nothing about who acts on whom changes.
    pub fn new(mut spec: ContactSpec) -> Result<Self, ContactError> {
        spec.a = spec.a.checked()?;
        spec.b = spec.b.checked()?;
        // Adding zero turns -0.0 into 0.0, so equal contacts are equal bit for bit.
        spec.gap += 0.0;
        spec.tolerance += 0.0;
        spec.slide += 0.0;
        let length = |value: f32| value.is_finite() && value >= 0.0;
        if !(spec.gap.is_finite() && length(spec.tolerance) && length(spec.slide)) {
            return Err(ContactError::Length);
        }
        let (a, b) = (spec.a.identity(), spec.b.identity());
        if a == b {
            return Err(ContactError::SameEnds);
        }
        let on_a_body = |end: &ContactEnd| matches!(end, ContactEnd::Anchor { .. });
        if !on_a_body(&spec.a) && !on_a_body(&spec.b) {
            return Err(ContactError::NoBody);
        }
        let acting = spec.effector_end.map(|end| match end {
            Endpoint::A => &spec.a,
            Endpoint::B => &spec.b,
        });
        let fits = match spec.kind {
            ContactKind::Support | ContactKind::Grip => acting.is_some_and(on_a_body),
            ContactKind::Touch => acting.is_none_or(on_a_body),
            ContactKind::KeepOut => acting.is_none(),
        };
        if !fits {
            return Err(ContactError::Effector(spec.kind));
        }
        if spec.flags.contains(ContactFlags::LOAD_BEARING) && spec.kind != ContactKind::Support {
            return Err(ContactError::LoadBearing(spec.kind));
        }
        if spec.breaks.is_some() && spec.kind != ContactKind::Grip {
            return Err(ContactError::Breaks(spec.kind));
        }
        if b < a {
            std::mem::swap(&mut spec.a, &mut spec.b);
            spec.support_modes.reverse();
            spec.effector_end = spec.effector_end.map(|end| match end {
                Endpoint::A => Endpoint::B,
                Endpoint::B => Endpoint::A,
            });
        }
        Ok(Self(spec))
    }

    /// The contact as it was written down, with its ends in order. To change one, copy this, change it and check
    /// it again.
    #[must_use]
    pub const fn spec(&self) -> &ContactSpec {
        &self.0
    }

    /// The acting end, and what it holds or rests on, for a contact that has one.
    pub(crate) fn acting_and_target(&self) -> Option<[ContactEnd; 2]> {
        Some(match self.0.effector_end? {
            Endpoint::A => [self.0.a, self.0.b],
            Endpoint::B => [self.0.b, self.0.a],
        })
    }

    /// Whether both contacts are between the same two things.
    pub(crate) fn joins_the_same(&self, other: &Self) -> bool {
        let ends = |spec: &ContactSpec| [spec.a.identity(), spec.b.identity()];
        ends(&self.0) == ends(&other.0)
    }

    /// Whether `other` is this contact over again, however firm or exact: between the same things, of one kind.
    pub(crate) fn is_the_same_job_as(&self, other: &Self) -> bool {
        self.joins_the_same(other) && self.0.kind == other.0.kind
    }

    /// The same contact with another weight, and other flags, which must be of contacts of its kind.
    pub(crate) fn with(mut self, weight: ContactLoad, flags: ContactFlags) -> Self {
        (self.0.weight, self.0.flags) = (weight, flags);
        self
    }

    /// How far it may slide, which is nowhere if it's pinned.
    pub(crate) fn slides(&self) -> f32 {
        if self.0.flags.contains(ContactFlags::PIN_TANGENT) { 0.0 } else { self.0.slide }
    }

    /// The same contact, pinned by nothing, with another slide.
    pub(crate) fn free_to_slide(mut self, slide: f32) -> Self {
        (self.0.flags, self.0.slide) = (self.0.flags.without(ContactFlags::PIN_TANGENT), slide);
        self
    }

    /// The same contact, turned and pinned or free to slide as `other` is.
    pub(crate) fn as_exact_as(mut self, other: &Self) -> Self {
        let exact = ContactFlags(other.0.flags.0 & ContactFlags::EXACT.0);
        self.0.flags = self.0.flags.without(ContactFlags::EXACT) | exact;
        self.0.slide = other.0.slide;
        self
    }

    /// Whether this contact can carry on from `former`, under the same key or its own: it joins the same things at
    /// the same places in the same way, and a grip that can break does so by the same rule.
    pub(crate) fn continues(&self, former: &Self) -> bool {
        let (new, old) = (&self.0, &former.0);
        new.a == old.a
            && new.b == old.b
            && new.kind == old.kind
            && new.effector_end == old.effector_end
            && new.breaks == old.breaks
            && (new.breaks.is_none() || new.tolerance == old.tolerance)
    }
}

/// Why a contact makes no sense.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum ContactError {
    #[error("an end's place, direction or reach isn't a usable number")]
    End,
    #[error("a gap, tolerance or slide isn't a usable length")]
    Length,
    #[error("both ends are the same thing")]
    SameEnds,
    #[error("neither end is on a body")]
    NoBody,
    #[error("a {0:?} contact has the wrong acting end, or none")]
    Effector(ContactKind),
    #[error("a {0:?} contact can't carry weight: only a support can")]
    LoadBearing(ContactKind),
    #[error("a {0:?} contact can't break: only a grip can")]
    Breaks(ContactKind),
    #[error("a grip breaks over a positive force, held for 1 or 2 ticks, with a positive hint if any")]
    BreakRule,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(slot: u8) -> MemberKey {
        MemberKey::new(slot, 1).expect("a slot")
    }

    fn anchor(slot: u8, number: u8) -> ContactEnd {
        ContactEnd::Anchor { member: member(slot), anchor: AnchorId::new(number).expect("an anchor") }
    }

    fn floor(reach: f32) -> ContactEnd {
        ContactEnd::World { dir: ProbeDir::Down, reach }
    }

    fn patch(uv: Option<[f32; 2]>) -> ContactEnd {
        let prop = PropKey::new(0, 1).expect("a slot");
        ContactEnd::PropPatch { prop, patch: PatchId::new(3).expect("a patch"), uv }
    }

    /// The first member's palm on the second's back.
    fn palm_on_back(kind: ContactKind) -> ContactSpec {
        ContactSpec {
            id: ContactId::new(1).expect("a number"),
            generation: 1,
            a: anchor(0, 38),
            b: anchor(1, 18),
            kind,
            effector_end: Some(Endpoint::A),
            support_modes: [SupportMode::HeldByPartner, SupportMode::Grounded],
            gap: -0.002,
            tolerance: 0.01,
            slide: 0.03,
            weight: ContactLoad::FULL,
            priority: 2,
            flags: ContactFlags::NONE,
            breaks: None,
        }
    }

    #[test]
    fn whichever_end_comes_first_it_is_the_same_contact() {
        for kind in [ContactKind::Support, ContactKind::Grip, ContactKind::Touch] {
            let given = palm_on_back(kind);
            let turned = ContactSpec {
                a: given.b,
                b: given.a,
                effector_end: Some(Endpoint::B),
                support_modes: [SupportMode::Grounded, SupportMode::HeldByPartner],
                ..given
            };
            let contact = Contact::new(given).expect("a contact");
            assert_eq!(Contact::new(turned), Ok(contact));
            assert_eq!(contact.acting_and_target(), Some([given.a, given.b]));
            assert_eq!(Contact::new(*contact.spec()), Ok(contact), "checked again, it stays");
            // The back resting on the palm is another contact.
            let other_way = Contact::new(ContactSpec { effector_end: Some(Endpoint::B), ..given });
            assert_ne!(other_way, Ok(contact));
        }
    }

    #[test]
    fn where_on_an_end_is_not_which_end() {
        assert_eq!(floor(0.5).identity(), floor(1.0).identity());
        assert_eq!(patch(None).identity(), patch(Some([0.5, 0.5])).identity());
        let wall = |dir| ContactEnd::World { dir, reach: 1.0 }.identity();
        let all = [
            floor(1.0).identity(),
            wall(ProbeDir::AlongNormal),
            wall(ProbeDir::Dir(Vec3::X)),
            wall(ProbeDir::Dir(Vec3::Z)),
            patch(None).identity(),
            anchor(0, 38).identity(),
            anchor(0, 39).identity(),
            anchor(1, 38).identity(),
        ];
        for (place, one) in all.iter().enumerate() {
            assert!(!all[place + 1..].contains(one));
        }
        // Zero has one sign, so the same direction has the same bits.
        let toward = |dir| {
            Contact::new(ContactSpec {
                b: ContactEnd::World { dir: ProbeDir::Dir(dir), reach: 1.0 },
                gap: dir.y,
                ..palm_on_back(ContactKind::Touch)
            })
        };
        let (plain, signed) = (toward(Vec3::X), toward(Vec3::new(1.0, -0.0, -0.0)));
        let (plain, signed) = (plain.expect("a contact"), signed.expect("a contact"));
        assert_eq!(plain.spec().b.identity(), signed.spec().b.identity());
        assert_eq!(signed.spec().gap.to_bits(), 0);
        let down = toward(Vec3::new(0.0, -1.0, -0.0)).expect("a contact");
        assert_eq!(down.spec().b, floor(1.0), "down has one name");
    }

    #[test]
    fn what_makes_no_sense_is_refused() {
        let good = palm_on_back(ContactKind::Support);
        let refused = |spec| Contact::new(spec).err();
        assert_eq!(refused(good), None);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(refused(ContactSpec { gap: bad, ..good }), Some(ContactError::Length));
        }
        for bad in [f32::NAN, f32::INFINITY, -0.001] {
            assert_eq!(refused(ContactSpec { tolerance: bad, ..good }), Some(ContactError::Length));
            assert_eq!(refused(ContactSpec { slide: bad, ..good }), Some(ContactError::Length));
            assert_eq!(refused(ContactSpec { b: floor(bad), ..good }), Some(ContactError::End));
        }
        let along = |dir| ContactEnd::World { dir: ProbeDir::Dir(dir), reach: 1.0 };
        for bad in
            [floor(0.0), patch(Some([0.0, f32::NAN])), along(Vec3::ZERO), along(Vec3::NAN), along(Vec3::ONE)]
        {
            assert_eq!(refused(ContactSpec { b: bad, ..good }), Some(ContactError::End));
        }
        assert_eq!(refused(ContactSpec { b: good.a, ..good }), Some(ContactError::SameEnds));
        assert_eq!(
            refused(ContactSpec { a: patch(None), b: floor(1.0), ..good }),
            Some(ContactError::NoBody)
        );

        let wrong_end = |kind| Some(ContactError::Effector(kind));
        for kind in [ContactKind::Support, ContactKind::Grip] {
            assert_eq!(refused(ContactSpec { kind, effector_end: None, ..good }), wrong_end(kind));
            let on_the_floor = ContactSpec { kind, b: floor(1.0), effector_end: Some(Endpoint::B), ..good };
            assert_eq!(refused(on_the_floor), wrong_end(kind));
        }
        let keep_out = ContactSpec { kind: ContactKind::KeepOut, ..good };
        assert_eq!(refused(keep_out), wrong_end(ContactKind::KeepOut));
        assert_eq!(refused(ContactSpec { effector_end: None, ..keep_out }), None);
        assert_eq!(refused(ContactSpec { kind: ContactKind::Touch, effector_end: None, ..good }), None);

        let breaks = Some(BreakRule::new(400.0, 1, Some(0.5)).expect("a rule"));
        for kind in [ContactKind::Support, ContactKind::Grip, ContactKind::Touch] {
            let loaded = refused(ContactSpec { kind, flags: ContactFlags::LOAD_BEARING, ..good });
            assert_eq!(loaded.is_none(), kind == ContactKind::Support);
            assert_eq!(refused(ContactSpec { kind, breaks, ..good }).is_none(), kind == ContactKind::Grip);
        }
        let rules =
            [(0.0, 1, None), (f32::NAN, 1, None), (400.0, 0, None), (400.0, 3, None), (400.0, 1, Some(0.0))];
        for (force, ticks, hint) in rules {
            assert_eq!(BreakRule::new(force, ticks, hint), Err(ContactError::BreakRule));
        }
    }

    #[test]
    fn a_stored_byte_names_its_value_or_nothing() {
        for (tag, mode) in (0..).zip(SupportMode::ALL) {
            assert_eq!((mode as u8, SupportMode::try_from(tag)), (tag, Ok(mode)));
        }
        for (tag, posture) in (0..).zip(PostureClass::ALL) {
            assert_eq!((posture as u8, PostureClass::try_from(tag)), (tag, Ok(posture)));
        }
        assert_eq!((SupportMode::Bound as u8, PostureClass::Carried as u8), (6, 9));
        assert!(SupportMode::try_from(7).is_err() && PostureClass::try_from(10).is_err());
        assert_eq!(SupportMode::try_from(200).expect_err("unknown").to_string(), "200 is no support mode");
    }
}
