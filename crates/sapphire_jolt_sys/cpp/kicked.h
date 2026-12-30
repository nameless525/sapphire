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
class Bounds
{
public:
    explicit Bounds(JPH::uint numbers) : mBounds(numbers) { }

    // Jolt has two bodies touch once gravity has pulled them and before it solves their velocities, or, for one that's swept,
    // before it solves the touch it's swept to. Of all a body's touches the largest counts, whatever their order.
    void Touch(const JPH::Body &body, const JPH::Body &by, const JPH::ContactManifold &where, float restitution);

    // Between steps a body goes as fast as it's told to.
    void Lift(JPH::Body &body);

private:
    struct Bound
    {
        JPH_OVERRIDE_NEW_DELETE

        float speed = 0.0f; // m/s, of the fastest that touches it
        bool pushed = false; // by a cylinder
    };

    Row<Bound> mBounds; // of each solid in this step, by its number. The statics' go unused
};
