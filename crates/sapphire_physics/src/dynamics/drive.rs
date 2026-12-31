//! What changes how a figure's parts move between two steps: a joint's own damping and its spring, a pull toward a pose, a
//! blow.
//!
//! Each takes a part as [`Figure`](super::Figure) has it and changes its state's velocity and spin, never its place. A part
//! that's led gives way to nobody: hand over one with an infinite mass and inertia.

use glam::{Quat, Vec3};
use sapphire_math::det::{held, quat_conjugate, quat_mul, quat_rotate, spin};

use super::{Part, PartState};

/// How a part is pulled toward where it should be: see [`pull`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pull {
    /// The spring's, in Hz.
    pub frequency: f32,
    /// How much of the difference between its speed and spin and the target's goes in the step, 0 to 1.
    pub share: f32,
    /// The inertia the spring is made for, kg m²: the part's own and that of what hangs from it.
    pub carried: f32,
    /// The most turn it gives in the step, N m s. Infinite for a pull that's never too weak.
    pub most: f32,
}

/// `v` through the inverse of a part's inertia, both in the world's space.
fn through_inertia(part: &Part, rotation: Quat, v: Vec3) -> Vec3 {
    quat_rotate(rotation, (1.0 / part.inertia) * quat_rotate(quat_conjugate(rotation), v))
}

/// Takes `share` of how fast two jointed parts turn against each other, 0 to 1. What they turn together stays.
pub fn damp_joint(parts: [&Part; 2], states: [&mut PartState; 2], share: f32) {
    let [parent, child] = states;
    let apart = (child.spin - parent.spin) * share;
    let turn = apart.length();
    if turn < 1e-9 {
        return;
    }
    let along = apart / turn;
    let give = along.dot(
        through_inertia(parts[0], parent.rotation, along) + through_inertia(parts[1], child.rotation, along),
    );
    if give > 0.0 {
        let impulse = apart / give;
        let turns = [(parts[0], parent.rotation), (parts[1], child.rotation)]
            .map(|(part, rotation)| through_inertia(part, rotation, impulse));
        parent.spin += turns[0];
        child.spin -= turns[1];
    }
}

/// Turns two jointed parts toward where the child is `rest` in the parent's frame, over a step, by a spring of `stiffness`
/// N m a radian. It gives slowly: with no other push, 1/e of the way is left after `seconds`. What they turn together stays.
///
/// The spring and what slows it are solved where the step ends, so it's stable however stiff it is. A spring that's weak for
/// the time it's given swings past: by over 5% if `seconds` is under 1.4 √(I / `stiffness`), where I is the moment of inertia
/// that the two feel between them.
pub fn ease(
    parts: [&Part; 2],
    states: [&mut PartState; 2],
    rest: Quat,
    stiffness: f32,
    seconds: f32,
    step: f32,
) {
    let [parent, child] = states;
    // How fast the child would turn against the parent, had neither any weight.
    let slowly = seconds + step;
    let wanted = spin(child.rotation, quat_mul(parent.rotation, rest), slowly) - (child.spin - parent.spin);
    let speed = wanted.length();
    if speed < 1e-7 {
        return;
    }
    let along = wanted / speed;
    let turned = |part: &Part, state: &PartState, v: Vec3| through_inertia(part, state.rotation, v);
    let give = along.dot(turned(parts[0], parent, along) + turned(parts[1], child, along));
    let impulse = wanted / (give + 1.0 / (stiffness * step * slowly));
    parent.spin -= turned(parts[0], parent, impulse);
    child.spin += turned(parts[1], child, impulse);
}

/// Pulls a part toward `target`'s turn over a step, and its speed and spin toward the target's own. `target`'s place isn't
/// read: joints put a part where it belongs, and a caller with a softer hold in mind sets a velocity itself.
///
/// The turn is a spring's, solved where the step ends, so it never overshoots however stiff it is.
///
/// Two things make people who lie on each other tremble, and are the caller's to keep. No part's least moment of inertia is
/// under half its greatest, or a touch spins a thin limb about its length. And no target is at a limit of the part's joint:
/// open the limit to it before the step.
pub fn pull(part: &Part, state: &mut PartState, target: &PartState, drive: &Pull, step: f32) {
    debug_assert!(part.inertia.min_element() >= 0.5 * part.inertia.max_element(), "{:?}", part.inertia);
    let velocity = state.velocity - (state.velocity - target.velocity) * drive.share;
    let mut turning = state.spin - (state.spin - target.spin) * drive.share;
    // The spin that has it on its target at the end of the step, as far as the drive's stiffness allows.
    let wanted = spin(state.rotation, target.rotation, step) - turning;
    let speed = wanted.length();
    if speed > 1e-7 {
        let axis = wanted / speed;
        let give = axis.dot(through_inertia(part, state.rotation, axis));
        let omega = std::f32::consts::TAU * drive.frequency;
        let compliance = 1.0 / (drive.carried * omega * omega * step * step);
        turning += through_inertia(part, state.rotation, held(wanted / (give + compliance), drive.most));
    }
    (state.velocity, state.spin) = (velocity, turning);
}

/// A blow of `impulse`, N s, at the point `at` of the world.
pub fn strike(part: &Part, state: &mut PartState, impulse: Vec3, at: Vec3) {
    state.velocity += impulse / part.mass;
    state.spin += through_inertia(part, state.rotation, (at - state.position).cross(impulse));
}

#[cfg(test)]
mod tests {
    use sapphire_math::det::{quat_angle_between, quat_from_axis_angle, quat_normalize};

    use super::*;
    use crate::Shape;

    const PART: Part =
        Part { shape: Shape::Sphere { radius: 0.1 }, mass: 2.0, inertia: Vec3::new(0.02, 0.03, 0.04) };

    fn turned(angle: f32) -> PartState {
        PartState { rotation: quat_from_axis_angle(Vec3::Y, angle), ..PartState::default() }
    }

    /// The turn that `part` has, about the world's axes.
    fn momentum(part: &Part, state: &PartState) -> Vec3 {
        quat_rotate(state.rotation, part.inertia * quat_rotate(quat_conjugate(state.rotation), state.spin))
    }

    #[test]
    fn a_damped_joint_keeps_the_turn_of_the_two() {
        let other = Part { inertia: Vec3::new(0.03, 0.01, 0.02), ..PART };
        let mut parent = PartState { spin: Vec3::new(1.0, -2.0, 0.5), ..turned(0.7) };
        let mut child = PartState { spin: Vec3::new(-3.0, 1.0, 2.0), ..turned(-0.4) };
        let turn = momentum(&PART, &parent) + momentum(&other, &child);
        let apart = (child.spin - parent.spin).length();
        damp_joint([&PART, &other], [&mut parent, &mut child], 0.25);
        let after = momentum(&PART, &parent) + momentum(&other, &child);
        assert!((after - turn).length() < 1e-5, "{turn} became {after}");
        assert!((child.spin - parent.spin).length() < 0.9 * apart);

        let still = Part { mass: f32::INFINITY, inertia: Vec3::INFINITY, ..PART };
        let held = parent;
        damp_joint([&still, &other], [&mut parent, &mut child], 1.0);
        assert_eq!(parent, held, "a led part gives way");
    }

    /// Two parts that nothing else turns come to rest at the spring's angle, whatever its stiffness and the step, and neither
    /// that nor their damping gives the two together a turn. A stiff one takes the time it's given, not a step.
    #[test]
    fn a_spring_turns_both_parts_and_adds_no_spin() {
        let other = Part { inertia: Vec3::new(0.003, 0.001, 0.002), ..PART };
        let rest = quat_from_axis_angle(Vec3::X, 0.4);
        for (stiffness, step) in [0.1, 3.0, 1e3, 1e8]
            .into_iter()
            .flat_map(|stiffness| [240.0, 120.0, 15.0].map(|a| (stiffness, 1.0 / a)))
        {
            let mut states = [turned(0.7), turned(-0.4)];
            let off = |[parent, child]: &[PartState; 2]| {
                quat_angle_between(child.rotation, quat_mul(parent.rotation, rest))
            };
            let (began, mut most) = (off(&states), 0.0_f32);
            for count in 0..(20.0 / step) as u32 {
                if count == (0.1 / step) as u32 && stiffness > 1e2 && step < 0.01 {
                    let left = off(&states) / began;
                    assert!((0.35..0.45).contains(&left), "{stiffness} N m/rad at {step} s: {left} is left");
                }
                let [parent, child] = &mut states;
                let turn = momentum(&PART, parent) + momentum(&other, child);
                ease([&PART, &other], [parent, child], rest, stiffness, 0.1, step);
                damp_joint([&PART, &other], [parent, child], 0.1);
                let after = momentum(&PART, parent) + momentum(&other, child);
                // Against what goes from one to the other.
                let room = 1e-6 + 1e-5 * momentum(&other, child).length();
                assert!((after - turn).length() < room, "{stiffness}: {turn} became {after}");
                for state in [parent, child] {
                    let by = state.spin * step;
                    if by.length() > 0.0 {
                        let turn = quat_from_axis_angle(by.normalize(), by.length());
                        state.rotation = quat_normalize(quat_mul(turn, state.rotation));
                    }
                }
                most = most.max(off(&states));
            }
            assert!(most < 1.05 * began, "{stiffness} N m/rad at {step} s: {most} from {began}");
            assert!(off(&states) < 0.02, "{stiffness} N m/rad at {step} s ends {} off", off(&states));
        }

        // One that's led gives way to nobody.
        let still = Part { mass: f32::INFINITY, inertia: Vec3::INFINITY, ..PART };
        let (mut parent, mut child) = (turned(0.0), turned(0.0));
        ease([&still, &other], [&mut parent, &mut child], rest, 3.0, 0.1, 0.01);
        assert_eq!(parent, turned(0.0));
        assert!(child.spin.x > 0.0);
    }

    /// A spring swings past where it rests only if it's weak for the time it's given.
    #[test]
    fn only_a_weak_spring_swings_past() {
        let still = Part { mass: f32::INFINITY, inertia: Vec3::INFINITY, ..PART };
        let (seconds, step) = (0.2, 1.0 / 120.0);
        // The most it goes past, as a share of the way, by `seconds` against √(I / stiffness).
        let past = |ratio: f32| {
            let stiffness = PART.inertia.x * (ratio / seconds) * (ratio / seconds);
            let (mut parent, mut child) = (turned(0.0), turned(0.0));
            let rest = quat_from_axis_angle(Vec3::X, 0.4);
            let mut angle = 0.0;
            (0..600).fold(0.0_f32, |most, _| {
                ease([&still, &PART], [&mut parent, &mut child], rest, stiffness, seconds, step);
                angle += child.spin.x * step;
                child.rotation = quat_from_axis_angle(Vec3::X, angle);
                most.max(angle / 0.4 - 1.0)
            })
        };
        assert!(past(0.4) > 0.3, "{}", past(0.4));
        assert!((0.02..0.05).contains(&past(1.4)), "{}", past(1.4));
        for ratio in [2.0, 5.0, 1e3] {
            assert!(past(ratio) < 1e-3, "{ratio}: {}", past(ratio));
        }
    }

    /// However stiff, a pull ends at its target and not past it, and a weak one gives no more than it may.
    #[test]
    fn a_pull_turns_toward_its_target_and_no_further() {
        let (step, target) = (1.0 / 120.0, turned(0.5));
        let after = |drive: &Pull| {
            let mut state = turned(0.0);
            pull(&PART, &mut state, &target, drive, step);
            state.spin.y * step
        };
        let stiff = Pull { frequency: 1e4, share: 1.0, carried: 0.02, most: f32::INFINITY };
        let to_the_target = spin(Quat::IDENTITY, target.rotation, step).y * step;
        assert!((after(&stiff) - to_the_target).abs() < 1e-3 * to_the_target);
        let soft = after(&Pull { frequency: 2.0, ..stiff });
        assert!(soft > 0.0 && soft < 0.05 * to_the_target, "{soft}");
        let weak = after(&Pull { most: 0.01, ..stiff });
        assert!((weak - 0.01 / PART.inertia.y * step).abs() < 1e-6, "{weak}");

        // Over a second of steps it comes to rest there.
        let mut state = turned(0.0);
        let drive = Pull { frequency: 4.0, share: 0.3, carried: 0.02, most: f32::INFINITY };
        for _ in 0..120 {
            pull(&PART, &mut state, &target, &drive, step);
            let turn = quat_from_axis_angle(Vec3::Y, state.spin.y * step);
            state.rotation = quat_mul(turn, state.rotation);
        }
        assert!(quat_angle_between(state.rotation, target.rotation) < 0.01);
    }

    #[test]
    fn a_blow_moves_and_turns_what_it_hits() {
        let mut state = turned(std::f32::consts::FRAC_PI_2);
        strike(&PART, &mut state, Vec3::Z * 3.0, Vec3::Y * 0.1);
        assert!((state.velocity - Vec3::Z * 1.5).length() < 1e-6);
        // About the world's X, which is the part's Z.
        assert!((state.spin - Vec3::X * (0.3 / 0.04)).length() < 1e-4, "{}", state.spin);
    }
}
