//! What's wanted of a group: a list a source, and what goes to the contacts of them.
//!
//! A list stands until its source hands over another. What it no longer has is let go by the `ContactSet`, at the pace it
//! was asked with last, so nothing here remembers what's in force.
//!
//! A mandatory wish that can't be had stays on its list. It's asked for as if it were optional until it can be had, so it
//! comes back like any other once what's in its way is gone.

use sapphire_contact::{
    Batch, ContactEnd, ContactKey, ContactKind, ContactLoad, ContactSet, ContactSpec, DEFAULT_RAMP_TICKS,
    MemberKey, Motion, Request, Source,
};

use crate::event::{GroupError, Unfit};

const SOURCES: [Source; 3] = [Source::Runtime, Source::Authored, Source::Automatic];

/// A hand is meant to move 25 mm a tick at most, 1.5 m a second. At the middle of its ramp it's faster than on average, by
/// the factor. Where it goes a long way or round a curve that's too little: one that comes from the hip was seen at 34 mm.
const PACE: f32 = 0.025;
const PEAK: f32 = 1.4;
/// The farthest a hand goes, in metres: an arm and a lean. What's farther away stays out of reach, and doesn't make the
/// ramp longer.
pub(crate) const REACH: f32 = 2.0;
/// The most ticks that may be asked, five seconds. A hand that goes that slowly already looks as if it stood still, and
/// whoever waits for it to let go waits as long.
const SLOWEST: u16 = 300;

/// How many ticks a contact takes to come in or to let go, whose ends are `way` metres apart in the clips.
pub(crate) fn ramp_ticks(asked: u16, way: f32) -> u16 {
    let ticks = (PEAK * way.min(REACH) / PACE).ceil() as u16;
    ticks.max(asked).max(DEFAULT_RAMP_TICKS)
}

/// Whether an end of the contact is on `member`.
pub(crate) fn names(spec: &ContactSpec, member: MemberKey) -> bool {
    [spec.a, spec.b].iter().any(|end| matches!(end, ContactEnd::Anchor { member: m, .. } if *m == member))
}

/// What keeps every group from holding it.
fn unfit(request: &Request) -> Option<Unfit> {
    let spec = request.contact.spec();
    let (comes_over, stays_at_part) = match request.motion {
        Motion::Ramp { ticks } => (ticks, spec.weight > ContactLoad::ZERO && spec.weight < ContactLoad::FULL),
        Motion::Follow | Motion::Release => (0, false),
    };
    if spec.kind == ContactKind::KeepOut {
        return Some(Unfit::KeepOut);
    }
    let by_end = [spec.a, spec.b].iter().find_map(|end| match end {
        ContactEnd::Anchor { .. } => None,
        ContactEnd::World { .. } => Some(Unfit::World),
        ContactEnd::PropPatch { .. } | ContactEnd::PropAnchor { .. } => Some(Unfit::Prop),
    });
    let slowest = comes_over.max(request.let_go_ticks).max(request.make_way_ticks);
    by_end.or(stays_at_part.then_some(Unfit::PartWeight)).or((slowest > SLOWEST).then_some(Unfit::TooSlow))
}

/// What one frame's ticks ask for, a list a source: the wishes on those who are in, with their ramps.
#[derive(Debug)]
pub(crate) struct Asks([Vec<Request>; SOURCES.len()]);

impl Asks {
    pub(crate) fn new() -> Self {
        Self(std::array::from_fn(|_| Vec::with_capacity(ContactSet::MAX_ROWS)))
    }

    pub(crate) fn batch(&self) -> Batch<'_> {
        let [runtime, authored, automatic] = &self.0;
        Batch { runtime, authored, automatic }
    }

    /// Who asks for it.
    pub(crate) fn source_of(&self, contact: ContactKey) -> Option<Source> {
        let is_it = |request: &Request| {
            let spec = request.contact.spec();
            (spec.id, spec.generation) == (contact.contact, contact.generation)
        };
        let mut lists = SOURCES.iter().zip(&self.0);
        lists.find(|(_, asked)| asked.iter().any(is_it)).map(|(&source, _)| source)
    }
}

/// Every source's list.
#[derive(Debug)]
pub(crate) struct Wishes {
    lists: [Vec<Request>; SOURCES.len()],
    /// The wishes that couldn't be had this frame, and in the last one that had a tick: each that a batch was refused for,
    /// and each there was no room for.
    refused: Vec<ContactKey>,
    refused_before: Vec<ContactKey>,
}

impl Wishes {
    pub(crate) fn new() -> Self {
        let lists = std::array::from_fn(|_| Vec::with_capacity(ContactSet::MAX_ROWS));
        let refused = || Vec::with_capacity(ContactSet::MAX_ROWS * SOURCES.len());
        Self { lists, refused: refused(), refused_before: refused() }
    }

    /// Puts `contacts` in place of what `source` wanted. Those that `is_here` turns down are left out and named to
    /// `refused`. With an error the old list stands.
    ///
    /// A contact's number is one source's for as long as it's on that one's list. The `ContactSet` has one contact a number, so
    /// a second source's generation would end the first one's hold, and nobody would hear why.
    pub(crate) fn want(
        &mut self,
        source: Source,
        contacts: &[Request],
        is_here: impl Fn(&ContactSpec) -> bool,
        mut refused: impl FnMut(&ContactSpec),
    ) -> Result<(), GroupError> {
        if contacts.len() > ContactSet::MAX_ROWS {
            return Err(GroupError::TooMany(source));
        }
        for (place, request) in contacts.iter().enumerate() {
            let spec = request.contact.spec();
            if let Some(why) = unfit(request) {
                return Err(GroupError::CantHold { contact: spec.id, why });
            }
            let has_it = |list: &[Request]| list.iter().any(|other| other.contact.spec().id == spec.id);
            let others = SOURCES.iter().zip(&self.lists).filter(|&(&other, _)| other != source);
            if let Some((&of, _)) = others.into_iter().find(|(_, list)| has_it(list)) {
                return Err(GroupError::AnothersNumber { contact: spec.id, of });
            }
            let differs = |other: &Request| {
                let named = other.contact.spec();
                (named.id, named.generation) == (spec.id, spec.generation) && other != request
            };
            if contacts[..place].iter().any(differs) {
                return Err(GroupError::AskedTwice(spec.id));
            }
        }
        let list = &mut self.lists[source as usize];
        list.clear();
        for request in contacts {
            let spec = request.contact.spec();
            if is_here(spec) { list.push(*request) } else { refused(spec) }
        }
        Ok(())
    }

    /// Drops every wish on `member`, and names each to `refused`.
    pub(crate) fn drop_on(&mut self, member: MemberKey, mut refused: impl FnMut(Source, &ContactSpec)) {
        for (&source, list) in SOURCES.iter().zip(&mut self.lists) {
            list.retain(|request| {
                let spec = request.contact.spec();
                let stays = !names(spec, member);
                if !stays {
                    refused(source, spec);
                }
                stays
            });
        }
    }

    /// Makes up what this frame's ticks ask for, into `asks`: the wishes that `is_in` lets through, each with a ramp as long as its
    /// `way`, and with as many ticks to make way for another. A ramp that has begun keeps the length it began with, whatever
    /// is said here from then on.
    pub(crate) fn gather(
        &mut self,
        asks: &mut Asks,
        is_in: impl Fn(&ContactSpec) -> bool,
        way: impl Fn(&ContactSpec) -> f32,
    ) {
        std::mem::swap(&mut self.refused, &mut self.refused_before);
        self.refused.clear();
        for (asked, list) in asks.0.iter_mut().zip(&self.lists) {
            asked.clear();
            asked.extend(list.iter().filter(|request| is_in(request.contact.spec())).map(|request| {
                let way = way(request.contact.spec());
                let motion = match request.motion {
                    Motion::Ramp { ticks } => Motion::Ramp { ticks: ramp_ticks(ticks, way) },
                    own @ (Motion::Follow | Motion::Release) => own,
                };
                Request {
                    motion,
                    let_go_ticks: ramp_ticks(request.let_go_ticks, way),
                    make_way_ticks: ramp_ticks(request.make_way_ticks, way),
                    ..*request
                }
            }));
        }
    }

    /// Asks for the wish that a batch was refused for as if it were optional, for the rest of the frame. Says whose it is,
    /// and whether it's news: it could be had in the last frame. None if nothing was changed, so asking again is no use.
    pub(crate) fn make_optional(&mut self, asks: &mut Asks, contact: ContactKey) -> Option<(Source, bool)> {
        let is_it = |request: &&mut Request| {
            let spec = request.contact.spec();
            (spec.id, spec.generation) == (contact.contact, contact.generation)
        };
        let mut whose = None;
        for (&source, asked) in SOURCES.iter().zip(&mut asks.0) {
            for request in asked.iter_mut().filter(is_it) {
                let optional = request.as_optional();
                if optional != std::mem::replace(request, optional) {
                    whose = Some(source);
                }
            }
        }
        let is_news = self.note_refused(contact);
        whose.map(|source| (source, is_news))
    }

    /// Notes that a wish can't be had. Says whether that's news.
    pub(crate) fn note_refused(&mut self, contact: ContactKey) -> bool {
        let is_noted = self.refused.contains(&contact);
        if !is_noted {
            self.refused.push(contact);
        }
        !is_noted && !self.refused_before.contains(&contact)
    }

    /// Whether somebody wants it, also while its members may hold nobody.
    pub(crate) fn is_wanted(&self, contact: ContactKey) -> bool {
        let mut wanted = self.lists.iter().flatten().map(|request| request.contact.spec());
        wanted.any(|spec| (spec.id, spec.generation) == (contact.contact, contact.generation))
    }

    /// Everything that's wanted, whoever wants it.
    #[cfg(test)]
    pub(crate) fn all(&self) -> impl Iterator<Item = &ContactSpec> {
        self.lists.iter().flatten().map(|request| request.contact.spec())
    }
}

#[cfg(test)]
mod tests {
    use sapphire_contact::{ContactFlags, ContactId};

    use super::*;

    #[test]
    fn only_the_use_of_a_number_that_was_refused_is_optional() {
        let member = |slot| MemberKey::new(slot, 1).expect("a slot");
        let end = |slot, name| ContactEnd::Anchor {
            member: member(slot),
            anchor: sapphire_body::AnchorId::named(name).expect("a standard anchor"),
        };
        let hold = |generation| {
            let spec = ContactSpec {
                id: ContactId::new(1).expect("a number"),
                generation,
                a: end(0, "palm_r"),
                b: end(1, "palm_r"),
                kind: ContactKind::Grip,
                effector_end: Some(sapphire_contact::Endpoint::A),
                support_modes: [sapphire_contact::SupportMode::Free; 2],
                gap: 0.0,
                tolerance: 0.0,
                slide: 0.0,
                weight: ContactLoad::FULL,
                priority: 0,
                flags: ContactFlags::REQUIRED,
                breaks: None,
            };
            let contact = sapphire_contact::Contact::new(spec).expect("a contact");
            Request { contact, motion: Motion::Ramp { ticks: 9 }, let_go_ticks: 9, make_way_ticks: 9 }
        };
        let group = sapphire_contact::GroupKey { run: 1, slot: 0, generation: 1 };
        let key = |generation| ContactKey { group, contact: hold(0).contact.spec().id, generation };
        let (mut wishes, mut asks) = (Wishes::new(), Asks::new());
        wishes.want(Source::Authored, &[hold(0), hold(1)], |_| true, |_| ()).expect("a list");
        // The first of these frames says so. After one in which it wasn't refused, it's news again.
        for (is_refused, is_news) in [(true, true), (true, false), (false, false), (true, true)] {
            wishes.gather(&mut asks, |_| true, |_| 0.0);
            assert_eq!(asks.batch().authored, [hold(0), hold(1)], "as the list has them");
            if is_refused {
                assert_eq!(wishes.make_optional(&mut asks, key(1)), Some((Source::Authored, is_news)));
                assert_eq!(asks.batch().authored, [hold(0), hold(1).as_optional()]);
                assert_eq!(wishes.make_optional(&mut asks, key(1)), None, "it can't be refused again");
            }
        }
        assert_eq!(wishes.make_optional(&mut asks, key(2)), None, "nobody asks for it");
    }

    #[test]
    fn a_ramp_is_never_under_nine_ticks_nor_under_what_is_asked_and_no_longer_than_an_arms_reach() {
        // 0.15 m take 8.4 ticks, and 0.17 m 9.52.
        for (asked, way, ticks) in
            [(0, 0.0, 9), (0, 0.15, 9), (0, 0.17, 10), (30, 0.17, 30), (0, 2.0, 112), (0, 50.0, 112)]
        {
            assert_eq!(ramp_ticks(asked, way), ticks, "{asked} asked for {way} m");
        }
    }
}
