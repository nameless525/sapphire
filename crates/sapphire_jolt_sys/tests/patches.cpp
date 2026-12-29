// The probe behind patches.rs: what each of the five result patches promises, asked of Jolt itself, since the bridge has
// no queries, characters, vehicles or continuous collision.
//
// It prints a line for each promise, `<name> <broken> <asked>`: how often it was asked, and how often it didn't hold.

#include <Jolt/Jolt.h>

#include <Jolt/Core/Factory.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Geometry/RayAABox.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Body/BodyLock.h>
#include <Jolt/Physics/Character/CharacterVirtual.h>
#include <Jolt/Physics/Collision/CastResult.h>
#include <Jolt/Physics/Collision/CollidePointResult.h>
#include <Jolt/Physics/Collision/CollideShape.h>
#include <Jolt/Physics/Collision/CollisionCollectorImpl.h>
#include <Jolt/Physics/Collision/ContactListener.h>
#include <Jolt/Physics/Collision/RayCast.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <Jolt/Physics/Collision/ShapeCast.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/Vehicle/VehicleCollisionTester.h>
#include <Jolt/Physics/Vehicle/VehicleConstraint.h>
#include <Jolt/Physics/Vehicle/WheeledVehicleController.h>
#include <Jolt/RegisterTypes.h>

#include <cstdio>
#include <cstring>
#include <initializer_list>
#include <utility>

using namespace JPH;

namespace {

struct Tally
{
    const char *name;
    uint broken = 0;
    uint asked = 0;

    void Add(bool holds)
    {
        broken += holds ? 0 : 1;
        ++asked;
    }
    void Print() const { std::printf("%s %u %u\n", name, broken, asked); }
};

struct OneTree final : public BroadPhaseLayerInterface
{
    uint GetNumBroadPhaseLayers() const override { return 1; }
    BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer) const override { return BroadPhaseLayer(0); }
};

struct World
{
    World() { system.Init(16, 1, 64, 64, tree, every_tree, every_layer); }

    BodyInterface &Bodies() { return system.GetBodyInterface(); }
    const NarrowPhaseQuery &Queries() const { return system.GetNarrowPhaseQuery(); }

    OneTree tree;
    ObjectVsBroadPhaseLayerFilter every_tree;
    ObjectLayerPairFilter every_layer;
    PhysicsSystem system;
};

// SplitMix64, so every machine asks the same.
struct Random
{
    // From -1 to 1.
    double Next()
    {
        uint64 z = state += 0x9e3779b97f4a7c15u;
        z = (z ^ (z >> 30)) * 0xbf58476d1ce4e5b9u;
        z = (z ^ (z >> 27)) * 0x94d049bb133111ebu;
        return double((z ^ (z >> 31)) >> 11) * 0x1.0p-52 - 1.0;
    }
    RVec3 In(double x, double y, double z)
    {
        x *= Next(), y *= Next(), z *= Next();
        return RVec3(x, y, z);
    }
    uint64 state = 1;
};

// ---- query-bounds: one state gives one answer, whatever its tree has been through

// What a query found: how many hits, and their numbers.
struct Answer
{
    void Add(float number)
    {
        if (count < 4)
            std::memcpy(&bits[count], &number, sizeof(number));
        ++count;
    }
    bool operator==(const Answer &other) const
    {
        return count == other.count && std::memcmp(bits, other.bits, sizeof(bits)) == 0;
    }

    uint count = 0;
    uint32 bits[4] = {};
};

// Where Jolt's own closest hit starts: a hit at the ray's end still counts.
constexpr float cWholeRay = 1.0f + FLT_EPSILON;

// The closest hit before `limit`, a fraction of the ray.
Answer ClosestRay(const World &world, const RRayCast &ray, float limit)
{
    RayCastResult hit;
    hit.mFraction = limit;
    world.Queries().CastRay(ray, hit);
    Answer answer;
    if (!hit.mBodyID.IsInvalid())
        answer.Add(hit.mFraction);
    return answer;
}

Answer CollectorRay(const World &world, const RRayCast &ray, float limit)
{
    ClosestHitCollisionCollector<CastRayCollector> hits;
    hits.ResetEarlyOutFraction(limit);
    world.Queries().CastRay(ray, RayCastSettings(), hits);
    Answer answer;
    if (hits.HadHit())
        answer.Add(hits.mHit.mFraction);
    return answer;
}

Answer Point(const World &world, RVec3Arg point)
{
    AllHitCollisionCollector<CollidePointCollector> hits;
    world.Queries().CollidePoint(point, hits);
    Answer answer;
    for (uint i = 0; i < hits.mHits.size(); ++i)
        answer.Add(0.0f);
    return answer;
}

Answer Overlap(const World &world, const Shape *shape, RVec3Arg centre, float separation)
{
    CollideShapeSettings settings;
    settings.mMaxSeparationDistance = separation;
    AllHitCollisionCollector<CollideShapeCollector> hits;
    world.Queries().CollideShape(shape, Vec3::sOne(), RMat44::sTranslation(centre), settings, centre, hits);
    Answer answer;
    for (const CollideShapeResult &hit : hits.mHits)
        answer.Add(hit.mPenetrationDepth);
    return answer;
}

Answer Cast(const World &world, const Shape *shape, RVec3Arg start, Vec3Arg direction)
{
    RShapeCast cast(shape, Vec3::sOne(), RMat44::sTranslation(start), direction);
    AllHitCollisionCollector<CastShapeCollector> hits;
    world.Queries().CastShape(cast, ShapeCastSettings(), start, hits);
    Answer answer;
    for (const ShapeCastResult &hit : hits.mHits)
        answer.Add(hit.mFraction);
    return answer;
}

Answer Collect(const World &world, const AABox &box)
{
    AllHitCollisionCollector<TransformedShapeCollector> hits;
    world.Queries().CollectTransformedShapes(box, hits);
    Answer answer;
    for (uint i = 0; i < hits.mHits.size(); ++i)
        answer.Add(0.0f);
    return answer;
}

void QueryBounds()
{
    Tally closest { "query-bounds/closest-ray" };
    Tally collector { "query-bounds/collector-ray" };
    Tally closest_limit { "query-bounds/closest-ray-limit" };
    Tally collector_limit { "query-bounds/collector-ray-limit" };
    Tally point { "query-bounds/point" };
    Tally overlap { "query-bounds/overlap" };
    Tally cast { "query-bounds/cast" };
    Tally collect { "query-bounds/collect" };

    Random random;
    constexpr float cRadius = 0.05f, cSeparation = 0.02f;
    Ref<Shape> cube = new BoxShape(Vec3::sReplicate(0.5f));
    Ref<Shape> ball = new SphereShape(cRadius);
    // How far from the origin the body is, and how near its face the queries pass: about what f32 rounds away there.
    for (auto [far, near] : { std::pair(0.0, 1.0e-7), std::pair(1.0e3, 1.0e-4), std::pair(4.0e4, 4.0e-3) })
        for (int i = 0; i < 40; ++i)
        {
            RVec3 at = RVec3(far, 0, far) + random.In(1, 1, 1);
            BodyCreationSettings body(cube, at, Quat::sIdentity(), EMotionType::Static, 0);
            World fresh;
            BodyID id = fresh.Bodies().CreateAndAddBody(body, EActivation::DontActivate);
            AABox bounds = BodyLockRead(fresh.system.GetBodyLockInterface(), id).GetBody().GetWorldSpaceBounds();
            // The same body at the same place, moved away and back, so its box in the tree holds all three places.
            World used;
            id = used.Bodies().CreateAndAddBody(body, EActivation::DontActivate);
            for (double away : { 2.0, -2.0, 0.0 })
                used.Bodies().SetPosition(id, at + RVec3(away, away, away), EActivation::DontActivate);

            for (int j = 0; j < 250; ++j)
            {
                // Along the +x face, a little inside or outside it.
                RVec3 face = at + RVec3(0.5, 0, 0) + random.In(near, 0.4, 0);
                RVec3 back(0, 0, -3);
                Vec3 along(0, 0, 6);
                RRayCast grazing(face + back, along);
                closest.Add(ClosestRay(fresh, grazing, cWholeRay) == ClosestRay(used, grazing, cWholeRay));
                collector.Add(CollectorRay(fresh, grazing, cWholeRay) == CollectorRay(used, grazing, cWholeRay));
                point.Add(Point(fresh, face) == Point(used, face));
                RVec3 apart = face + RVec3(cRadius + cSeparation, 0, 0);
                overlap.Add(Overlap(fresh, ball, apart, cSeparation) == Overlap(used, ball, apart, cSeparation));
                RVec3 start = face + RVec3(cRadius, 0, 0) + back;
                cast.Add(Cast(fresh, ball, start, along) == Cast(used, ball, start, along));
                // Named, since GCC before 13 takes `beside(Vec3(face), Vec3(face) + ...)` for a function's declaration.
                Vec3 from(face);
                AABox beside(from, from + Vec3::sReplicate(0.1f));
                collect.Add(Collect(fresh, beside) == Collect(used, beside));

                // A hit that must come before the ray enters the body's own bounds. Rounding can put one there.
                Vec3 direction = Vec3(random.In(4, 4, 4));
                RRayCast into(at + random.In(0.6, 0.6, 0.6) - 0.5f * direction, direction);
                float enters = RayAABox(Vec3(into.mOrigin), RayInvDirection(direction), bounds.mMin, bounds.mMax);
                if (enters > 0.0f && enters <= 1.0f)
                {
                    closest_limit.Add(ClosestRay(fresh, into, enters) == ClosestRay(used, into, enters));
                    collector_limit.Add(CollectorRay(fresh, into, enters) == CollectorRay(used, into, enters));
                }
            }
        }
    for (const Tally *tally : { &closest, &collector, &closest_limit, &collector_limit, &point, &overlap, &cast, &collect })
        tally->Print();
}

// ---- The ties: of two bodies hit at once the lower one wins, whichever the tree gives first

const BodyID cLower { 0, 1 }, cHigher { 1, 1 }, cThird { 2, 1 };

// Two boxes in one place, top at y = 0, that went into the tree in one order or the other.
void AddTwins(World &world, bool higher_first)
{
    BodyCreationSettings box(new BoxShape(Vec3(5, 0.5f, 5)), RVec3(0, -0.5, 0), Quat::sIdentity(), EMotionType::Static, 0);
    world.Bodies().CreateBodyWithID(cLower, box);
    world.Bodies().CreateBodyWithID(cHigher, box);
    for (BodyID id : { higher_first ? cHigher : cLower, higher_first ? cLower : cHigher })
        world.Bodies().AddBody(id, EActivation::DontActivate);
}

// The first of the twins that the ball touched.
struct BallTouched final : public ContactListener
{
    void OnContactAdded(const Body &a, const Body &b, const ContactManifold &, ContactSettings &) override
    {
        if (first.IsInvalid())
            first = a.GetID() == cThird ? b.GetID() : a.GetID();
    }
    BodyID first;
};

// The first that the character touched, which is the one its sweep stopped at.
struct CharacterTouched final : public CharacterContactListener
{
    void OnContactAdded(const CharacterVirtual *, const CharacterContact &contact, CharacterContactSettings &) override
    {
        if (first.IsInvalid())
            first = contact.mBodyB;
    }
    BodyID first;
};

// A fast ball, whose step would take it through the boxes.
void CcdTie()
{
    Tally tally { "ccd-tie" };
    TempAllocatorMalloc temp;
    JobSystemSingleThreaded jobs(cMaxPhysicsJobs);
    for (bool higher_first : { false, true })
    {
        World world;
        AddTwins(world, higher_first);
        BodyCreationSettings ball(new SphereShape(0.1f), RVec3(0, 1, 0), Quat::sIdentity(), EMotionType::Dynamic, 0);
        ball.mMotionQuality = EMotionQuality::LinearCast;
        ball.mLinearVelocity = Vec3(0, -200, 0);
        world.Bodies().CreateBodyWithID(cThird, ball);
        world.Bodies().AddBody(cThird, EActivation::Activate);
        BallTouched touched;
        world.system.SetContactListener(&touched);
        world.system.Update(1.0f / 60.0f, 1, &temp, &jobs);
        tally.Add(touched.first == cLower);
    }
    tally.Print();
}

// A character that steps down onto the boxes.
void CharacterTie()
{
    Tally tally { "character-tie" };
    TempAllocatorMalloc temp;
    for (bool higher_first : { false, true })
    {
        World world;
        AddTwins(world, higher_first);
        CharacterVirtualSettings settings;
        settings.mShape = new SphereShape(0.5f);
        Ref<CharacterVirtual> character = new CharacterVirtual(&settings, RVec3(0, 1, 0), Quat::sIdentity(), &world.system);
        CharacterTouched touched;
        character->SetListener(&touched);
        character->StickToFloor(Vec3(0, -1, 0), {}, {}, {}, {}, temp);
        tally.Add(touched.first == cLower);
    }
    tally.Print();
}

// A wheel over the boxes, by each of the three ways a wheel looks for the ground.
void WheelTie()
{
    Ref<VehicleCollisionTester> ray = new VehicleCollisionTesterRay(0);
    Ref<VehicleCollisionTester> sphere = new VehicleCollisionTesterCastSphere(0, 0.1f);
    Ref<VehicleCollisionTester> cylinder = new VehicleCollisionTesterCastCylinder(0);
    for (auto [name, tester] : { std::pair("wheel-tie/ray", ray), std::pair("wheel-tie/sphere", sphere), std::pair("wheel-tie/cylinder", cylinder) })
    {
        Tally tally { name };
        for (bool higher_first : { false, true })
        {
            World world;
            AddTwins(world, higher_first);
            RVec3 at(0, 0.5, 0);
            BodyCreationSettings chassis(new BoxShape(Vec3::sReplicate(0.2f)), at, Quat::sIdentity(), EMotionType::Dynamic, 0);
            Body *car = world.Bodies().CreateBodyWithID(cThird, chassis);
            VehicleConstraintSettings settings;
            settings.mController = new WheeledVehicleControllerSettings;
            settings.mWheels.push_back(new WheelSettingsWV);
            Ref<VehicleConstraint> vehicle = new VehicleConstraint(*car, settings);
            Body *ground = nullptr;
            SubShapeID part;
            RVec3 position;
            Vec3 normal;
            float length;
            bool found = tester->Collide(world.system, *vehicle, 0, at, Vec3(0, -1, 0), cThird, ground, part, position, normal, length);
            tally.Add(found && ground->GetID() == cLower);
        }
        tally.Print();
    }
}

// ---- contact-forget: a body whose contacts are invalid begins the next step without their impulses, and no other body
// does. To a listener they go on

uint sAllocations = 0;

// Two crates at rest on the ground, apart.
struct Crates
{
    // How often it's told of each.
    struct Heard final : public ContactListener
    {
        void OnContactAdded(const Body &, const Body &, const ContactManifold &, ContactSettings &) override { ++added; }
        void OnContactPersisted(const Body &, const Body &, const ContactManifold &, ContactSettings &) override { ++persisted; }
        void OnContactRemoved(const SubShapeIDPair &) override { ++removed; }

        uint added = 0, persisted = 0, removed = 0;
    };

    Crates()
    {
        world.system.SetContactListener(&heard);
        BodyCreationSettings ground(new BoxShape(Vec3(20, 0.5f, 20)), RVec3(0, -0.5, 0), Quat::sIdentity(), EMotionType::Static, 0);
        world.Bodies().CreateAndAddBody(ground, EActivation::DontActivate);
        for (uint i = 0; i < 2; ++i)
        {
            BodyCreationSettings crate(new BoxShape(Vec3::sReplicate(0.5f)), RVec3(5.0 * i, 0.49, 0), Quat::sIdentity(), EMotionType::Dynamic, 0);
            crate.mAllowSleeping = false;
            ids[i] = world.Bodies().CreateAndAddBody(crate, EActivation::Activate);
        }
    }

    void Step() { world.system.Update(1.0f / 60.0f, 1, &temp, &jobs); }

    // Puts them where another's are, and as fast.
    void Copy(Crates &from)
    {
        for (uint i = 0; i < 2; ++i)
        {
            RVec3 at;
            Quat turn;
            Vec3 linear, angular;
            from.world.Bodies().GetPositionAndRotation(from.ids[i], at, turn);
            from.world.Bodies().GetLinearAndAngularVelocity(from.ids[i], linear, angular);
            world.Bodies().SetPositionRotationAndVelocity(ids[i], at, turn, linear, angular);
        }
    }

    bool IsAs(Crates &other, uint i)
    {
        BodyInterface &mine = world.Bodies(), &others = other.world.Bodies();
        BodyID a = ids[i], b = other.ids[i];
        return mine.GetPosition(a) == others.GetPosition(b) && mine.GetRotation(a) == others.GetRotation(b)
            && mine.GetLinearVelocity(a) == others.GetLinearVelocity(b) && mine.GetAngularVelocity(a) == others.GetAngularVelocity(b);
    }

    Heard heard;
    World world;
    BodyID ids[2];
    TempAllocatorMalloc temp;
    JobSystemSingleThreaded jobs { cMaxPhysicsJobs };
};

void ContactForget()
{
    Tally impulses { "contact-forget/impulses" }, room { "contact-forget/room" };
    for (uint steps : { 5, 20, 60 })
    {
        Crates kept, forgotten, fresh;
        for (uint i = 0; i < steps; ++i)
        {
            kept.Step();
            forgotten.Step();
        }
        fresh.Copy(kept);
        forgotten.world.Bodies().InvalidateContactCache(forgotten.ids[0]);
        for (Crates *crates : { &kept, &forgotten, &fresh })
        {
            for (BodyID id : crates->ids)
                crates->world.Bodies().AddLinearVelocity(id, Vec3(0.1f, 0, 0));
            crates->Step();
        }
        const Crates::Heard &heard = forgotten.heard;
        bool goes_on = heard.added == 2 && heard.persisted == 2 * steps && heard.removed == 0;
        impulses.Add(!kept.IsAs(fresh, 0) && forgotten.IsAs(fresh, 0) && forgotten.IsAs(kept, 1) && goes_on);
    }
    impulses.Print();

    Crates crates;
    uint before = sAllocations;
    for (BodyID id : crates.ids)
        crates.world.Bodies().InvalidateContactCache(id);
    room.Add(sAllocations == before);
    room.Print();
}

} // namespace

int main()
{
    RegisterDefaultAllocator();
    static const AllocateFunction allocate = Allocate;
    static const ReallocateFunction reallocate = Reallocate;
    Allocate = [](size_t size) { return ++sAllocations, allocate(size); };
    Reallocate = [](void *block, size_t old_size, size_t new_size) { return ++sAllocations, reallocate(block, old_size, new_size); };
    Factory::sInstance = new Factory();
    RegisterTypes();
    QueryBounds();
    CcdTie();
    CharacterTie();
    WheelTie();
    ContactForget();
    return 0;
}
