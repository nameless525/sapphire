//! What's wanted of a group: a list a source, and what goes to the contacts of them.
//!
//! A list stands until its source hands over another. What it no longer has is let go by the `ContactSet`, at the pace it
//! was asked with last, so nothing here remembers what's in force.

use sapphire_contact::{
    Batch, ContactEnd, ContactFlags, ContactId, ContactKind, ContactLoad, ContactSet, ContactSpec,
    DEFAULT_RAMP_TICKS, MemberKey, Motion, Request, Source,
};

use crate::event::{GroupError, Unfit};

const SOURCES: [Source; 3] = [Source::Runtime, Source::Authored, Source::Automatic];

/// A hand moves 25 mm a tick at most, 1.5 m a second. At the middle of its ramp it's faster than on average, by the
/// factor.
const PACE: f32 = 0.025;
const PEAK: f32 = 1.4;
/// The farthest a hand goes, in metres: an arm and a lean. What's farther away stays out of reach, and doesn't make the
/// ramp longer.
const REACH: f32 = 2.0;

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
    let faces =
        spec.flags.contains(ContactFlags::ALIGN_NORMAL) || spec.flags.contains(ContactFlags::ALIGN_FRAME);
    let stays_at_part = matches!(request.motion, Motion::Ramp { .. })
        && spec.weight > ContactLoad::ZERO
        && spec.weight < ContactLoad::FULL;
    if spec.kind == ContactKind::KeepOut {
        return Some(Unfit::KeepOut);
    }
    let by_end = [spec.a, spec.b].iter().find_map(|end| match end {
        ContactEnd::Anchor { .. } => None,
        ContactEnd::World { .. } => Some(Unfit::World),
        ContactEnd::PropPatch { .. } | ContactEnd::PropAnchor { .. } => Some(Unfit::Prop),
    });
    by_end.or((faces && stays_at_part).then_some(Unfit::PartFacing))
}

/// Every source's list.
#[derive(Debug)]
pub(crate) struct Wishes {
    lists: [Vec<Request>; SOURCES.len()],
    /// What this frame's ticks ask for: the wishes on those who are in, with their ramps.
    asked: [Vec<Request>; SOURCES.len()],
}

impl Wishes {
    pub(crate) fn new() -> Self {
        let room = || std::array::from_fn(|_| Vec::with_capacity(ContactSet::MAX_ROWS));
        Self { lists: room(), asked: room() }
    }

    /// Puts `contacts` in place of what `source` wanted. Those that `is_here` turns down are left out and named to
    /// `refused`. With an error the old list stands.
    pub(crate) fn want(
        &mut self,
        source: Source,
        contacts: &[Request],
        is_here: impl Fn(&ContactSpec) -> bool,
        mut refused: impl FnMut(ContactId),
    ) -> Result<(), GroupError> {
        if contacts.len() > ContactSet::MAX_ROWS {
            return Err(GroupError::TooMany(source));
        }
        for (place, request) in contacts.iter().enumerate() {
            let spec = request.contact.spec();
            if let Some(why) = unfit(request) {
                return Err(GroupError::CantHold { contact: spec.id, why });
            }
            let others = SOURCES.iter().zip(&self.lists).filter(|&(&other, _)| other != source);
            let asked_already = contacts[..place].iter().chain(others.flat_map(|(_, list)| list));
            let differs = |other: &Request| {
                let named = other.contact.spec();
                (named.id, named.generation) == (spec.id, spec.generation) && other != request
            };
            if asked_already.into_iter().any(differs) {
                return Err(GroupError::AskedTwice(spec.id));
            }
        }
        let list = &mut self.lists[source as usize];
        list.clear();
        for request in contacts {
            let spec = request.contact.spec();
            if is_here(spec) { list.push(*request) } else { refused(spec.id) }
        }
        Ok(())
    }

    /// Drops every wish on `member`, and names each to `refused`.
    pub(crate) fn drop_on(&mut self, member: MemberKey, mut refused: impl FnMut(ContactId)) {
        for list in &mut self.lists {
            list.retain(|request| {
                let spec = request.contact.spec();
                let stays = !names(spec, member);
                if !stays {
                    refused(spec.id);
                }
                stays
            });
        }
    }

    /// Makes up what this frame's ticks ask for: the wishes that `is_in` lets through, each with a ramp as long as its
    /// `way`. A ramp that has begun keeps the length it began with, whatever is said here from then on.
    pub(crate) fn gather(&mut self, is_in: impl Fn(&ContactSpec) -> bool, way: impl Fn(&ContactSpec) -> f32) {
        for (asked, list) in self.asked.iter_mut().zip(&self.lists) {
            asked.clear();
            asked.extend(list.iter().filter(|request| is_in(request.contact.spec())).map(|request| {
                let way = way(request.contact.spec());
                let motion = match request.motion {
                    Motion::Ramp { ticks } => Motion::Ramp { ticks: ramp_ticks(ticks, way) },
                    own @ (Motion::Follow | Motion::Release) => own,
                };
                Request { motion, let_go_ticks: ramp_ticks(request.let_go_ticks, way), ..*request }
            }));
        }
    }

    pub(crate) fn batch(&self) -> Batch<'_> {
        let [runtime, authored, automatic] = &self.asked;
        Batch { runtime, authored, automatic }
    }

    /// Drops the wish that a batch was refused for: the last generation of `contact` that's asked for, as the
    /// `ContactSet` goes by no other. Whoever asked for it as well loses it too.
    pub(crate) fn drop_refused(&mut self, contact: ContactId) {
        let holds = self.asked.iter().flatten().filter(|request| request.motion != Motion::Release);
        let last = holds
            .map(|request| request.contact.spec())
            .filter(|spec| spec.id == contact && spec.weight > ContactLoad::ZERO)
            .map(|spec| spec.generation)
            .max();
        debug_assert!(last.is_some(), "a refused contact was asked for");
        for list in self.lists.iter_mut().chain(&mut self.asked) {
            list.retain(|request| {
                let spec = request.contact.spec();
                spec.id != contact || Some(spec.generation) != last
            });
        }
    }

    /// Everything that's wanted, whoever wants it.
    #[cfg(test)]
    pub(crate) fn all(&self) -> impl Iterator<Item = &ContactSpec> {
        self.lists.iter().flatten().map(|request| request.contact.spec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
