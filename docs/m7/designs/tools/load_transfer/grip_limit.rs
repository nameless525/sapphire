//! Optional offline pressure proposal for the inn's four opposed grip sites.
//! Never edits a live grip, a fixture, a receipt, or the Stage. The only
//! authorized outputs here are certificates for the sampled mechanics model.
use crate::certify::{Closure, Dual, Fault};
use crate::dynamics::{produce, Candidate, Moments, CAP, LIMITS};
use crate::math::V;
use crate::scene::{grip_offset, sample, schedule, Route, Sample, Schedule, DEN, FULL, HALF, LAST, PATCH};

pub struct Solution {
    pub field: Candidate,
    pub proof: Closure,
    pub joint: Moments,
    pub rebalanced: bool,
}

// Bind the problem independently of any force correction. Only the material
// numbers may vary in this study. Every other control comes from the source.
fn build(route: Route, tick: u16, mu: [u16; 2]) -> Result<([Sample; 3], Schedule, Candidate), Fault> {
    if tick > LAST || mu.iter().any(|&v| v > 1500) {
        return Err(Fault::Domain);
    }
    let t = i32::from(tick);
    let read = |k| sample(k, route).ok_or(Fault::Domain);
    let clip = [read(t - 1)?, read(t)?, read(t + 1)?];
    let plan = schedule(t, route);
    let proposal = produce(clip, t, &plan, mu)?;
    Ok((clip, plan, proposal))
}

// In cup coordinates the grip acts at (x*a, h, z*b), x,z = +/-1.
// The two sites in one column must supply (Y + x*h*X/a)/2 vertically.
// Relieve the more heavily loaded column of all other tangential work.
// Both columns still contribute normal pressure. The lighter column handles
// the net normal force, the X force and the remaining roll and yaw moments.
fn rebalance(
    clip: &[Sample; 3],
    plan: &Schedule,
    candidate: &mut Candidate,
    actor: usize,
) -> Result<(), Fault> {
    let p = &candidate.problem;
    let first = 18 + 4 * actor as u16;
    let mut sites = p.sites[..p.ns].iter().enumerate().filter(|(_, s)| s.body == 2);
    if plan.shares[actor] != DEN || plan.units[actor] != FULL {
        return Err(Fault::Order);
    }
    let cup = clip[1].cup;
    let item = clip[1].item_demand(clip[0], clip[2]);
    let V(fx, fy, fz) = cup.inverse().rotate(item.f);
    let h = grip_offset(actor).1;
    let shift = h * fx / PATCH;
    let heavy = if fy * shift >= 0. { 1. } else { -1. };
    let twist = (item.m.1 - PATCH * heavy * fz) / HALF.2;
    // Retain the producer's 1 mN rounding margin on the normal pressure cap.
    let preload = f64::from(CAP) / 1e6 - 0.001;
    for (j, (x, z)) in [(-1., -1.), (1., -1.), (-1., 1.), (1., 1.)]
        .into_iter()
        .enumerate()
    {
        let (i, site) = sites.next().ok_or(Fault::Order)?;
        if (site.id, site.other, site.cap) != (first + j as u16, actor as u8, CAP) {
            return Err(Fault::Order);
        }
        let vertical = (fy + x * shift) * 0.25;
        let force = if x == heavy {
            V(0., vertical, -z * preload)
        } else {
            V(
                (fx + z * twist) * 0.5,
                vertical + z * h * fz / (2. * HALF.2),
                -z * (preload - (z * fz).max(0.)),
            )
        };
        let world = cup.rotate(force);
        if !world.bounded(2000.) {
            return Err(Fault::Domain);
        }
        candidate.field[i] = world.quantize(1e6);
    }
    if sites.next().is_some() {
        return Err(Fault::Order);
    }
    Ok(())
}

/// Try the original proposal first. Only a slipping solo grip gets a second
/// attempt. A failed proposal remains unresolved. No share or cap is relaxed.
pub fn check_tick(route: Route, tick: u16, mu: [u16; 2]) -> Result<Solution, Fault> {
    let (clip, plan, mut field) = build(route, tick, mu)?;
    let mut rebalanced = false;
    let (proof, joint) = match field.verify_motion(&plan, &clip, &LIMITS) {
        Err(fault @ Fault::Slip(id @ 18..=25)) => {
            let actor = usize::from((id - 18) / 4);
            if plan.shares[actor] != DEN || plan.units.iter().filter(|&&v| v == FULL).count() != 1 {
                return Err(fault);
            }
            rebalance(&clip, &plan, &mut field, actor)?;
            rebalanced = true;
            field.verify_motion(&plan, &clip, &LIMITS)?
        }
        other => other?,
    };
    Ok(Solution {
        field,
        proof,
        joint,
        rebalanced,
    })
}

/// One fixed trial twist on the direct descent. A positive result rules out
/// every pressure assignment on this sampled take. Zero or less proves nothing.
pub fn braking_gap(receiver_mu: u16) -> Result<i128, Fault> {
    let (_, _, proposal) = build(Route::Direct, 180, [500, receiver_mu])?;
    let mut axis = Dual::default();
    // Translation plus spin close to the turn about the lighter column.
    // The checker uses the exact stored site geometry and all tolerances.
    axis[2] = [-103, 75, 20, 715, 0, 3678];
    proposal.problem.gap(&axis)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        dynamics,
        episode::{fixture, Ledger, Stage},
    };

    #[test]
    fn force_alone_misses_the_braking_failure() {
        let (_, plan, out) = build(Route::Direct, 180, [500, 465]).unwrap();
        assert_eq!(plan.shares, [0, DEN, 0]);
        assert_eq!(out.problem.bodies[2].force, [-1_468_344, 21_261_090, 0]);
        let mut axis = Dual::default();
        axis[2][1] = 1;
        assert!(out.problem.gap(&axis).unwrap() < 0);
        assert_eq!(braking_gap(465), Ok(1_598_886_997_637_212));
        assert!(braking_gap(466).unwrap() < 0);
        assert!(dynamics::solo(392).unwrap() > 0);
        assert!(check_tick(Route::Direct, 193, [500, 393]).is_ok());
        assert!(braking_gap(393).unwrap() > 0);
        assert!(check_tick(Route::Direct, 180, [500, 465]).is_err());
    }

    #[test]
    fn complete_direct_take_at_the_first_feasible_thousandth() {
        // Exhaust the supported integer range above the lower certificate.
        // This checks even the changing preloads on the original fast path.
        let mut fixes = [0; 7];
        for mu in 466..=1500 {
            let mut n = 0;
            for tick in 0..=LAST {
                let solved = check_tick(Route::Direct, tick, [500, mu]).unwrap();
                n += usize::from(solved.rebalanced);
            }
            if mu <= 472 {
                fixes[usize::from(mu - 466)] = n;
            } else {
                assert_eq!(n, 0);
            }
        }
        assert_eq!(fixes, [6, 6, 4, 4, 3, 1, 0]);
    }

    #[test]
    fn only_four_site_forces_change_and_the_entire_verifier_runs_again() {
        for tick in 0..=LAST {
            let mu = [500, 466];
            let (clip, plan, mut old) = build(Route::Direct, tick, mu).unwrap();
            let solved = check_tick(Route::Direct, tick, mu).unwrap();
            assert_eq!(solved.rebalanced, (177..=182).contains(&tick));
            if solved.rebalanced {
                assert!(matches!(old.verify(&plan), Err(Fault::Slip(23 | 25))));
                let mut changed = 0;
                for (site, (a, b)) in old
                    .problem
                    .sites
                    .iter()
                    .zip(old.field.iter_mut().zip(solved.field.field))
                {
                    if (22..=25).contains(&site.id) {
                        assert_ne!(*a, b);
                        *a = b;
                        changed += 1;
                    }
                }
                assert_eq!(changed, 4);
            }
            assert_eq!(old, solved.field);
            assert_eq!(
                old.verify_motion(&plan, &clip, &LIMITS),
                Ok((solved.proof, solved.joint))
            );
        }
    }

    #[test]
    fn existing_receipts_and_failed_requests_keep_their_meaning() {
        for route in [Route::Direct, Route::Cancel, Route::Table] {
            let mut ledger = Ledger::new(route);
            let mut stage = Stage::bind(route).unwrap();
            for tick in 0..=LAST {
                let frame = stage.advance(ledger.confirm(route).unwrap()).unwrap();
                let solved = check_tick(route, tick, fixture(route).mu).unwrap();
                assert!(!solved.rebalanced);
                assert_eq!(
                    (solved.field, solved.proof, solved.joint),
                    (frame.field, frame.proof, frame.joint)
                );
            }
        }
        assert!(matches!(
            check_tick(Route::Direct, 100, [500, 1]),
            Err(Fault::Slip(_))
        ));
        assert!(matches!(
            check_tick(Route::Direct, 193, [500, 250]),
            Err(Fault::Slip(_))
        ));
        assert!(matches!(
            check_tick(Route::Direct, LAST + 1, [500, 500]),
            Err(Fault::Domain)
        ));
        assert!(matches!(
            check_tick(Route::Direct, 0, [500, 1501]),
            Err(Fault::Domain)
        ));
    }
}
