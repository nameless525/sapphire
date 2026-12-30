// What the bridge's source files share.
#pragma once

#include <Jolt/Jolt.h>

#include "bridge.h"

#include <Jolt/Core/StreamOut.h>
#include <Jolt/Physics/Collision/BroadPhase/BroadPhaseLayer.h>
#include <Jolt/Physics/Collision/ObjectLayer.h>
#include <Jolt/Physics/PhysicsSystem.h>

#include <atomic>

// SJ_OK while the library runs.
SjStatus Running();

// Shapes and static sets that aren't released yet. sj_stop refuses while there are any.
extern std::atomic<JPH::uint64> gHeld;

// Tells Jolt how a convex shape meets a triangle that's in no mesh. Once, after its own types.
void RegisterTriangles();

// Jolt's shape inside one of the ABI's, for a body to stand on.
const JPH::Shape *ShapeOf(const SjShape *shape);

// Whether a body can have this size, by its shape: SjBodyDesc::size.
bool IsSize(uint32_t shape, const float (&size)[3]);
bool IsValid(const SjVelocity &velocity);

// A body's speed limits, which are Jolt's own. Past them it would cut a velocity, so one is refused.
constexpr float cMaxLinear = 500.0f;
constexpr float cMaxAngular = 0.25f * JPH::JPH_PI * 60.0f;

// The layer of a body that stands still or moves, in a world whose bodies have no groups.
enum : JPH::ObjectLayer { cLayerStatic = 0, cLayerMoving = 1 };
// Jolt's trees, one for the bodies that stand still.
enum : JPH::BroadPhaseLayer::Type { cTreeStatic = 0, cTreeMoving = 1, cTreeCount = 2 };

// The groups of a world's bodies, where they have any. A body's place here is its layer.
struct GroupTable
{
    struct Groups
    {
        JPH::uint32 memberships;
        JPH::uint32 filter;
    };

    // By the rule sapphire_colliders has for two bodies: each lets the other through.
    bool Meet(JPH::ObjectLayer a, JPH::ObjectLayer b) const
    {
        const Groups &one = groups[size_t(a)], &other = groups[size_t(b)];
        return (one.memberships & other.filter) != 0 && (other.memberships & one.filter) != 0;
    }

    JPH::Array<Groups> groups;
    // Those from the one to the other stand still.
    JPH::ObjectLayer first_static = 0;
    JPH::ObjectLayer past_statics = 0;
};

// What another file adds to a world, which owns it. It goes before the world's bodies do.
class WorldPart
{
public:
    JPH_OVERRIDE_NEW_DELETE

    enum class EKind { Figure, Solids };

    explicit WorldPart(EKind kind) : mKind(kind) { }
    virtual ~WorldPart() = default;
    EKind GetKind() const { return mKind; }
    // The world is about to go on a step of so many seconds.
    virtual void OnStep(float) { }
    // The world has moved on a step.
    virtual void OnStepped() { }
    // What it's made of, for the state's bytes.
    virtual void Write(JPH::StreamOut &out) const = 0;

private:
    EKind mKind;
};

// The inside of a world, for one call.
class WorldView
{
public:
    virtual JPH::PhysicsSystem &System() = 0;
    virtual WorldPart *Part() = 0;
    virtual void SetPart(WorldPart *part) = 0;
    // The part's own, for as long as it lives. Before it makes a body.
    virtual void SetGroups(const GroupTable *groups) = 0;
    // Room for a step that takes this many bytes more.
    virtual void Reserve(size_t bytes) = 0;
    virtual void Step(float seconds, SjStepReport &out) = 0;

protected:
    ~WorldView() = default;
};

// Runs `visit` with the world behind a handle, alone in it, or says why it can't.
SjStatus VisitWorld(uint64_t world, SjStatus (*visit)(WorldView &, void *), void *context);

template <class Visit>
SjStatus WithWorld(uint64_t world, Visit visit)
{
    return VisitWorld(world, [](WorldView &view, void *context) { return (*static_cast<Visit *>(context))(view); }, &visit);
}
