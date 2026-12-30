// What a driven cylinder does to the bodies it runs into (sj_solids_drive): which way it pushes one, and how fast one may
// leave it.
#pragma once

#include "library.h"
#include "solver.h"

#include <Jolt/Physics/Body/Body.h>
#include <Jolt/Physics/Collision/CollideShape.h>
#include <Jolt/Physics/Collision/ContactListener.h>
#include <Jolt/Physics/PhysicsSystem.h>

// Whether it's such a cylinder.
inline bool IsKicker(const JPH::Body &body)
{
    return body.IsKinematic() && body.GetShape()->GetSubType() == JPH::EShapeSubType::Cylinder;
}

// How a body that falls meets one in a step of this many seconds. Jolt asks through SetSimCollideBodyVsBody.
void Kick(const JPH::PhysicsSystem &system, float step, const JPH::Body &body, const JPH::Body &cylinder, JPH::Mat44Arg body_at, JPH::Mat44Arg at, JPH::CollideShapeSettings &settings, JPH::CollideShapeCollector &to, const JPH::ShapeFilter &filter);

// Between a driven cylinder and a kerb or a wall the solver makes speed out of nothing: each undoes what the other did until
// it stops, and what's left throws the body between them. So a step leaves a body that a cylinder touches no faster than the
// fastest of all that touch it was, or than it was itself. That's the bound Jolt holds every body to once it has solved a
// step's velocities and before it moves anything by them, so there's no speed to take back after.
//
// Its own spin doesn't count: the solver makes that out of nothing too, and at the next kerb it would come back as speed.
//
// That says how fast and not which way. One of a row that climbs on the next gets a little more upward speed from the
// cylinder in every step, and ends metres up, though it's never faster than the cylinder. So of a pile that a cylinder
// pushes, no body leaves a step going up faster than what could have sent it there: 1 m/s, or what it had before the step, or
// what touched it had, with the bounce, or a lift under the pile, or its speed up the slope it's on.
//
// Unlike the bound on speed it can't act before Jolt moves the body, which knows no bound on one direction. So the step that
// throws one still moves it, by up to 15 cm at 8 m/s, and it goes on from there no faster than this. Taking that height back
// would put one in eight deeper into what's under or beside it, by 1 to 5 cm.
//
// All of it is the largest of what the step's touches say, by speeds from before the step, so the order that Jolt tells of
// them in doesn't count. A pile is what touches, found as the touches come in: each names one of its pile, up to the one
// that stands for them all. It takes no list, so there's none to be too short.
class Bounds
{
public:
    explicit Bounds(JPH::uint numbers) : mBounds(numbers) { }

    // Before a step, for each that falls.
    void Begin(const JPH::Body &body);

    // Jolt has two bodies touch once gravity has pulled them and before it solves their velocities, or, for one that's swept,
    // before it solves the touch it's swept to. Of all a body's touches the largest counts, whatever their order.
    void Touch(const JPH::Body &body, const JPH::Body &by, const JPH::ContactManifold &where, float restitution);

    // After it, for each that falls. Between steps a body goes as fast as it's told to.
    void End(JPH::Body &body);

private:
    struct Bound
    {
        JPH_OVERRIDE_NEW_DELETE

        float speed = 0.0f; // m/s, of the fastest that touches it
        float start = 0.0f; // m/s upward, before the step
        float up = 0.0f; // the most of its own and what touches it
        float slope = 0.0f; // the steepest it's on, as a sine
        bool kicked = false; // a cylinder touches it
        JPH::uint pile = 0; // another in its pile, or itself

        // For the pile, in the one that stands for it.
        bool pushed = false; // a cylinder touches one of them
        float carried = 0.0f; // m/s, the fastest that something driven goes up with one of them
    };

    JPH::uint Pile(JPH::uint number);
    void Join(JPH::uint one, JPH::uint other);

    Row<Bound> mBounds; // of each solid in this step, by its number. The statics' go unused
};
