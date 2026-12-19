//! The one edit: a change record, and the steps of undo that hold them.
//!
//! A record says what was meant, by path and value: what goes back on a file that changed, or to a device.
//! A step says what it did to the bytes, as one [`Change`], so undo gives those back whatever they spelled.
//! A gesture is one step with its records merged, so a long drag holds what a short one does.

use std::fmt;

use sapphire_assets::AssetId;
use serde::{Deserialize, Serialize};

use crate::path::{PropertyPath, Step};

/// The smallest splice between two texts: what a record does to a file's bytes, so undoing it is giving
/// those bytes back, whatever they spelled.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub at: usize,
    pub removed: String,
    pub inserted: String,
}

impl Change {
    /// What takes `old` to `new`.
    #[must_use]
    pub fn between(old: &str, new: &str) -> Self {
        let prefix = common_prefix(old, new);
        let suffix = common_suffix(&old[prefix..], &new[prefix..]);
        Self {
            at: prefix,
            removed: old[prefix..old.len() - suffix].to_owned(),
            inserted: new[prefix..new.len() - suffix].to_owned(),
        }
    }

    /// `text` with this taken back. `None` if `text` isn't what this left, which is a bug in whoever kept
    /// the order of a history.
    #[must_use]
    pub fn undo(&self, text: &str) -> Option<String> {
        swapped(text, self.at, &self.inserted, &self.removed)
    }

    /// `text` with this done again. `None` as for [`Self::undo`].
    #[must_use]
    pub fn redo(&self, text: &str) -> Option<String> {
        swapped(text, self.at, &self.removed, &self.inserted)
    }
}

fn swapped(text: &str, at: usize, out: &str, into: &str) -> Option<String> {
    let end = at.checked_add(out.len())?;
    if text.get(at..end)? != out {
        return None;
    }
    let mut next = String::with_capacity(text.len() - out.len() + into.len());
    next.push_str(&text[..at]);
    next.push_str(into);
    next.push_str(&text[end..]);
    Some(next)
}

/// How far two byte strings start alike: a block at a time while the blocks are alike (a compare of memory), then
/// a byte at a time (M6 T12d: a district's 3.9 MB a drag frame). Use smaller blocks within
/// the last page too, leaving at most 63 matching bytes for the scalar loop.
fn alike_from_start(a: &[u8], b: &[u8]) -> usize {
    let both = a.len().min(b.len());
    let mut same = 0;
    for block in [4096, 64] {
        while same + block <= both && a[same..same + block] == b[same..same + block] {
            same += block;
        }
    }
    same + a[same..both].iter().zip(&b[same..both]).take_while(|(a, b)| a == b).count()
}

/// How far two byte strings end alike, as [`alike_from_start`] does from their starts.
fn alike_from_end(a: &[u8], b: &[u8]) -> usize {
    let both = a.len().min(b.len());
    let mut same = 0;
    for block in [4096, 64] {
        while same + block <= both
            && a[a.len() - same - block..a.len() - same] == b[b.len() - same - block..b.len() - same]
        {
            same += block;
        }
    }
    same + a[..a.len() - same]
        .iter()
        .rev()
        .zip(b[..b.len() - same].iter().rev())
        .take_while(|(a, b)| a == b)
        .count()
}

/// How many bytes two strings start alike, ending on a character's edge.
fn common_prefix(a: &str, b: &str) -> usize {
    let mut same = alike_from_start(a.as_bytes(), b.as_bytes());
    while !a.is_char_boundary(same) || !b.is_char_boundary(same) {
        same -= 1;
    }
    same
}

/// How many bytes two strings end alike, starting on a character's edge.
fn common_suffix(a: &str, b: &str) -> usize {
    let mut same = alike_from_end(a.as_bytes(), b.as_bytes());
    while !a.is_char_boundary(a.len() - same) || !b.is_char_boundary(b.len() - same) {
        same -= 1;
    }
    same
}

/// What a record did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Op {
    /// Set the property at the record's path.
    Set,
    /// Added an entry to the list at the record's path, at this place.
    Insert { at: usize },
    /// Took out the entry at the record's path, from this place in its list.
    Remove { at: usize },
    /// Moved an entry of the list at the record's path.
    Reorder { from: usize, to: usize },
}

/// What must still hold for a record to go on top of a file that changed under it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Guard {
    pub owner: PropertyPath,
    /// What was there, canonically, so that a change of spelling or a comment doesn't count. `None` if
    /// nothing was (a new entry, which only needs its name free), or the check is held by an earlier
    /// record in the same gesture.
    pub was: Option<String>,
}

/// Which object: a document, by the ID its sidecar gives it, and how far into it a path goes by names. It
/// doesn't change when the file is renamed or moved, or when the entry's list is reordered.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ObjectId {
    pub document: AssetId,
    pub path: PropertyPath,
}

impl fmt::Display for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.document, self.path)
    }
}

/// One edit: the spec's `(object, property, old, new)`. The object is the document and
/// [`PropertyPath::object`], and old and new are RON, as a clipboard or a device would take them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeRecord {
    pub path: PropertyPath,
    pub op: Op,
    /// `None` for a new entry.
    pub old: Option<String>,
    /// `None` for an entry taken out.
    pub new: Option<String>,
    /// Comments that went with it, which only undo brings back: inside a value that was replaced whole or
    /// a field that was taken out.
    pub comments_lost: usize,
    /// Whether it couldn't be walked and fell back to writing the whole value new.
    pub rewrote_whole: bool,
    pub(crate) guard: Guard,
    /// The owner check was absorbed by an earlier record in this gesture. Unlike a naturally
    /// unguarded named insertion, this record requires that earlier replay to succeed.
    pub(crate) guard_absorbed: bool,
}

impl ChangeRecord {
    /// The object it changed, in the document `document`.
    #[must_use]
    pub fn object(&self, document: AssetId) -> ObjectId {
        ObjectId { document, path: self.path.object() }
    }

    fn bytes(&self) -> usize {
        size_of::<Self>()
            + self.path.bytes()
            + self.guard.owner.bytes()
            + self.old.as_ref().map_or(0, String::len)
            + self.new.as_ref().map_or(0, String::len)
            + self.guard.was.as_ref().map_or(0, String::len)
    }
}

/// A step of undo: one edit, or everything in one gesture.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryStep {
    pub label: String,
    /// What it did to the bytes, all of it.
    pub change: Change,
    pub records: Vec<ChangeRecord>,
}

impl HistoryStep {
    /// The bytes it holds, for what a history costs and what its cap counts: its strings, and the structs
    /// that hold them, so a thousand small edits aren't taken for nothing.
    #[must_use]
    pub fn bytes(&self) -> usize {
        size_of::<Self>()
            + self.label.len()
            + self.change.removed.len()
            + self.change.inserted.len()
            + self.records.iter().map(ChangeRecord::bytes).sum::<usize>()
    }
}

/// What [`absorb`] did to a gesture's records, to take it back ([`Absorbed::take_back`]): a mark of a gesture is
/// taken back along these, never a copy of every record (M6 T12d).
#[derive(Clone, Debug)]
pub(crate) enum Absorbed {
    /// It went on the end.
    Pushed,
    /// The record at this place took it, and was this before.
    Merged { at: usize, was: ChangeRecord },
    /// The record at this place took it and came to nothing, so went, and was this before: with the place (as the
    /// records are after it went) of the record its look at the owner went to, and what that one's look was.
    Dropped { at: usize, was: ChangeRecord, heir: Option<(usize, Option<String>, bool)> },
}

impl Absorbed {
    /// Takes back what [`absorb`] did to `records`, the last thing done to them.
    pub(crate) fn take_back(self, records: &mut Vec<ChangeRecord>) {
        match self {
            Self::Pushed => {
                records.pop();
            }
            Self::Merged { at, was } => records[at] = was,
            Self::Dropped { at, was, heir } => {
                if let Some((heir, guard, absorbed)) = heir {
                    records[heir].guard.was = guard;
                    records[heir].guard_absorbed = absorbed;
                }
                records.insert(at, was);
            }
        }
    }
}

/// Whether two paths could name the same value or one inside the other. A keyed
/// and a positional step may alias, even if a subsequent edit has changed the key.
fn overlaps(a: &PropertyPath, b: &PropertyPath) -> bool {
    a.steps().iter().zip(b.steps()).all(|(left, right)| {
        left == right
            || matches!((left, right), (Step::Index(_), Step::Key(_)) | (Step::Key(_), Step::Index(_)))
    })
}

/// Even disjoint fields reached by key can name another entry after a rename.
fn changes_key(record: &ChangeRecord) -> bool {
    matches!(record.path.steps(), [.., Step::Index(_) | Step::Key(_), Step::Field(field)] if matches!(field.as_str(), "name" | "id"))
}

/// Coalesce repeated independent writes. Moving a set earlier must not cross
/// a structural edit, an overlapping set, or a guard that observed its old value.
pub(crate) fn absorb(records: &mut Vec<ChangeRecord>, mut record: ChangeRecord) -> Absorbed {
    if record.op == Op::Set {
        let earlier = records
            .iter()
            .rposition(|earlier| {
                earlier.op != Op::Set
                    || changes_key(earlier)
                    || overlaps(&earlier.path, &record.path)
                    || (earlier.guard.was.is_some() && overlaps(&earlier.guard.owner, &record.path))
            })
            .filter(|at| {
                let previous = &records[*at];
                // A trailing comment in a literal remains outside the next value's span.
                // Folding that next edit into this one would discard it during replay.
                previous.op == Op::Set && previous.path == record.path && previous.new == record.old
            });
        if let Some(at) = earlier {
            let was = records[at].clone();
            let merged = &mut records[at];
            merged.new = record.new;
            merged.comments_lost += record.comments_lost;
            merged.rewrote_whole |= record.rewrote_whole;
            if merged.old != merged.new {
                return Absorbed::Merged { at, was };
            }
            let gone = records.remove(at);
            // Its look at the owner goes to the next record that relied on it.
            let heir = records
                .iter()
                .skip(at)
                .take_while(|next| next.op == Op::Set)
                .position(|next| next.guard_absorbed && next.guard.owner == gone.guard.owner)
                .map(|offset| at + offset)
                .map(|heir| {
                    let next = &mut records[heir];
                    let before = (heir, next.guard.was.take(), next.guard_absorbed);
                    next.guard.was = gone.guard.was;
                    next.guard_absorbed = gone.guard_absorbed;
                    before
                });
            return Absorbed::Dropped { at, was, heir };
        }
    }
    // Only an actual check in the same run of sets establishes this owner's identity.
    // In particular a named insertion doesn't establish the order for a later move.
    if record.op == Op::Set
        && record.guard.was.is_some()
        && records
            .iter()
            .rev()
            .take_while(|earlier| earlier.op == Op::Set && !changes_key(earlier))
            .any(|earlier| earlier.guard.was.is_some() && earlier.guard.owner == record.guard.owner)
    {
        record.guard.was = None;
        record.guard_absorbed = true;
    }
    records.push(record);
    Absorbed::Pushed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_the_smallest_splice_on_character_edges() {
        let change = Change::between("héllo wörld", "héllo wurld");
        assert_eq!((change.at, change.removed.as_str(), change.inserted.as_str()), (8, "ö", "u"));
        assert_eq!(change.undo("héllo wurld").as_deref(), Some("héllo wörld"));
        assert_eq!(change.redo("héllo wörld").as_deref(), Some("héllo wurld"));
    }

    #[test]
    fn a_change_crossing_blocks_keeps_both_character_edges() {
        for size in [0, 62, 63, 64, 4094, 4095, 4096, 4159, 8191] {
            let pad = "x".repeat(size);
            // The first pair shares a leading byte, the last a trailing byte.
            let old = format!("{pad}éâ{pad}");
            let new = format!("{pad}èaĢ{pad}");
            let change = Change::between(&old, &new);
            assert_eq!((change.at, change.removed.as_str(), change.inserted.as_str()), (size, "éâ", "èaĢ"));
            assert_eq!(change.undo(&new).as_ref(), Some(&old));
            assert_eq!(change.redo(&old).as_ref(), Some(&new));
        }
    }

    #[test]
    fn a_change_refuses_a_text_it_didnt_leave() {
        let change = Change::between("abc", "axc");
        assert_eq!(change.undo("abc"), None);
        assert_eq!(change.redo("axc"), None);
        assert_eq!(change.undo("a"), None);
    }
}
