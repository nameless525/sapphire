// What the bridge's source files share.
#pragma once

#include <Jolt/Jolt.h>

#include "bridge.h"

#include <atomic>

// SJ_OK while the library runs.
SjStatus Running();

// Shapes and static sets that aren't released yet. sj_stop refuses while there are any.
extern std::atomic<JPH::uint64> gHeld;

// Tells Jolt how a convex shape meets a triangle that's in no mesh. Once, after its own types.
void RegisterTriangles();
