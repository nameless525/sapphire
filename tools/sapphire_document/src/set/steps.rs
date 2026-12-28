//! Steps of several documents at once (M6 T2): what one edit of a selection across documents, or a placement
//! moved with the colliders it names, comes to.
//!
//! Each document keeps its own history, so each still says what's unsaved of its own file and its undo works
//! after a save of it alone. A [`SetStep`] is laid over them: the step it made in each document it touched, by
//! the [`StepId`] that step has there. [`DocumentSet::undo`] of a document whose next undo is a part of one
//! undoes every part, and only if each is its document's next undo; otherwise it's refused, naming the document
//! with edits of its own since, as its own undo goes first. [`DocumentSet::redo`] is the same the other way. A
//! step of one document alone is that document's, as it always was. Godot 4's editor undo has this shape: a
//! history per scene and one for what spans them.
//!
//! A set step is made by a gesture of the set's ([`DocumentSet::begin_gesture`] to [`DocumentSet::end_gesture`],
//! or [`DocumentSet::together`]): each document edited through [`DocumentSet::edit`] joins it with a gesture of
//! its own under the set's label, and at its end every document that changed has one step, which are one set
//! step if there are several.
//!
//! What it can't keep: a part a document no longer holds where undo (or redo) would find it, because its
//! document closed, the cap or a new edit let it go, a rebase laid it back as a step of its own, or that part
//! was undone or redone alone ([`DocumentSet::any_mut`]). A *bound* set step, whose parts hold each other to
//! what a cook checks (a placement and the colliders it names, [`crate::edit_with_colliders`]), is then refused
//! both ways ([`HistoryError::Gone`]): half of it would split what the cook refuses apart. Any other falls
//! apart: this document's part goes alone, as its own step, and [`Took::Apart`] names the documents left out,
//! for the editor to say so. A journal keeps each document's steps, not the set's, so a set step taken back
//! from one is its documents' steps, each undone alone.

use std::path::PathBuf;

use sapphire_assets::AssetId;

use super::DocumentSet;
use crate::binary::BinaryDocument;
use crate::document::{Mark, StepId};
use crate::journal::{JournalEntry, LayerMove, Unsaved};
use crate::set::AnyDocument;

thread_local! {
    /// The bytes the marks of [`DocumentSet::together`] have copied on this thread: see [`mark_bytes`].
    static MARK_BYTES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many bytes the marks an edit inside a gesture takes to roll back to have copied of their documents on this
/// thread (M6 T12d): none of a text's, so a drag's frame copies nothing of its zone. It only grows: a caller reads
/// it before and after the work it counts.
#[must_use]
pub fn mark_bytes() -> u64 {
    MARK_BYTES.with(std::cell::Cell::get)
}

/// One step of undo across several documents (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetStep {
    pub label: String,
    /// Each document it touched, with the ID of its step there, in ID order.
    pub parts: Vec<(AssetId, StepId)>,
    /// Whether its parts can't go apart: then a part gone refuses it, where another falls apart.
    pub bound: bool,
    /// An identity shared by all journal entries of a layer move, even across repeated recovery.
    movement: Option<AssetId>,
    /// Parts that haven't been recovered yet. Their reserved step IDs can't match any open file.
    waiting: Vec<AssetId>,
}

impl SetStep {
    /// A recovery over an unknown base has no undo position. Its journal still establishes the
    /// joint save, even if it cannot establish a joint undo.
    fn active(
        &self,
        files: &std::collections::BTreeMap<AssetId, super::OpenFile>,
        id: AssetId,
        part: StepId,
    ) -> bool {
        files.get(&id).is_some_and(|file| {
            file.document.holds(part, false)
                || file.document.holds(part, true)
                || self.movement.is_some_and(|key| file.pending_moves.contains(&key))
        })
    }

    /// An incomplete move has no rollback until its other parts arrive. Closing all of the
    /// recovered parts explicitly discards them. Closing an unrelated copy touches none of them.
    #[must_use]
    pub fn discards_incomplete_move(&self, closes: &[AssetId]) -> bool {
        let mut present = self.parts.iter().map(|(id, _)| id).filter(|id| !self.waiting.contains(id));
        !self.waiting.is_empty()
            && (present.clone().all(|id| closes.contains(id)) || present.all(|id| !closes.contains(id)))
    }
}

/// What an undo or a redo of the set's did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Took {
    /// There was nothing to take.
    Nothing,
    /// A step of the document's own, or a set step whole.
    Step,
    /// This document's part went alone. `left` names every untouched document, including any
    /// that still held their part of the step.
    Apart { label: String, left: Vec<PathBuf> },
}

impl Took {
    /// Whether any text moved.
    #[must_use]
    pub const fn moved(&self) -> bool {
        !matches!(self, Self::Nothing)
    }
}

/// A gesture of the set's, under way.
#[derive(Clone, Debug)]
pub(super) struct SetGesture {
    label: String,
    /// The documents it has edited, in the order they joined, each with its next undo before it did.
    joined: Vec<(AssetId, Option<StepId>)>,
    /// Whether what it makes is a bound set step.
    bound: bool,
    movement: Option<AssetId>,
}

/// Why a set step wasn't undone or redone. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HistoryError {
    /// Another document it touched has a step of its own to take first.
    #[error("`{label}` changed {} too, which has {} of its own to take first", path.display(), if *redo { "a redo" } else { "edits" })]
    Later { label: String, path: PathBuf, redo: bool },
    /// What a bound step did to another document is gone from where that document's history would find it, so
    /// it can't be taken whole, and half of it would split what a cook holds together.
    #[error(
        "`{label}` can't be {}: what it did to {} is gone from that document's history, and half of it would \
         leave the two apart",
        if *redo { "redone" } else { "undone" },
        path.display()
    )]
    Gone { label: String, path: PathBuf, redo: bool },
}

impl DocumentSet {
    /// Starts a gesture of the set's: every document edited through [`Self::edit`] until [`Self::end_gesture`]
    /// has one step, under `label`, and several are one [`SetStep`]. One under way ends first, as does each
    /// document's own.
    pub fn begin_gesture(&mut self, label: &str) {
        self.end_gesture();
        self.gestures += 1;
        self.gesture =
            Some(SetGesture { label: label.to_owned(), joined: Vec::new(), bound: false, movement: None });
    }

    /// Whether the set has a gesture under way.
    #[must_use]
    pub const fn in_gesture(&self) -> bool {
        self.gesture.is_some()
    }

    /// A count of the set's gestures begun and ended (M6 T20), which changes whenever one ends, however it ends,
    /// and whenever one begins: a caller that holds a gesture open across commands it didn't write (an editor
    /// script's step) compares it to see that none of them ended the gesture and began another, which
    /// [`Self::in_gesture`] alone can't tell. Only the set's gesture is counted: a document's own (a rebase on a
    /// change from disk, [`Self::move_to`], a save's mark) begins and ends without moving it.
    #[must_use]
    pub const fn gestures(&self) -> u64 {
        self.gestures
    }

    /// A document to edit, which joins the set's gesture if one is under way: how an edit of several documents
    /// is one step. Edits through [`Self::any_mut`] are steps of their document alone.
    pub fn edit(&mut self, id: AssetId) -> Option<&mut (dyn AnyDocument + 'static)> {
        self.files.get(&id)?.document.as_text()?;
        self.join(id);
        self.files.get_mut(&id)?.document.as_text_mut()
    }

    /// A binary document to write (M6 T13a), which joins the set's gesture as [`Self::edit`] does: how a stroke
    /// across cells, touching several tiles, is one step.
    pub fn edit_binary(&mut self, id: AssetId) -> Option<&mut BinaryDocument> {
        self.binary(id)?;
        self.join(id);
        self.binary_mut(id)
    }

    /// Joins a document to the set's gesture under way, if it hasn't joined, with a gesture of its own.
    fn join(&mut self, id: AssetId) {
        let (Some(file), Some(gesture)) = (self.files.get_mut(&id), &mut self.gesture) else { return };
        if !gesture.joined.iter().any(|(joined, _)| *joined == id) {
            file.document.end_gesture();
            gesture.joined.push((id, file.document.undo_id()));
            file.document.begin_gesture(&gesture.label);
        }
    }

    /// Makes the set step the gesture under way will make a bound one ([`SetStep::bound`]).
    pub(crate) fn bind_gesture(&mut self) {
        if let Some(gesture) = &mut self.gesture {
            gesture.bound = true;
        }
    }

    pub(crate) fn bind_layer_move(&mut self) -> Result<(), crate::identity::IdentityError> {
        if let Some(gesture) = &mut self.gesture {
            if gesture.movement.is_none() {
                gesture.movement = Some(crate::identity::new_id()?);
            }
            gesture.bound = true;
        }
        Ok(())
    }

    pub(crate) fn moving_layers(&self) -> bool {
        self.gesture.as_ref().is_some_and(|gesture| gesture.movement.is_some())
    }

    /// The file's part in each unsaved move. Keep the other parts' IDs even when only this file
    /// has been recovered. An open, unedited copy of a layer is not the missing insertion.
    pub(crate) fn layer_moves(&self, id: AssetId) -> Vec<LayerMove> {
        let Some(file) = self.any(id) else { return Vec::new() };
        let ids = std::cell::LazyCell::new(|| file.unsaved_ids());
        let mut moves = Vec::new();
        for step in &self.steps {
            let Some(key) = step.movement else { continue };
            let Some(&(_, part)) = step.parts.iter().find(|(member, _)| *member == id) else { continue };
            if !self.files[&id].pending_moves.contains(&key) {
                continue;
            }
            let members: Vec<_> = step
                .parts
                .iter()
                .map(|(member, _)| *member)
                .filter(|member| self.binary(*member).is_none())
                .collect();
            if members.len() > 1 {
                let saved = members
                    .iter()
                    .copied()
                    .filter(|member| {
                        !step.waiting.contains(member)
                            && !self.files.get(member).is_some_and(|file| file.pending_moves.contains(&key))
                    })
                    .collect();
                moves.push(LayerMove { key, members, saved, at: ids.iter().position(|held| *held == part) });
            }
        }
        if let Some(gesture) = &self.gesture
            && let Some(key) = gesture.movement
        {
            let mut members: Vec<_> = gesture
                .joined
                .iter()
                .map(|(member, _)| *member)
                .filter(|member| {
                    self.any(*member).is_some_and(|doc| {
                        doc.in_gesture() && doc.undo_id().is_none() && doc.undo_label().is_some()
                    })
                })
                .collect();
            if members.len() > 1 && members.contains(&id) {
                members.sort_unstable();
                moves.push(LayerMove {
                    key,
                    members,
                    saved: Vec::new(),
                    at: file.unsaved_mark().map(|_| ids.len()),
                });
            }
        }
        moves
    }

    /// Reserve missing parts so a partial recovery can't undo or save one side. Only the matching
    /// operation in another offer can fill them, even across two sessions editing the same files.
    pub(super) fn restore_layer_moves(&mut self, entry: &JournalEntry, ids: &[StepId]) -> Result<(), String> {
        let mut seen = std::collections::BTreeSet::new();
        let mut positions = std::collections::BTreeSet::new();
        for movement in &entry.moves {
            if movement.members.len() < 2
                || !movement.pending().any(|member| member == entry.id)
                || !movement.members.windows(2).all(|pair| pair[0] < pair[1])
                || !movement.saved.windows(2).all(|pair| pair[0] < pair[1])
                || !movement.saved.iter().all(|id| movement.members.contains(id))
                || !seen.insert(movement.key)
                || movement.at.is_some_and(|at| {
                    !positions.insert(at)
                        || !matches!(&entry.unsaved, Unsaved::Steps(steps) if at < steps.len())
                })
                || self.steps.iter().any(|step| {
                    step.movement == Some(movement.key)
                        && step.parts.iter().map(|(member, _)| *member).ne(movement.members.iter().copied())
                })
            {
                return Err("inconsistent layer move in the journal".to_owned());
            }
        }
        for movement in &entry.moves {
            let step = match self.steps.iter_mut().find(|step| step.movement == Some(movement.key)) {
                Some(step) => step,
                None => {
                    let label = match (&entry.unsaved, movement.at) {
                        (Unsaved::Steps(steps), Some(at)) => steps.get(at).map(|step| step.label.clone()),
                        _ => None,
                    };
                    self.steps.push(SetStep {
                        label: label.unwrap_or_else(|| "move to a layer".to_owned()),
                        parts: movement.members.iter().map(|id| (*id, StepId::next())).collect(),
                        bound: true,
                        movement: Some(movement.key),
                        waiting: movement.members.clone(),
                    });
                    self.steps.last_mut().expect("just added")
                }
            };
            // Keep a reserved step for a saved member. Its absence rules out undoing the
            // other side, but does not block saving the remaining edits.
            step.waiting.retain(|id| *id != entry.id && !movement.saved.contains(id));
        }
        self.rebind_layer_moves(entry.id, &entry.moves, |at| ids.get(at).copied());
        Ok(())
    }

    pub(super) fn rebind_layer_moves(
        &mut self,
        id: AssetId,
        moves: &[LayerMove],
        step_at: impl Fn(usize) -> Option<StepId>,
    ) {
        for movement in moves {
            if let Some(held) = movement.at.and_then(&step_at)
                && let Some(step) = self.steps.iter_mut().find(|step| step.movement == Some(movement.key))
                && let Some((_, part)) = step.parts.iter_mut().find(|(member, _)| *member == id)
            {
                *part = held;
            }
        }
    }

    /// Follow pending moves through a clean intermediate. It still holds both undo steps.
    /// A saved step ends the chain, as does a move that was undone before it was saved.
    fn move_group(&self, id: AssetId) -> (bool, Option<AssetId>) {
        let mut seen = std::collections::BTreeSet::new();
        let mut pending = vec![id];
        let mut dirty = false;
        while let Some(member) = pending.pop() {
            if !seen.insert(member) {
                continue;
            }
            dirty |= self.is_dirty(member);
            for movement in self.layer_moves(member) {
                if let Some(step) = self.steps.iter().find(|step| step.movement == Some(movement.key))
                    && let Some(missing) = step.waiting.first()
                {
                    return (true, Some(*missing));
                }
                pending.extend(movement.pending());
            }
        }
        (dirty, None)
    }

    /// An object can pass through a layer and leave its text unchanged. Keep that layer's
    /// steps while a connected file is dirty or still waiting for recovery.
    #[must_use]
    pub fn bridges_moves(&self, id: AssetId) -> bool {
        self.files.get(&id).is_some_and(|file| {
            (!file.pending_moves.is_empty() || (self.moving_layers() && file.document.in_gesture()))
                && !file.document.is_dirty()
                && self.move_group(id).0
        })
    }

    pub(super) fn check_layer_moves(&self, id: AssetId) -> Result<(), super::SetError> {
        if self.steps.iter().any(|step| !step.waiting.is_empty())
            && let Some(missing) = self.move_group(id).1
        {
            return Err(super::SetError::IncompleteMove { path: self.path_of(missing) });
        }
        Ok(())
    }

    /// Ends the set's gesture, and every document's own: each document it changed has one step, and several are
    /// one [`SetStep`].
    pub fn end_gesture(&mut self) {
        let gesture = self.gesture.take();
        if gesture.is_some() {
            self.gestures += 1;
        }
        for file in self.files.values_mut() {
            file.document.end_gesture();
        }
        let Some(SetGesture { label, joined, bound, movement }) = gesture else { return };
        let mut parts: Vec<(AssetId, StepId)> = joined
            .into_iter()
            .filter_map(|(id, before)| {
                let after = self.files.get(&id)?.document.undo_id()?;
                (Some(after) != before).then_some((id, after))
            })
            .collect();
        if parts.len() > 1 {
            parts.sort_unstable();
            self.prune_steps();
            if let Some(key) = movement {
                for (id, _) in &parts {
                    self.files.get_mut(id).expect("joined").cross_layer_move(key);
                }
            }
            self.steps.push(SetStep { label, parts, bound, movement, waiting: Vec::new() });
        }
    }

    /// Lets go of the set steps no document open holds a part of any more.
    pub(super) fn prune_steps(&mut self) {
        let files = &self.files;
        self.steps.retain(|step| step.parts.iter().any(|&(id, part)| step.active(files, id, part)));
    }

    /// Takes back the set's gesture, and every document's own, to where each began.
    pub fn cancel_gesture(&mut self) -> bool {
        if self.gesture.take().is_some() {
            self.gestures += 1;
        }
        let mut taken = false;
        for file in self.files.values_mut() {
            if file.document.in_gesture() {
                let revision = file.document.revision();
                file.document.cancel_gesture();
                taken |= revision != file.document.revision();
            }
        }
        taken
    }

    /// Runs `edit` as one edit of every document it edits through [`Self::edit`]: all of it lands, or none of it
    /// does and every text is as it was. It's a step of its own, under `label`, or part of the set's gesture if
    /// one is under way.
    pub fn together<R, E>(
        &mut self,
        label: &str,
        edit: impl FnOnce(&mut Self) -> Result<R, E>,
    ) -> Result<R, E> {
        let Some(gesture) = &self.gesture else {
            self.begin_gesture(label);
            let result = edit(self);
            match result {
                Ok(_) => self.end_gesture(),
                Err(_) => {
                    self.cancel_gesture();
                }
            }
            return result;
        };
        let bound = gesture.bound;
        let movement = gesture.movement;
        let marked: Vec<AssetId> = gesture.joined.iter().map(|(id, _)| *id).collect();
        let marks: Vec<(AssetId, Mark)> = crate::spans::timed(crate::spans::Part::Marks, || {
            marked
                .iter()
                .filter_map(|id| {
                    let document = &mut self.files.get_mut(id)?.document;
                    document.hold_log();
                    Some((*id, document.mark()))
                })
                .collect()
        });
        let copied: usize = marks.iter().map(|(_, mark)| mark.bytes()).sum();
        MARK_BYTES.with(|bytes| bytes.set(bytes.get() + copied as u64));
        let result = edit(self);
        if result.is_err() {
            let joined = self.gesture.as_mut().map(|gesture| std::mem::take(&mut gesture.joined));
            let mut kept = Vec::new();
            for (id, before) in joined.into_iter().flatten() {
                let Some(file) = self.files.get_mut(&id) else { continue };
                match marks.iter().position(|(marked, _)| *marked == id) {
                    Some(at) => {
                        file.document.roll_back(marks[at].1.clone());
                        kept.push((id, before));
                    }
                    // It joined for this edit: back to where it joined, and out of the gesture.
                    None => file.document.cancel_gesture(),
                }
            }
            if let Some(gesture) = &mut self.gesture {
                gesture.joined = kept;
                gesture.bound = bound;
                gesture.movement = movement;
            }
        }
        // Each document's hold let go: with the outermost edit's, its log goes too, its marks done with (M6 T12d).
        for (id, _) in &marks {
            if let Some(file) = self.files.get_mut(id) {
                file.document.release_log();
            }
        }
        result
    }

    /// The set step `id`'s next undo (or with `redo`, its next redo) is a part of, if it's one.
    #[must_use]
    pub fn set_step(&self, id: AssetId, redo: bool) -> Option<&SetStep> {
        let document = &self.files.get(&id)?.document;
        let next = if redo { document.redo_id() } else { document.undo_id() }?;
        self.steps.iter().rev().find(|step| step.parts.contains(&(id, next)))
    }

    /// Takes back `id`'s last step, or the set step it's a part of: whole, or apart if it can't be and isn't
    /// bound (see the [module docs](self)). A gesture under way ends first.
    pub fn undo(&mut self, id: AssetId) -> Result<Took, HistoryError> {
        self.take(id, false)
    }

    /// Does again `id`'s last undone step, or the set step it's a part of, as [`Self::undo`] takes one back.
    pub fn redo(&mut self, id: AssetId) -> Result<Took, HistoryError> {
        self.take(id, true)
    }

    fn take(&mut self, id: AssetId, redo: bool) -> Result<Took, HistoryError> {
        self.end_gesture();
        if !self.files.contains_key(&id) {
            return Ok(Took::Nothing);
        }
        let Some(step) = self.set_step(id, redo).cloned() else {
            return Ok(if self.own(id, redo) { Took::Step } else { Took::Nothing });
        };
        // A part not where this way finds it: gone from its document, or taken that way on its own already.
        let missing: Vec<AssetId> = step
            .parts
            .iter()
            .filter(|(other, part)| !self.holds(*other, *part, redo))
            .map(|(other, _)| *other)
            .collect();
        if let Some(first) = missing.first() {
            if step.bound {
                return Err(HistoryError::Gone { label: step.label, path: self.path_of(*first), redo });
            }
            self.steps.retain(|kept| *kept != step);
            self.own(id, redo);
            let left = step
                .parts
                .iter()
                .filter(|(other, _)| *other != id)
                .map(|(other, _)| self.path_of(*other))
                .collect();
            return Ok(Took::Apart { label: step.label, left });
        }
        for (other, part) in &step.parts {
            let document = &self.files[other].document;
            let next = if redo { document.redo_id() } else { document.undo_id() };
            if next != Some(*part) {
                let path = self.files[other].path.clone();
                return Err(HistoryError::Later { label: step.label.clone(), path, redo });
            }
        }
        for (other, _) in &step.parts {
            self.own(*other, redo);
            if let Some(key) = step.movement {
                self.files.get_mut(other).expect("held").cross_layer_move(key);
            }
        }
        Ok(Took::Step)
    }

    /// Undoes or redoes a step of `id`'s own.
    fn own(&mut self, id: AssetId, redo: bool) -> bool {
        self.files
            .get_mut(&id)
            .is_some_and(|file| if redo { file.document.redo() } else { file.document.undo() })
    }

    /// Whether document `id` is open and holds step `part` in its undo, or with `redo` in its redo.
    fn holds(&self, id: AssetId, part: StepId, redo: bool) -> bool {
        self.files.get(&id).is_some_and(|file| file.document.holds(part, redo))
    }

    /// Where document `id` is, open or not, for a person to read.
    fn path_of(&self, id: AssetId) -> PathBuf {
        self.files
            .get(&id)
            .map(|file| file.path.clone())
            .or_else(|| self.sidecars.source_of(id))
            .unwrap_or_else(|| PathBuf::from(id.to_string()))
    }

    /// The other documents open that a set step joins to `id`, whose edits a save of `id` alone would leave
    /// apart from its own: what an editor saves with it.
    #[must_use]
    pub fn joined(&self, id: AssetId) -> Vec<AssetId> {
        let mut joined: Vec<AssetId> = self
            .steps
            .iter()
            .filter(|step| step.parts.iter().any(|(part_of, _)| *part_of == id))
            // A last part can be evicted by an edit through an individual document
            // between calls to prune_steps. A group with neither history nor a recovery joins nothing.
            .filter(|step| step.parts.iter().any(|&(member, part)| step.active(&self.files, member, part)))
            .flat_map(|step| step.parts.iter().map(|(other, _)| *other))
            .filter(|other| *other != id && self.files.contains_key(other))
            .collect();
        joined.sort_unstable();
        joined.dedup();
        joined
    }

    /// Set steps, oldest first, including any whose last part was evicted since pruning.
    #[must_use]
    pub fn set_steps(&self) -> &[SetStep] {
        &self.steps
    }

    /// Whether history or a pending recovery still requires this part to stay with its group.
    #[must_use]
    pub fn active_part(&self, step: &SetStep, id: AssetId, part: StepId) -> bool {
        step.active(&self.files, id, part)
    }
}
