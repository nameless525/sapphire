// What the bridge's source files share.
#pragma once

#include <Jolt/Jolt.h>

#include "bridge.h"

#include <Jolt/Core/StreamOut.h>
#include <Jolt/Physics/PhysicsSystem.h>

#include <atomic>

// SJ_OK while the library runs.
SjStatus Running();

// Shapes and static sets that aren't released yet. sj_stop refuses while there are any.
extern std::atomic<JPH::uint64> gHeld;

// Tells Jolt how a convex shape meets a triangle that's in no mesh. Once, after its own types.
void RegisterTriangles();

// What another file adds to a world, which owns it. It goes before the world's bodies do.
class WorldPart
{
public:
    JPH_OVERRIDE_NEW_DELETE

    virtual ~WorldPart() = default;
    // What it's made of, for the state's bytes.
    virtual void Write(JPH::StreamOut &out) const = 0;
};

// The inside of a world, for one call.
class WorldView
{
public:
    virtual JPH::PhysicsSystem &System() = 0;
    virtual WorldPart *Part() = 0;
    virtual void SetPart(WorldPart *part) = 0;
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
