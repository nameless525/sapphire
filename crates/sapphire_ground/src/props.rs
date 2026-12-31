//! The props that lie on the ground, and whether anything moved.

use std::fmt;

use sapphire_colliders::GROUND_SLOTS;
use sapphire_math::Vec3;
use sapphire_math::det::quat_angle_between;
use sapphire_physics::{
    BEARS, BodyDesc, BodyId, CollisionGroups, Group, GroupMask, PhysicsWorld, Pose, Shape, WorldError,
};

use crate::{Ground, Purpose, next_revision};

// A bit a slot in every mask here: one more would take the first one's.
const _: () = assert!(GROUND_SLOTS <= u128::BITS as usize);

/// How far outside a question's bounds a prop's may lie and still be asked for, in metres, and in shares of how far out
/// they lie, where an `f32` rounds coarser: physics lets a shape touch a hair outside its own.
const MARGIN: f32 = 1e-3;
const MARGIN_FAR: f32 = 8.0 * f32::EPSILON;

/// How far a prop may be drawn from where it's held and still count as lying there, in metres, and in shares of how far
/// out it lies, where an `f32` rounds coarser. Whoever draws one blends its last two steps, and blending a value with
/// itself changes its last bits, so by its bits one that lies still would move nearly every frame, and wake whoever
/// sleeps on it. No one sees 0.1 mm, and a round shape's cast stops that far from touching too.
const STILL: f32 = 1e-4;
const STILL_FAR: f32 = 4.0 * f32::EPSILON;
/// And how far turned, in radians: 0.1 mm a metre out from its middle.
const STILL_TURN: f32 = 1e-4;

/// Which prop: a plain number, never given twice by whoever gives it, not even once its prop has gone. A foot
/// that stood on a barrel mustn't find itself on the crate that came after. A prop that's put somewhere without moving
/// there, as a restart puts it back, is another too: what stood on it doesn't go along, and it isn't drawn as moving.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PropNumber(pub u64);

/// Whether a prop bears someone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weight {
    /// Something that gives way: a can, a bottle. Only a falling body lies on it.
    Light,
    /// Something to stand on, that hides a view and muffles a sound: a crate, a barrel.
    Heavy,
}

/// A prop, where it's drawn this frame. The ground holds one to a hair of that ([`Placing::put`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundProp {
    pub number: PropNumber,
    /// What its zone's document calls it, hashed: what it looks and sounds like is found by that. `None` for one that no
    /// document has.
    pub named: Option<u64>,
    /// About its middle, which it turns about.
    pub shape: Shape,
    /// Where it's drawn, not where a step left it.
    pub pose: Pose,
    /// Metres a second.
    pub velocity: Vec3,
    /// Radians a second, about this.
    pub spin: Vec3,
    pub weight: Weight,
}

impl GroundProp {
    /// How fast it moves at `point`, in metres a second.
    pub fn velocity_at(&self, point: Vec3) -> Vec3 {
        self.velocity + self.spin.cross(point - self.pose.position)
    }
}

/// Why a prop wasn't placed. It's then as gone as one nobody placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropRefused {
    /// [`GROUND_SLOTS`] have been placed already this time.
    Full,
    /// Its shape or its pose is of no use to physics.
    Invalid,
    /// Its number was placed already this time.
    Twice,
    /// Physics can't run here.
    Unsupported,
}

impl fmt::Display for PropRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Full => "the ground holds as many props as it can",
            Self::Invalid => "its shape or pose isn't finite or is too small",
            Self::Twice => "another prop of its number was placed already",
            Self::Unsupported => "physics can't run here",
        })
    }
}

impl std::error::Error for PropRefused {}

/// What someone saw when they looked at the ground: a box, for a purpose, and when. They keep it for
/// [`Ground::moved_since`], and the [crate docs](crate#has-it-changed) say what that promises.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    purpose: Purpose,
    low: Vec3,
    high: Vec3,
    revision: u64,
    /// The slots of the props that lay in it.
    props: u128,
}

impl Seen {
    /// The box, from its low corner to its high one.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        (self.low, self.high)
    }
}

/// Which props a purpose takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Weights {
    None,
    Heavy,
    All,
}

/// The props, each in a slot it keeps while it's placed, which is its body's ID too.
pub(crate) struct Props {
    /// What each one's bounds are, one after another for the test every question makes. An empty slot's meet nothing.
    bounds: [(Vec3, Vec3); GROUND_SLOTS],
    /// The ground's revision when each slot last changed, by its prop's coming or going too.
    changed: [u64; GROUND_SLOTS],
    held: [GroundProp; GROUND_SLOTS],
    /// Slots with a prop in them, and of those the heavy ones.
    taken: u128,
    heavy: u128,
    /// One past the last slot ever taken.
    used: usize,
}

impl fmt::Debug for Props {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(slots(self.taken).map(|slot| self.held(slot))).finish()
    }
}

/// Bounds no box meets.
const NOWHERE: (Vec3, Vec3) = (Vec3::INFINITY, Vec3::NEG_INFINITY);

impl Props {
    fn new() -> Self {
        let nothing = GroundProp {
            number: PropNumber(u64::MAX),
            shape: Shape::Sphere { radius: 1.0 },
            pose: Pose::IDENTITY,
            velocity: Vec3::ZERO,
            spin: Vec3::ZERO,
            weight: Weight::Light,
            named: None,
        };
        Self {
            bounds: [NOWHERE; GROUND_SLOTS],
            changed: [0; GROUND_SLOTS],
            held: [nothing; GROUND_SLOTS],
            taken: 0,
            heavy: 0,
            used: 0,
        }
    }

    /// The prop in a slot that has one.
    pub(crate) fn held(&self, slot: u32) -> &GroundProp {
        debug_assert!(self.taken & (1 << slot) != 0, "nothing is in slot {slot}");
        &self.held[slot as usize]
    }

    /// The slots of the props of these weights whose bounds meet the box from `low` to `high`, in order.
    pub(crate) fn meeting(&self, weights: Weights, low: Vec3, high: Vec3) -> impl Iterator<Item = u32> {
        slots(self.of(weights)).filter(move |&slot| meets(self.bounds[slot as usize], (low, high)))
    }

    /// The slots of the props of these weights.
    fn of(&self, weights: Weights) -> u128 {
        match weights {
            Weights::None => 0,
            Weights::Heavy => self.heavy,
            Weights::All => self.taken,
        }
    }

    /// Whether a prop changed after `seen`, that was in its box or is now.
    fn moved_since(&self, seen: &Seen) -> bool {
        let taken = self.of(seen.purpose.takes().props);
        (0..self.used).filter(|&slot| self.changed[slot] > seen.revision).any(|slot| {
            let bit = 1 << slot;
            seen.props & bit != 0 || (taken & bit != 0 && meets(self.bounds[slot], (seen.low, seen.high)))
        })
    }

    /// The slot of the prop with this number, looked for from `hint` on: they're placed in much the same order each
    /// time.
    fn slot_of(&self, number: PropNumber, hint: u32) -> Option<u32> {
        self.find(hint, |held| held.number == number)
    }

    fn find(&self, hint: u32, is: impl Fn(&GroundProp) -> bool) -> Option<u32> {
        let used = self.used as u32;
        (hint.min(used)..used)
            .chain(0..hint.min(used))
            .find(|&slot| self.taken & (1 << slot) != 0 && is(&self.held[slot as usize]))
    }

    fn vacate(&mut self, slot: u32, revision: u64) {
        self.taken &= !(1 << slot);
        self.heavy &= !(1 << slot);
        self.bounds[slot as usize] = NOWHERE;
        self.changed[slot as usize] = revision;
    }

    /// Everyone goes.
    pub(crate) fn clear(&mut self, revision: u64) {
        for slot in slots(self.taken) {
            self.vacate(slot, revision);
        }
    }
}

/// The places of a mask's bits, from the lowest.
fn slots(mut mask: u128) -> impl Iterator<Item = u32> {
    std::iter::from_fn(move || {
        let slot = mask.trailing_zeros();
        (slot < u128::BITS).then(|| {
            mask &= mask - 1;
            slot
        })
    })
}

fn meets(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> bool {
    a.0.cmple(b.1).all() && b.0.cmple(a.1).all()
}

/// The box a ball of `radius` keeps to on its way `reach` metres from `from` along `along`, with a margin. `None` for a
/// way that isn't one.
pub(crate) fn swept(from: Vec3, along: Vec3, reach: f32, radius: f32) -> Option<(Vec3, Vec3)> {
    let to = from + along.try_normalize()? * reach;
    let far = from.abs().max(to.abs()).max_element();
    let room = Vec3::splat(radius + MARGIN.max(far * MARGIN_FAR));
    let (low, high) = (from.min(to) - room, from.max(to) + room);
    (low.is_finite() && high.is_finite()).then_some((low, high))
}

/// The props being placed ([`Ground::place_props`]).
pub struct Placing<'a> {
    ground: &'a mut Ground,
    /// The slots placed so far.
    placed: u128,
    /// Where to look for the next.
    next: u32,
    /// The revision of what's different from the last time, once something is.
    changed: Option<u64>,
    refused: u32,
}

/// Whether a prop held at `held` still lies there when it's drawn at `drawn`.
fn lies_still(held: &Pose, drawn: &Pose) -> bool {
    let far = held.position.abs().max_element();
    held.position.distance(drawn.position) <= STILL.max(far * STILL_FAR)
        && quat_angle_between(held.rotation, drawn.rotation) <= STILL_TURN
}

impl Placing<'_> {
    /// Places `prop` where it's drawn. While that's within 0.1 mm, or a few of an `f32`'s steps where those are coarser
    /// (past about 200 m out), and 1e-4 radians of where it was last put, it stays there and hasn't moved. So whoever
    /// puts it needn't care that a blend of two equal steps isn't either of them.
    /// It's measured from where it stays, so one that creeps has moved as soon as it's that far.
    pub fn put(&mut self, prop: &GroundProp) -> Result<(), PropRefused> {
        let put = self.try_put(prop);
        self.refused += u32::from(put.is_err());
        put
    }

    fn try_put(&mut self, prop: &GroundProp) -> Result<(), PropRefused> {
        let props = self.ground.props.get_or_insert_with(|| Box::new(Props::new()));
        let world = roomy(&mut self.ground.world)?;
        let bounds = Some(prop.shape).filter(Shape::is_valid).and_then(|shape| shape.bounds_at(&prop.pose));
        let bounds = bounds.ok_or(PropRefused::Invalid)?;

        let known = props.slot_of(prop.number, self.next);
        if known.is_some_and(|slot| self.placed & (1 << slot) != 0) {
            return Err(PropRefused::Twice);
        }
        // With no slot free, one whose prop hasn't been put yet this time. That has gone, or takes another when it's put.
        let slot = known.unwrap_or_else(|| match (!props.taken).trailing_zeros() {
            free if (free as usize) < GROUND_SLOTS => free,
            _ => (!self.placed).trailing_zeros(),
        });
        if slot as usize >= GROUND_SLOTS {
            return Err(PropRefused::Full);
        }
        let as_it_was = known.map(|slot| *props.held(slot)).filter(|held| {
            (held.shape, held.weight) == (prop.shape, prop.weight) && lies_still(&held.pose, &prop.pose)
        });
        if as_it_was.is_none() {
            let bears = if prop.weight == Weight::Heavy { BEARS } else { GroupMask::NONE };
            let body = BodyDesc {
                id: BodyId(slot),
                shape: prop.shape,
                pose: prop.pose,
                groups: CollisionGroups::new(Group::Prop.mask() | bears, GroupMask::NONE),
            };
            world.set_body(body).map_err(|_| PropRefused::Invalid)?;
            props.bounds[slot as usize] = bounds;
            props.changed[slot as usize] = *self.changed.get_or_insert_with(next_revision);
            props.taken |= 1 << slot;
            props.heavy &= !(1 << slot);
            props.heavy |= u128::from(prop.weight == Weight::Heavy) << slot;
            props.used = props.used.max(slot as usize + 1);
        }
        // Its speed too, which moves nothing by itself.
        props.held[slot as usize] =
            GroundProp { pose: as_it_was.map_or(prop.pose, |held| held.pose), ..*prop };
        self.placed |= 1 << slot;
        self.next = slot + 1;
        Ok(())
    }
}

/// The world, with room in it for the props.
fn roomy(world: &mut Option<PhysicsWorld>) -> Result<&mut PhysicsWorld, PropRefused> {
    let room = match world.take() {
        Some(world) if world.body_capacity() >= GROUND_SLOTS => world,
        Some(world) => world.statics_with_room(GROUND_SLOTS),
        None => {
            PhysicsWorld::new(Vec::new(), GROUND_SLOTS).map_err(|_: WorldError| PropRefused::Unsupported)?
        }
    };
    Ok(world.insert(room))
}

impl Ground {
    /// Takes where every prop is drawn this frame, from `place`, which puts each. Whoever it doesn't put has gone.
    /// Placing nobody where nobody was does nothing, and placing all of them where they were changes nothing.
    ///
    /// The first prop ever takes room for [`GROUND_SLOTS`]. Allocates nothing after that.
    pub fn place_props(&mut self, place: impl FnOnce(&mut Placing<'_>)) {
        let mut placing = Placing { ground: self, placed: 0, next: 0, changed: None, refused: 0 };
        place(&mut placing);
        let Placing { placed, mut changed, refused, .. } = placing;
        self.props_refused = refused;
        let Some(props) = &mut self.props else { return };
        for slot in slots(props.taken & !placed) {
            props.vacate(slot, *changed.get_or_insert_with(next_revision));
            if let Some(world) = &mut self.world {
                world.remove_body(BodyId(slot));
            }
        }
        if let Some(revision) = changed {
            self.revision = revision;
        }
    }

    /// How many props weren't placed the last time they were put, for any [`PropRefused`] (R9).
    pub fn props_refused(&self) -> u32 {
        self.props_refused
    }

    /// The prop with this number, where it's drawn, if it's placed.
    pub fn prop(&self, number: PropNumber) -> Option<&GroundProp> {
        let props = self.props.as_ref()?;
        Some(props.held(props.slot_of(number, 0)?))
    }

    /// The prop that its zone's document calls this ([`GroundProp::named`]), if it's placed. Whoever asks for one after
    /// another in much the order they were placed in keeps `near`, 0 to begin with, and hardly any are looked through.
    pub fn prop_named(&self, name: u64, near: &mut u32) -> Option<&GroundProp> {
        let props = self.props.as_ref()?;
        let slot = props.find(*near, |held| held.named == Some(name))?;
        *near = slot + 1;
        Some(props.held(slot))
    }

    /// How the box from `low` to `high` looks for `purpose`, for someone who keeps an answer about it.
    pub fn look(&self, purpose: Purpose, low: Vec3, high: Vec3) -> Seen {
        let takes = purpose.takes().props;
        let props = self.props.as_ref();
        let props =
            props.map_or(0, |props| props.meeting(takes, low, high).fold(0, |all, slot| all | 1 << slot));
        Seen { purpose, low, high, revision: self.revision, props }
    }

    /// Whether anything in what someone saw has changed since they looked, or has come into it: see the
    /// [crate docs](crate#has-it-changed) for what's missed.
    pub fn moved_since(&self, seen: &Seen) -> bool {
        self.revision != seen.revision
            && (self.scenery_at > seen.revision
                || self.props.as_ref().map_or(seen.props != 0, |props| props.moved_since(seen)))
    }
}
