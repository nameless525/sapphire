// The bridge from Sapphire's C ABI (bridge.h) to Jolt Physics. Compiled in one build with the library itself, so both
// see one set of definitions and flags (../build/flags.rs).

#include <Jolt/Jolt.h>

#include <Jolt/Core/Factory.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/CapsuleShape.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <Jolt/Physics/Collision/TransformedShape.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/PhysicsUpdateContext.h>
#include <Jolt/Physics/StateRecorder.h>
#include <Jolt/RegisterTypes.h>

#include "bridge.h"
#include "field.h"
#include "ground.h"
#include "library.h"
#include "visitor.h"

#include <cmath>
#include <cstdlib>
#include <cstring>

#if !defined(__LITTLE_ENDIAN__) && defined(__BYTE_ORDER__) && __BYTE_ORDER__ != __ORDER_LITTLE_ENDIAN__
#error "The state's bytes are the machine's own, and every target is little-endian"
#endif
static_assert(sizeof(void *) == 8, "Every target is 64-bit");

using namespace JPH;

namespace {

// ---- The heap, counted

std::atomic<uint64> gAllocations { 0 };
std::atomic<uint64> gReallocations { 0 };
std::atomic<uint64> gFrees { 0 };

// Jolt uses what a hook returns unchecked, so a failed one ends the process here, as Rust's own does.
void *Checked(void *block)
{
    if (block == nullptr)
        std::abort();
    return block;
}

void *CountedAllocate(size_t size)
{
    gAllocations.fetch_add(1, std::memory_order_relaxed);
    return Checked(std::malloc(size));
}

void *CountedReallocate(void *block, size_t, size_t size)
{
    (block == nullptr ? gAllocations : gReallocations).fetch_add(1, std::memory_order_relaxed);
    return Checked(std::realloc(block, size));
}

void CountedFree(void *block)
{
    if (block == nullptr)
        return;
    gFrees.fetch_add(1, std::memory_order_relaxed);
    std::free(block);
}

void *CountedAlignedAllocate(size_t size, size_t alignment)
{
    gAllocations.fetch_add(1, std::memory_order_relaxed);
#ifdef _WIN32
    return Checked(_aligned_malloc(size, alignment));
#else
    void *block = nullptr;
    if (posix_memalign(&block, max(alignment, sizeof(void *)), size) != 0)
        block = nullptr;
    return Checked(block);
#endif
}

void CountedAlignedFree(void *block)
{
    if (block == nullptr)
        return;
    gFrees.fetch_add(1, std::memory_order_relaxed);
#ifdef _WIN32
    _aligned_free(block);
#else
    std::free(block);
#endif
}

// ---- The library's life: once a process

enum : uint32 { cNeverStarted, cStarting, cRunning, cStopping, cStopped };
std::atomic<uint32> gLife { cNeverStarted };

// ---- What a step borrows

// The step's memory: one block taken when the world is made. Jolt frees in the reverse order it allocates in.
// StepMemory() below is the most a step can ask for. If it were ever wrong, the rest would come from the counted heap,
// where a test sees it, rather than end the game as Jolt's own fixed allocator does.
class StepAllocator final : public TempAllocator
{
public:
    JPH_OVERRIDE_NEW_DELETE

    explicit StepAllocator(size_t size) :
        mBase(static_cast<uint8 *>(AlignedAllocate(size, JPH_RVECTOR_ALIGNMENT))),
        mSize(size)
    {
        std::memset(mBase, 0, size);
    }
    ~StepAllocator() override { AlignedFree(mBase); }

    void *Allocate(uint size) override
    {
        if (size == 0)
            return nullptr;
        size_t bytes = AlignUp(size_t(size), JPH_RVECTOR_ALIGNMENT);
        if (bytes > mSize - mTop)
            return AlignedAllocate(bytes, JPH_RVECTOR_ALIGNMENT);
        void *block = mBase + mTop;
        mTop += bytes;
        mPeak = max(mPeak, mTop);
        return block;
    }

    void Free(void *block, uint size) override
    {
        if (block == nullptr)
            return;
        if (block >= mBase && block < mBase + mSize)
            mTop -= AlignUp(size_t(size), JPH_RVECTOR_ALIGNMENT);
        else
            AlignedFree(block);
    }

    // Between steps, when none of it is out.
    void Reserve(size_t more)
    {
        AlignedFree(mBase);
        mSize += more;
        mBase = static_cast<uint8 *>(AlignedAllocate(mSize, JPH_RVECTOR_ALIGNMENT));
        std::memset(mBase, 0, mSize);
    }

    void ResetPeak() { mPeak = mTop; }
    size_t GetPeak() const { return mPeak; }
    size_t GetSize() const { return mSize; }

private:
    uint8 *mBase;
    size_t mSize;
    size_t mTop = 0;
    size_t mPeak = 0;
};

// Every temporary block one collision step of rigid bodies takes, at its largest. In the order of
// PhysicsSystem::Update: ContactConstraintManager, IslandBuilder and LargeIslandSplitter. No constraints, soft bodies
// or continuous collision: a part adds its own.
size_t StepMemory(const SjWorldConfig &config, const PhysicsSettings &settings)
{
    size_t bodies = config.max_bodies;
    size_t contacts = config.max_contact_constraints;
    // LargeIslandSplitter::Splits is private: 32 splits of 16 bytes and a header.
    constexpr size_t cSplitsSize = 1024;
    constexpr size_t cLargeIsland = 128;

    size_t total = 0;
    auto add = [&total](size_t count, size_t size) { total += AlignUp(count * size, size_t(JPH_RVECTOR_ALIGNMENT)); };
    add(1, sizeof(PhysicsUpdateContext::Step));
    add(size_t(settings.mMaxInFlightBodyPairs), sizeof(BodyPair));
    add(contacts, ContactConstraintManager::cMaxConstraintSize);
    add(contacts, sizeof(uint32));     // where each constraint starts
    add(contacts, sizeof(uint32));     // the body each contact links to
    add(bodies, sizeof(BodyID));       // bodies by island
    add(bodies + 1, sizeof(uint32));   // where each island's bodies end
    add(contacts, sizeof(uint32));     // contacts by island
    add(bodies + 1, sizeof(uint32));   // where each island's contacts end
    add(bodies, sizeof(uint32));       // the islands by size
    add(bodies, sizeof(uint32));       // each island's size, while they're sorted
    add(bodies, sizeof(uint8));        // each island's position steps
    add(bodies, sizeof(uint32));       // the splits each body is in
    add(contacts, sizeof(uint32));     // the split each contact is in
    add(contacts, sizeof(uint32));     // contacts by split
    add(contacts / cLargeIsland + 1, cSplitsSize);
    add(bodies, sizeof(int));          // the active bodies' continuous collisions: none, but the index is sized
    return total;
}

// ---- Layers: what stands still and what moves

struct Layers final : public BroadPhaseLayerInterface, public ObjectVsBroadPhaseLayerFilter, public ObjectLayerPairFilter
{
    bool IsStatic(ObjectLayer layer) const { return groups == nullptr ? layer == cLayerStatic : layer >= groups->first_static && layer < groups->past_statics; }

    uint GetNumBroadPhaseLayers() const override { return cTreeCount; }
    BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer layer) const override
    {
        return BroadPhaseLayer(IsStatic(layer) ? cTreeStatic : cTreeMoving);
    }
    bool ShouldCollide(ObjectLayer layer, BroadPhaseLayer tree) const override
    {
        return !IsStatic(layer) || tree != BroadPhaseLayer(cTreeStatic);
    }
    bool ShouldCollide(ObjectLayer a, ObjectLayer b) const override
    {
        return !(IsStatic(a) && IsStatic(b)) && (groups == nullptr || groups->Meet(a, b));
    }

    const GroupTable *groups = nullptr; // a part's, or none
};

// ---- Worlds

// What a body was made of, for the state's bytes: Jolt's own state holds only what moves.
struct Made
{
    float size[3];
    uint32 shape;
    uint32 motion;
};

// As Jolt's own, but no more pairs in flight than there can be: a small world's step would be mostly that.
PhysicsSettings Settings(const SjWorldConfig &config)
{
    PhysicsSettings settings;
    settings.mMaxInFlightBodyPairs = min(settings.mMaxInFlightBodyPairs, int(config.max_body_pairs));
    return settings;
}

// A collision step on one thread makes about 25.
constexpr uint cMaxJobs = 128;

struct World final : public WorldView
{
    JPH_OVERRIDE_NEW_DELETE

    explicit World(const SjWorldConfig &in_config) :
        config(in_config),
        temp(StepMemory(in_config, Settings(in_config))),
        jobs(cMaxJobs)
    {
        // The job list takes its page on the first job. Take it now rather than in the first step.
        jobs.CreateJob("Warm up", Color::sBlack, [] {});

        // One thread at a time is inside a world, so one mutex guards its bodies as well as 64 would.
        system.Init(config.max_bodies, 1, config.max_body_pairs, config.max_contact_constraints, layers, layers, layers);
        system.SetPhysicsSettings(Settings(config));
        system.SetGravity(Vec3(config.gravity[0], config.gravity[1], config.gravity[2]));
        made.reserve(config.max_bodies);
    }
    ~World() { delete part; }

    PhysicsSystem &System() override { return system; }
    WorldPart *Part() override { return part; }
    void SetPart(WorldPart *in_part) override { part = in_part; }
    void SetGroups(const GroupTable *groups) override { layers.groups = groups; }
    void Reserve(size_t bytes) override { temp.Reserve(bytes); }
    void Step(float seconds, SjStepReport &out) override
    {
        temp.ResetPeak();
        if (part != nullptr)
            part->OnStep(seconds);
        out.overflow = uint32(system.Update(seconds, 1, &temp, &jobs));
        if (out.overflow != 0)
            SapphireStateVisitor::sLookAgain(system);
        out.active_bodies = system.GetNumActiveBodies(EBodyType::RigidBody);
        out.temp_peak = temp.GetPeak();
        out.temp_capacity = temp.GetSize();
        if (part != nullptr)
            part->OnStepped();
    }

    SjWorldConfig config;
    Layers layers;
    StepAllocator temp;
    JobSystemSingleThreaded jobs;
    Array<Made> made; // in the order the bodies were added
    PhysicsSystem system;
    WorldPart *part = nullptr;
};

// A world's handle is a number no other world in the process has, and its remainder by cMaxWorlds is the world's slot.
// The slot holds the handle, with the top bit set while a thread is inside, so a dead handle is found dead and two
// threads never share a world.
constexpr uint64 cInside = uint64(1) << 63;
constexpr uint cMaxWorlds = 256;

struct Slot
{
    std::atomic<uint64> key { 0 };
    World *world = nullptr;
};

Slot gSlots[cMaxWorlds];
std::atomic<uint64> gNextWorld { 1 };

// The world behind a handle, for one call.
class Entered
{
public:
    explicit Entered(uint64 handle)
    {
        status = Running();
        if (status != SJ_OK)
            return;
        status = SJ_BAD_WORLD;
        if (handle == 0 || (handle & cInside) != 0)
            return;
        Slot &slot = gSlots[handle % cMaxWorlds];
        uint64 found = handle;
        if (slot.key.compare_exchange_strong(found, handle | cInside))
        {
            mSlot = &slot;
            mHandle = handle;
            world = slot.world;
            status = SJ_OK;
        }
        else if (found == (handle | cInside))
            status = SJ_BUSY;
    }
    ~Entered()
    {
        if (mSlot != nullptr)
            mSlot->key.store(mHandle);
    }
    Entered(const Entered &) = delete;
    Entered &operator=(const Entered &) = delete;

    void Destroy()
    {
        delete world;
        world = nullptr;
        mSlot->world = nullptr;
        mHandle = 0; // frees the slot
    }

    SjStatus status;
    World *world = nullptr;

private:
    Slot *mSlot = nullptr;
    uint64 mHandle = 0;
};

// A body's handle is its world's serial number above Jolt's own ID, which holds an index and a sequence number.
uint64 BodyHandle(uint64 world, BodyID body) { return (world << 32) | body.GetIndexAndSequenceNumber(); }

const Body *FindBody(const World &in, uint64 world, uint64 body)
{
    if (body >> 32 != (world & 0xffffffff))
        return nullptr;
    BodyID id { uint32(body) };
    return id.IsInvalid() ? nullptr : in.system.GetBodyLockInterfaceNoLock().TryGetBody(id);
}

// ---- Values

template <class T, size_t N>
bool Within(const T (&values)[N], T limit)
{
    for (T value : values)
        if (!(std::abs(value) <= limit)) // so that NaN fails too
            return false;
    return true;
}

template <class T, size_t N>
T LengthSquared(const T (&values)[N])
{
    T sum = 0;
    for (T value : values)
        sum += value * value;
    return sum;
}

bool IsValid(const SjPose &pose)
{
    return Within(pose.position, 1.0e6) && Within(pose.rotation, 1.1f)
        && std::abs(LengthSquared(pose.rotation) - 1.0f) <= 1.0e-5f;
}

bool IsValid(const SjWorldConfig &config)
{
    return config.max_bodies >= 1 && config.max_bodies <= 65536
        && config.max_body_pairs >= 4 && config.max_body_pairs <= 262144
        && config.max_contact_constraints >= 4 && config.max_contact_constraints <= 131072
        && Within(config.gravity, 1000.0f);
}

bool IsValid(const SjBodyDesc &desc)
{
    return desc.motion <= SJ_DYNAMIC && IsValid(desc.pose) && IsSize(desc.shape, desc.size);
}

Quat ToQuat(const SjPose &pose) { return Quat(pose.rotation[0], pose.rotation[1], pose.rotation[2], pose.rotation[3]); }
RVec3 ToPosition(const SjPose &pose) { return RVec3(pose.position[0], pose.position[1], pose.position[2]); }
Vec3 ToVec3(const float (&v)[3]) { return Vec3(v[0], v[1], v[2]); }

// ---- The state's bytes

// Writes what fits, and counts all of it.
class StateBytes final : public StateRecorder
{
public:
    StateBytes(uint8 *buffer, uint64 capacity) : mBuffer(buffer), mCapacity(capacity) { }

    void WriteBytes(const void *data, size_t size) override
    {
        if (size != 0 && mSize <= mCapacity && size <= mCapacity - mSize)
            std::memcpy(mBuffer + mSize, data, size);
        mSize += size;
    }
    void ReadBytes(void *data, size_t size) override { std::memset(data, 0, size); }
    bool IsEOF() const override { return true; }
    bool IsFailed() const override { return false; }
    uint64 GetSize() const { return mSize; }

private:
    uint8 *mBuffer;
    uint64 mCapacity;
    uint64 mSize = 0;
};

constexpr uint32 cStateMagic = 0x54534a53; // "SJST"
constexpr uint32 cStateVersion = 1;

// ---- Build info

// Whether `a * b + c` rounds once. (1 + e)² is 1 + 2e + e², and e² is under half a step of the product: rounded on its
// own it's gone, and fused it's what's left after taking 1 + 2e away. The operands are volatile, so it's computed here.
template <class T>
bool Fuses(T e)
{
    volatile T a = T(1) + e, b = T(1) + e, c = -(T(1) + 2 * e);
    T x = a, y = b, z = c;
    T sum = x * y + z;
    return sum != T(0);
}

} // namespace

std::atomic<uint64> gHeld { 0 };

bool IsSize(uint32_t shape, const float (&size)[3])
{
    if (shape > SJ_CAPSULE)
        return false;
    uint sizes = shape == SJ_BOX ? 3 : shape == SJ_SPHERE ? 1 : 2;
    for (uint i = 0; i < 3; ++i)
        if (!(i < sizes ? size[i] >= 1.0e-3f && size[i] <= 1.0e4f : size[i] == 0.0f))
            return false;
    return true;
}

bool IsValid(const SjVelocity &velocity)
{
    return Within(velocity.linear, cMaxLinear) && LengthSquared(velocity.linear) <= cMaxLinear * cMaxLinear
        && Within(velocity.angular, cMaxAngular) && LengthSquared(velocity.angular) <= cMaxAngular * cMaxAngular;
}

SjStatus Running()
{
    switch (gLife.load())
    {
    case cRunning: return SJ_OK;
    case cNeverStarted: return SJ_NOT_STARTED;
    case cStopped: return SJ_STOPPED;
    default: return SJ_BUSY;
    }
}

SjStatus VisitWorld(uint64_t world, SjStatus (*visit)(WorldView &, void *), void *context)
{
    Entered in(world);
    return in.status == SJ_OK ? visit(*in.world, context) : in.status;
}

extern "C" {

SjStatus sj_build_info(SjBuildInfo *out) noexcept
{
    if (out == nullptr)
        return SJ_NULL_POINTER;
    SjBuildInfo info = {};
    info.version_id = JPH_VERSION_ID;
    info.abi_version = SJ_ABI_VERSION;
#ifdef JPH_DOUBLE_PRECISION
    info.double_precision = 1;
#endif
#ifdef JPH_CROSS_PLATFORM_DETERMINISTIC
    info.cross_platform_deterministic = 1;
#endif
    info.object_layer_bits = JPH_OBJECT_LAYER_BITS;
    info.cache_line_size = JPH_CACHE_LINE_SIZE;
#ifdef JPH_BROADPHASE_RESERVE
    info.broadphase_reserve = 1;
#endif
#ifdef JPH_ENABLE_ASSERTS
    info.asserts = 1;
#endif
#if defined(JPH_PROFILE_ENABLED) || defined(JPH_EXTERNAL_PROFILE)
    info.profiler = 1;
#endif
#ifdef JPH_DEBUG_RENDERER
    info.debug_renderer = 1;
#endif
#ifdef JPH_OBJECT_STREAM
    info.object_stream = 1;
#endif
#ifdef JPH_FLOATING_POINT_EXCEPTIONS_ENABLED
    info.fp_exceptions = 1;
#endif
#if defined(JPH_DISABLE_TEMP_ALLOCATOR) || defined(JPH_DISABLE_CUSTOM_ALLOCATOR)
    info.allocators_disabled = 1;
#endif
#if defined(__cpp_exceptions) || defined(_CPPUNWIND)
    info.cpp_exceptions = 1;
#endif
#if defined(__GXX_RTTI) || defined(_CPPRTTI)
    info.rtti = 1;
#endif
#if defined(JPH_USE_NEON)
    info.simd = SJ_SIMD_NEON;
#elif defined(JPH_USE_SSE4_2) && !defined(JPH_USE_AVX) && !defined(JPH_USE_FMADD) && !defined(__FMA__)
    info.simd = SJ_SIMD_SSE4_2;
#endif
    info.fused = Fuses(1.0f / 4096.0f) || Fuses(1.0 / 134217728.0) ? 1 : 0;
    info.size_object_layer = sizeof(ObjectLayer);
    info.size_body_id = sizeof(BodyID);
    info.size_body = sizeof(Body);
    info.size_vec3 = sizeof(Vec3);
    info.size_rvec3 = sizeof(RVec3);
    info.size_transformed_shape = sizeof(TransformedShape);
    info.size_build_info = sizeof(SjBuildInfo);
    info.size_memory = sizeof(SjMemory);
    info.size_world_config = sizeof(SjWorldConfig);
    info.size_pose = sizeof(SjPose);
    info.size_velocity = sizeof(SjVelocity);
    info.size_body_desc = sizeof(SjBodyDesc);
    info.size_step_report = sizeof(SjStepReport);
    info.size_world_counts = sizeof(SjWorldCounts);
    info.size_convex = sizeof(SjConvex);
    info.size_place = sizeof(SjPlace);
    info.size_field = sizeof(SjField);
    info.size_entry = sizeof(SjEntry);
    info.size_cast = sizeof(SjCast);
    info.size_hit = sizeof(SjHit);
    *out = info;
    return SJ_OK;
}

SjStatus sj_memory(SjMemory *out) noexcept
{
    if (out == nullptr)
        return SJ_NULL_POINTER;
    *out = { gAllocations.load(), gReallocations.load(), gFrees.load() };
    return SJ_OK;
}

SjStatus sj_start(uint64_t version_id, uint32_t abi_version) noexcept
{
    // VerifyJoltVersionID compares this file's definitions with those Jolt's own were compiled with.
    if (version_id != JPH_VERSION_ID || abi_version != SJ_ABI_VERSION || !VerifyJoltVersionID())
        return SJ_VERSION_MISMATCH;
    uint32 life = cNeverStarted;
    if (!gLife.compare_exchange_strong(life, cStarting))
        return life == cRunning ? SJ_ALREADY_STARTED : life == cStopped ? SJ_STOPPED : SJ_BUSY;

    Allocate = CountedAllocate;
    Reallocate = CountedReallocate;
    Free = CountedFree;
    AlignedAllocate = CountedAlignedAllocate;
    AlignedFree = CountedAlignedFree;
    Factory::sInstance = new Factory();
    RegisterTypes();
    Field::Register();
    RegisterTriangles();
    Ground::Register();
    gLife.store(cRunning);
    return SJ_OK;
}

SjStatus sj_stop(void) noexcept
{
    uint32 life = cRunning;
    if (!gLife.compare_exchange_strong(life, cStopping))
        return life == cNeverStarted ? SJ_NOT_STARTED : life == cStopped ? SJ_STOPPED : SJ_BUSY;
    // sj_world_create takes a slot and then looks at gLife again, so one of the two sees the other. A shape or a set
    // is counted and then looks, for the same reason.
    for (const Slot &slot : gSlots)
        if (slot.key.load() != 0)
        {
            gLife.store(cRunning);
            return SJ_WORLDS_ALIVE;
        }
    if (gHeld.load() != 0)
    {
        gLife.store(cRunning);
        return SJ_HELD;
    }
    UnregisterTypes();
    delete Factory::sInstance;
    Factory::sInstance = nullptr;
    gLife.store(cStopped);
    return SJ_OK;
}

SjStatus sj_world_create(const SjWorldConfig *config, uint64_t *out_world) noexcept
{
    if (config == nullptr || out_world == nullptr)
        return SJ_NULL_POINTER;
    if (SjStatus status = Running(); status != SJ_OK)
        return status;
    if (!IsValid(*config))
        return SJ_INVALID_VALUE;
    for (Slot &slot : gSlots)
    {
        uint64 empty = 0;
        if (!slot.key.compare_exchange_strong(empty, cInside))
            continue;
        if (SjStatus status = Running(); status != SJ_OK)
        {
            slot.key.store(0);
            return status;
        }
        slot.world = new World(*config);
        uint64 handle = gNextWorld.fetch_add(1) * cMaxWorlds + uint64(&slot - gSlots);
        slot.key.store(handle);
        *out_world = handle;
        return SJ_OK;
    }
    return SJ_TOO_MANY_WORLDS;
}

SjStatus sj_world_destroy(uint64_t world) noexcept
{
    Entered in(world);
    if (in.status == SJ_OK)
        in.Destroy();
    return in.status;
}

SjStatus sj_world_step(uint64_t world, float seconds, SjStepReport *out) noexcept
{
    if (out == nullptr)
        return SJ_NULL_POINTER;
    if (!(seconds >= 1.0e-4f && seconds <= 0.1f))
        return SJ_INVALID_VALUE;
    Entered in(world);
    if (in.status != SJ_OK)
        return in.status;
    in.world->Step(seconds, *out);
    return out->overflow == 0 ? SJ_OK : SJ_STEP_OVERFLOW;
}

SjStatus sj_world_counts(uint64_t world, SjWorldCounts *out) noexcept
{
    if (out == nullptr)
        return SJ_NULL_POINTER;
    Entered in(world);
    if (in.status != SJ_OK)
        return in.status;
    PhysicsSystem &system = in.world->System();
    *out = { system.GetNumActiveBodies(EBodyType::RigidBody), 0, 0 };
    SapphireStateVisitor::sCount(system, out->pairs, out->contacts);
    return SJ_OK;
}

SjStatus sj_world_state(uint64_t world, uint8_t *buffer, uint64_t capacity, uint64_t *out_size) noexcept
{
    if (out_size == nullptr || (buffer == nullptr && capacity != 0))
        return SJ_NULL_POINTER;
    Entered in(world);
    if (in.status != SJ_OK)
        return in.status;
    StateBytes bytes(buffer, capacity);
    bytes.Write(cStateMagic);
    bytes.Write(cStateVersion);
    bytes.Write(uint32(in.world->made.size()));
    for (const Made &made : in.world->made)
    {
        static_assert(sizeof(Made) == 20, "No padding, which would hold anything");
        bytes.Write(made);
    }
    if (in.world->part != nullptr)
        in.world->part->Write(bytes);
    in.world->system.SaveState(bytes, EStateRecorderState::All);
    *out_size = bytes.GetSize();
    return bytes.GetSize() <= capacity ? SJ_OK : SJ_BUFFER_TOO_SMALL;
}

SjStatus sj_body_add(uint64_t world, const SjBodyDesc *desc, uint64_t *out_body) noexcept
{
    if (desc == nullptr || out_body == nullptr)
        return SJ_NULL_POINTER;
    if (!IsValid(*desc))
        return SJ_INVALID_VALUE;
    Entered in(world);
    if (in.status != SJ_OK)
        return in.status;
    World &into = *in.world;
    if (into.part != nullptr || into.made.size() >= into.config.max_bodies) // a part's bodies are its own
        return SJ_WORLD_FULL;

    Ref<Shape> shape;
    switch (desc->shape)
    {
    case SJ_BOX: shape = new BoxShape(ToVec3(desc->size), min(cDefaultConvexRadius, ToVec3(desc->size).ReduceMin())); break;
    case SJ_SPHERE: shape = new SphereShape(desc->size[0]); break;
    default: shape = new CapsuleShape(desc->size[0], desc->size[1]); break;
    }
    bool moves = desc->motion == SJ_DYNAMIC;
    BodyCreationSettings settings(shape.GetPtr(), ToPosition(desc->pose), ToQuat(desc->pose),
        moves ? EMotionType::Dynamic : EMotionType::Static, moves ? cLayerMoving : cLayerStatic);
    settings.mMaxLinearVelocity = cMaxLinear;
    settings.mMaxAngularVelocity = cMaxAngular;
    if (moves)
    {
        // As MotionProperties::SetMassProperties asks, which takes the inertia of a sphere of 1 m radius instead.
        Mat44 rotation;
        Vec3 inertia;
        if (!settings.GetMassProperties().DecomposePrincipalMomentsOfInertia(rotation, inertia) || inertia.IsNearZero())
            return SJ_INVALID_VALUE;
    }
    BodyID id = into.system.GetBodyInterfaceNoLock().CreateAndAddBody(settings, moves ? EActivation::Activate : EActivation::DontActivate);
    if (id.IsInvalid())
        return SJ_WORLD_FULL;
    into.made.push_back({ { desc->size[0], desc->size[1], desc->size[2] }, desc->shape, desc->motion });
    *out_body = BodyHandle(world, id);
    return SJ_OK;
}

SjStatus sj_body_pose(uint64_t world, uint64_t body, SjPose *out) noexcept
{
    if (out == nullptr)
        return SJ_NULL_POINTER;
    Entered in(world);
    if (in.status != SJ_OK)
        return in.status;
    const Body *found = FindBody(*in.world, world, body);
    if (found == nullptr)
        return SJ_BAD_BODY;
    RVec3 position = found->GetPosition();
    Quat rotation = found->GetRotation();
    *out = { { position.GetX(), position.GetY(), position.GetZ() },
        { rotation.GetX(), rotation.GetY(), rotation.GetZ(), rotation.GetW() } };
    return SJ_OK;
}

SjStatus sj_body_velocity(uint64_t world, uint64_t body, SjVelocity *out) noexcept
{
    if (out == nullptr)
        return SJ_NULL_POINTER;
    Entered in(world);
    if (in.status != SJ_OK)
        return in.status;
    const Body *found = FindBody(*in.world, world, body);
    if (found == nullptr)
        return SJ_BAD_BODY;
    Vec3 linear = found->GetLinearVelocity(), angular = found->GetAngularVelocity(); // zero for a static body
    *out = { { linear.GetX(), linear.GetY(), linear.GetZ() }, { angular.GetX(), angular.GetY(), angular.GetZ() } };
    return SJ_OK;
}

SjStatus sj_body_set_pose(uint64_t world, uint64_t body, const SjPose *pose) noexcept
{
    if (pose == nullptr)
        return SJ_NULL_POINTER;
    if (!IsValid(*pose))
        return SJ_INVALID_VALUE;
    Entered in(world);
    if (in.status != SJ_OK)
        return in.status;
    const Body *found = FindBody(*in.world, world, body);
    if (found == nullptr)
        return SJ_BAD_BODY;
    in.world->system.GetBodyInterfaceNoLock().SetPositionAndRotation(found->GetID(), ToPosition(*pose), ToQuat(*pose),
        found->IsStatic() ? EActivation::DontActivate : EActivation::Activate);
    return SJ_OK;
}

SjStatus sj_body_set_velocity(uint64_t world, uint64_t body, const SjVelocity *velocity) noexcept
{
    if (velocity == nullptr)
        return SJ_NULL_POINTER;
    if (!IsValid(*velocity))
        return SJ_INVALID_VALUE;
    Entered in(world);
    if (in.status != SJ_OK)
        return in.status;
    const Body *found = FindBody(*in.world, world, body);
    if (found == nullptr)
        return SJ_BAD_BODY;
    if (found->IsStatic())
        return SJ_STATIC_BODY;
    in.world->system.GetBodyInterfaceNoLock().SetLinearAndAngularVelocity(found->GetID(), ToVec3(velocity->linear), ToVec3(velocity->angular));
    return SJ_OK;
}

} // extern "C"
