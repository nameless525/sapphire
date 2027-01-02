//! What a move that catches does (M7 I6): which touches catch, what whoever is held can't do, and what ends it.
//!
//! A kind of enemy's rows say it in numbers ([`GrabDef`], [`crate::Simulation::set_grabs`]): the move that catches,
//! what plays while it holds and as it lets go, how near, how far and how long. All of it is settled once a step, by
//! [`settle_grabs`], once that step's hits have landed: first what ends, then what catches. Both go by what the step
//! did and by where it left everybody, so nothing depends on who comes first among the actors.
//!
//! **A catch** is a touch of a hitbox without an attack, of a row's move, on somebody within the row's `reach` and not
//! behind whoever swings. A dodge is no exception to make here: somebody invulnerable isn't touched. One catches at
//! most once, somebody is caught by one at most, and of several the nearest has them, then the lower ID. Two can catch
//! each other. Nobody is caught further above or below than `past`, so a catch out of a jump holds if that's more than
//! the jump's height. Nobody is caught out of the water or out of a mantle, which has them in the air. The hit query
//! says of a hitbox that it touched once, so one that should still catch somebody who was too far as it touched them
//! re-arms on its later ticks.
//!
//! **Whoever is held** can fight, and swap out. They can't walk, turn with the stick, jump, climb or dodge, and their
//! own moves don't carry them ([`hold_still`]), though a blow does. Their presses of dodge and jump aren't kept for
//! later either. [`crate::actions::Controls`] goes on saying what's pressed, so a button that's still down as they get
//! free isn't a new press.
//!
//! **A dodge that came too late counts.** One pressed in the very step of the catch, or still waiting for its window
//! then, would have gone through it a moment earlier. It's the first press against the hold, and both together are one.
//! One that started a dodge on an earlier step, which isn't untouchable yet, doesn't count: the dodge plays on. With a
//! dodge that's untouchable from tick 1 on, as the shipped ones are, that takes a frozen or a slowed clock.
//!
//! **It ends** when its time is up, of which each press of dodge takes some; when they're more than `past` apart, across
//! the ground or in height; when whoever holds takes a blow that isn't absorbed or is cut out of the move that holds;
//! when whoever is held takes a heavy one or has their poise broken; and by everything that ends a grab anyway
//! ([`super::Grabs::end`]). Whoever held then lets go: the row's move plays, unless a blow's reaction does.
//!
//! **Then they're spared:** however it ended, nobody catches them or anyone of their party for the row's `spares` ticks
//! ([`Grabs::is_spared`]). Only a teleport of one of them and a restart cut that short, since they start over.
//!
//! **A brain's attack goes on** through all three moves: the rule starts the second and the third, and the brain that
//! pressed the first keeps its token, and rests afterwards as it does after any attack.

use sapphire_core::Name;
use sapphire_ecs::prelude::*;
use sapphire_math::{Vec3, det};
use sapphire_moves::{Button, GrabDef, MoveSet, Weight};

use super::{Grabs, Seizes};
use crate::actions::{Buttons, Controls};
use crate::actors::{ActorId, ActorTable};
use crate::brain::{Brain, BrainState};
use crate::controller::{CharacterController, in_water};
use crate::hits::{HitEvent, HitQuery};
use crate::intents::IntentRing;
use crate::movement::ActorTransform;
use crate::moves::{MoveLibrary, MoveOutput, MoveRunner};
use crate::party::Party;
use crate::resolve::{AppliedHit, AppliedHits, Fighter, HitOutcome};

/// The buttons that do nothing for whoever is held, but that each press of dodge shortens the grab.
pub(crate) const HELD_BACK: Buttons = Buttons::DODGE.union(Buttons::JUMP);

/// What [`settle_grabs`] reads and changes of an actor.
type Someone<'a> = (
    &'a ActorTransform,
    &'a Controls,
    &'a CharacterController,
    &'a MoveOutput,
    &'a Fighter,
    &'a mut MoveRunner,
    &'a mut IntentRing,
    &'a mut Brain,
);

/// First in [`crate::CombatSet::Movement`]: whoever is held stays where they are, whatever their own move would do. A
/// blow's push comes after this, and takes them along.
pub(crate) fn hold_still(
    table: Res<'_, ActorTable>,
    grabs: Res<'_, Grabs>,
    mut outputs: Query<'_, '_, &mut MoveOutput>,
) {
    for (_, seizes) in grabs.iter().filter(|(_, seizes)| seizes.until.is_some()) {
        if let Some(mut output) = table.entity(seizes.whom).and_then(|entity| outputs.get_mut(entity).ok()) {
            output.root_delta.translation = Vec3::ZERO;
            output.flight = false;
        }
    }
}

/// [`crate::CombatSet::Resolve`], after this step's hits have landed: see the [module docs](self).
#[allow(clippy::too_many_arguments, reason = "a system's parameters read as what it touches")]
pub(crate) fn settle_grabs(
    table: Res<'_, ActorTable>,
    clock: Res<'_, WorldClock>,
    library: Res<'_, MoveLibrary>,
    party: Res<'_, Party>,
    hits: Res<'_, HitQuery>,
    applied: Res<'_, AppliedHits>,
    mut grabs: ResMut<'_, Grabs>,
    mut actors: Query<'_, '_, Someone<'_>>,
) {
    // Nearly every fight there is. One begun by rows that have since been taken away still has to end.
    if !library.has_grabs() && grabs.is_idle() {
        return;
    }
    let tick = clock.0.ticks();
    // A member who's gone still stands for their party.
    let party_has = |id| party.slots().any(|slot| slot.actor == id);
    grabs.forget_spared(tick, |id| table.entity(id).is_some() || party_has(id));
    grabs.retain(|holder, seizes| {
        let Some(until) = &mut seizes.until else { return true };
        let (Some(held), Some(holding)) = (table.entity(seizes.whom), table.entity(holder)) else {
            return false;
        };
        let Ok((there, controls, ..)) = actors.get(held) else { return false };
        let (there, pressed) = (there.position, controls.pressed());
        let Ok((here, .., mut runner, _, mut brain)) = actors.get_mut(holding) else { return false };
        // A live edit took the row, or a move of it: there's nothing left to say how this one goes on.
        let Some(def) = rows(&library, &runner).find(|def| def.catches == seizes.by) else { return false };
        if pressed.contains(Buttons::DODGE) {
            *until = until.saturating_sub(u64::from(def.press));
        }
        let plays = runner.running_name(&library);
        let (apart, above, _) = apart(*here, there);
        let near = apart <= def.past && above <= def.past;
        let frees = |hit: &AppliedHit| shakes_off(hit, holder) || tears_loose(hit, seizes.whom);
        if tick < *until && plays == Some(def.holds) && near && !applied.0.iter().any(frees) {
            return true;
        }
        // What held can have run out in this very step, on a clock that runs faster than the world's.
        if plays.is_none() && runner.forced.is_none() {
            go_on_with(def.lets_go, &mut runner, &mut brain);
        }
        false
    });
    // Whoever is still in the move that holds and has nobody, however that ended: in this step's rule, or in a swap, a
    // fall, a teleport or a despawn of who was held.
    for (id, entity) in table.iter() {
        if grabs.of(id).is_some() || party.is_off_field(id) {
            continue;
        }
        let Ok((.., fighter, mut runner, _, mut brain)) = actors.get_mut(entity) else { continue };
        // A reaction that's to start next is what they do about it.
        if fighter.is_defeated() || runner.forced.is_some() {
            continue;
        }
        let Some(plays) = runner.running_name(&library) else { continue };
        if let Some(def) = rows(&library, &runner).find(|def| def.holds == plays) {
            go_on_with(def.lets_go, &mut runner, &mut brain);
        }
    }

    // The nearest first, each found by looking at every touch again: there are next to none, and it keeps no list.
    let mut last = None;
    while let Some((touch, def)) = nearest(&hits, &table, &library, &actors, last) {
        last = Some(touch);
        let Touch { holder, whom, .. } = touch;
        let freed = |hit: &AppliedHit| shakes_off(hit, holder) || tears_loose(hit, whom);
        if grabs.is_held(whom) || grabs.is_spared(whom, &party) || applied.0.iter().any(freed) {
            continue;
        }
        let (Some(holding), Some(held)) = (table.entity(holder), table.entity(whom)) else { continue };
        // A reaction or anything else that's to start next comes before what would play while it holds.
        if actors.get(holding).is_ok_and(|(.., runner, _, _)| runner.forced.is_some()) {
            continue;
        }
        let Ok((_, controls, controller, output, _, runner, ring, _)) = actors.get(held) else { continue };
        if output.flight || in_water(controller.state.traversal) {
            continue;
        }
        let waits = || held_back(&library, runner, ring).any(|(_, button)| button == Button::Dodge);
        let late = controls.pressed().contains(Buttons::DODGE) || waits();
        let ticks = def.ticks.saturating_sub(if late { def.press } else { 0 });
        let seizes = Seizes { whom, since: tick, by: def.catches, until: Some(tick + u64::from(ticks)) };
        let fighter = |entity| actors.get(entity).ok().map(|(_, _, _, _, fighter, ..)| fighter);
        if !grabs.begin(holder, seizes, (&table, &party), fighter) {
            continue;
        }
        if let Ok((.., mut runner, _, mut brain)) = actors.get_mut(holding) {
            go_on_with(def.holds, &mut runner, &mut brain);
        }
        if let Ok((.., runner, mut ring, _)) = actors.get_mut(held) {
            // Or one would start as soon as it could.
            loop {
                let waiting = held_back(&library, &runner, &ring).next();
                let Some((slot, _)) = waiting else { break };
                ring.remove(slot);
            }
        }
    }

    // Last, so that it's for those who were caught in this step too, and counts from the step after it: one that ends
    // in the next, by whatever, spares them for as long from then as one that ends in a hundred.
    grabs.spare_the_held(|holder, by| {
        let (.., runner, _, _) = actors.get(table.entity(holder)?).ok()?;
        let def = rows(&library, runner).find(|def| def.catches == by)?;
        Some(tick + 1 + u64::from(def.spares))
    });
}

/// A touch that catches: how near, and who whom, which is also the order they're taken in.
#[derive(Clone, Copy, Debug)]
struct Touch {
    metres: f32,
    holder: ActorId,
    whom: ActorId,
}

impl Touch {
    fn before(&self, other: &Self) -> bool {
        let order = self.metres.total_cmp(&other.metres);
        order.then(self.holder.cmp(&other.holder)).then(self.whom.cmp(&other.whom)).is_lt()
    }
}

/// The nearest touch of this step that can catch, of those after `last`, and the row whose move it's of.
fn nearest<'a>(
    hits: &HitQuery,
    table: &ActorTable,
    library: &'a MoveLibrary,
    actors: &Query<'_, '_, Someone<'_>>,
    last: Option<Touch>,
) -> Option<(Touch, &'a GrabDef)> {
    let mut best: Option<(Touch, &GrabDef)> = None;
    for event in hits.events() {
        let Some((touch, def)) = touch(event, table, library, actors) else { continue };
        if last.is_none_or(|last| last.before(&touch)) && best.is_none_or(|(best, _)| touch.before(&best)) {
            best = Some((touch, def));
        }
    }
    best
}

/// What a hit event is as a catch, if it's one: of a row's move, by a hitbox without an attack, near enough and not
/// behind whoever swings.
fn touch<'a>(
    event: &HitEvent,
    table: &ActorTable,
    library: &'a MoveLibrary,
    actors: &Query<'_, '_, Someone<'_>>,
) -> Option<(Touch, &'a GrabDef)> {
    if event.volume == HitEvent::PRIVATE_VOLUME {
        return None;
    }
    let (here, _, _, output, _, runner, ..) = actors.get(table.entity(event.attacker)?).ok()?;
    let volume = output.volumes.get(usize::from(event.volume))?;
    let mv = library.get(volume.at)?;
    let def = rows(library, runner).find(|def| def.catches == mv.name())?;
    if mv.hitboxes.get(volume.hitbox as usize)?.attack.is_some() {
        return None;
    }
    let (there, ..) = actors.get(table.entity(event.target)?).ok()?;
    let (metres, above, ahead) = apart(*here, there.position);
    let touch = Touch { metres, holder: event.attacker, whom: event.target };
    (metres <= def.reach && above <= def.past && ahead).then_some((touch, def))
}

/// The rows of an actor's kind that its moves, as they are now, can play.
fn rows<'a>(library: &'a MoveLibrary, runner: &MoveRunner) -> impl Iterator<Item = &'a GrabDef> + use<'a> {
    runner.set().into_iter().flat_map(|set| library.grabs(set))
}

/// How many metres `there` is from somebody, across the ground and then above or below, and whether it's anywhere but
/// behind them.
fn apart(from: ActorTransform, there: Vec3) -> (f32, f32, bool) {
    let apart = there - from.position;
    let facing = det::rotate_y(Vec3::Z, from.yaw);
    let across = (apart.x * apart.x + apart.z * apart.z).sqrt();
    (across, apart.y.abs(), apart.x * facing.x + apart.z * facing.z >= 0.0)
}

/// Whether a hit on `holder` makes them let go: any that isn't absorbed.
fn shakes_off(hit: &AppliedHit, holder: ActorId) -> bool {
    hit.event.target == holder && hit.outcome != HitOutcome::Absorbed
}

/// Whether a hit on `held` tears them loose: a heavy one that isn't absorbed, or one that breaks their poise.
fn tears_loose(hit: &AppliedHit, held: ActorId) -> bool {
    let heavy = hit.attack.weight == Weight::Heavy && hit.outcome != HitOutcome::Absorbed;
    hit.event.target == held && (heavy || hit.outcome == HitOutcome::PoiseBroken)
}

/// Starts `name` on the next step, as part of the attack that a brain is on, if it's on one: it takes any other move for
/// a reaction, and another enemy would have its token while this one still holds.
fn go_on_with(name: Name, runner: &mut MoveRunner, brain: &mut Brain) {
    runner.force(name);
    if let BrainState::Attacking { serial } = &mut brain.state {
        // A forced start comes first in the next step, so this is which playing it will be.
        *serial = runner.started.wrapping_add(1);
    }
}

/// The presses of [`HELD_BACK`] that are waiting for a window, each by its place among all that are.
fn held_back<'a>(
    library: &'a MoveLibrary,
    runner: &MoveRunner,
    ring: &'a IntentRing,
) -> impl Iterator<Item = (usize, Button)> + use<'a> {
    let set: Option<&MoveSet> = runner.set().and_then(|set| library.current(set));
    ring.iter().enumerate().filter_map(move |(slot, press)| {
        let button = set?.intent(press.name)?.1.button?;
        HELD_BACK.contains(button.into()).then_some((slot, button))
    })
}
