// The probe behind elbow.rs. The elbow is cpp/figure.cpp's: Jolt's SwingTwistConstraint with a pyramid, the forearm its
// first body and the bend its twist.
//
// It prints a line for each promise, `<name> <broken> <asked>`: how often it was asked, and how often it didn't hold.

#include <Jolt/Jolt.h>

#include <Jolt/Core/Factory.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Collision/Shape/CapsuleShape.h>
#include <Jolt/Physics/Constraints/SwingTwistConstraint.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/RegisterTypes.h>

#include <cstdio>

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

// The two parts of an arm touch at the elbow.
struct Apart final : public ObjectLayerPairFilter
{
    bool ShouldCollide(ObjectLayer, ObjectLayer) const override { return false; }
};

const Vec3 cAxis = Vec3(1, 0, 0), cAlong = Vec3(0, -1, 0);

// The forearm in the upper arm's space, in degrees: turned about its length, then strayed toward the axis, then bent.
Quat Posed(float bend, float stray, float turn)
{
    return Quat::sRotation(cAxis, DegreesToRadians(bend)) * Quat::sRotation(cAlong.Cross(cAxis), DegreesToRadians(stray))
        * Quat::sRotation(cAlong, DegreesToRadians(turn));
}

float Apartness(QuatArg a, QuatArg b) { return RadiansToDegrees(2.0f * ACos(min(1.0f, abs(a.Dot(b))))); }

struct Space
{
    Space()
    {
        system.Init(4, 1, 16, 16, tree, every_tree, apart);
        system.SetGravity(Vec3::sZero());
    }

    Body &Make(float y, EMotionType motion)
    {
        BodyCreationSettings settings(new CapsuleShape(0.1f, 0.04f), RVec3(0, y, 0), Quat::sIdentity(), motion, 0);
        settings.mAllowSleeping = false;
        Body &body = *system.GetBodyInterface().CreateBody(settings);
        system.GetBodyInterface().AddBody(body.GetID(), EActivation::Activate);
        return body;
    }

    OneTree tree;
    ObjectVsBroadPhaseLayerFilter every_tree;
    Apart apart;
    PhysicsSystem system;
};

// An upper arm that nothing moves and a forearm.
struct Arm : public Space
{
    void Place(QuatArg turn, Vec3Arg spin)
    {
        Vec3 down = turn * Vec3(0, -0.14f, 0);
        system.GetBodyInterface().SetPositionRotationAndVelocity(
            forearm.GetID(), RVec3(0, -0.14f, 0) + down, turn.Normalized(), spin.Cross(down), spin);
    }

    void Step() { system.Update(1.0f / 60.0f, 1, &temp, &jobs); }

    TempAllocatorMalloc temp;
    JobSystemSingleThreaded jobs { cMaxPhysicsJobs };
    Body &upper = Make(0.0f, EMotionType::Static);
    Body &forearm = Make(-0.28f, EMotionType::Dynamic);
};

// It bends from -5 to 157 degrees, strays 5 and turns 80.
SwingTwistConstraint &Elbow(Arm &arm)
{
    SwingTwistConstraintSettings settings;
    settings.mSpace = EConstraintSpace::LocalToBodyCOM;
    settings.mSwingType = ESwingType::Pyramid;
    settings.mPosition1 = RVec3(0, 0.14f, 0);
    settings.mPosition2 = RVec3(0, -0.14f, 0);
    settings.mTwistAxis1 = settings.mTwistAxis2 = cAxis;
    settings.mPlaneAxis1 = cAlong;
    settings.mPlaneAxis2 = Quat::sRotation(cAxis, DegreesToRadians(76.0f)) * cAlong;
    settings.mPlaneHalfConeAngle = DegreesToRadians(5.0f);
    settings.mNormalHalfConeAngle = DegreesToRadians(80.0f);
    settings.mTwistMaxAngle = DegreesToRadians(81.0f);
    settings.mTwistMinAngle = -settings.mTwistMaxAngle;
    auto *elbow = static_cast<SwingTwistConstraint *>(settings.Create(arm.forearm, arm.upper));
    arm.system.AddConstraint(elbow);
    return *elbow;
}

// Told `wanted` as the turn of its second body in its first, does the motor bring the forearm there?
void Motor()
{
    Tally back { "motor/back-to-the-parent" }, on { "motor/on-to-the-child" };
    Arm arm;
    SwingTwistConstraint &elbow = Elbow(arm);
    elbow.GetSwingMotorSettings() = elbow.GetTwistMotorSettings() = MotorSettings(6.0f, 1.0f);
    elbow.SetSwingMotorState(EMotorState::Position);
    elbow.SetTwistMotorState(EMotorState::Position);
    for (float bend : { 0.0f, 40.0f, 90.0f, 150.0f })
        for (float stray : { -3.0f, 0.0f, 3.0f })
            for (float turn : { -70.0f, -30.0f, 0.0f, 45.0f, 75.0f })
                for (Tally *tally : { &back, &on })
                {
                    Quat wanted = Posed(bend, stray, turn);
                    elbow.ResetWarmStart();
                    arm.Place(Posed(70, 0, 0), Vec3::sZero());
                    elbow.SetTargetOrientationBS(tally == &back ? wanted.Conjugated() : wanted);
                    for (uint i = 0; i < 180; ++i)
                        arm.Step();
                    tally->Add(Apartness(arm.forearm.GetRotation(), wanted) < 0.5f);
                }
    back.Print();
    on.Print();
}

// What Jolt takes a pose for, which is what it holds to the limits. It splits off the bend first, by the shortest turn,
// and reads the stray and the turn from what's left. Without a stray that's the pose. A forearm that strays and is
// turned too reads as straying more, as turned a little less, and as bent more if the two have one sign and less if not:
// by 4.2 degrees at a stray of 5 and a turn of 80, and by 0.7 at 2 and 40.
void Reads()
{
    Tally straight { "reads/without-a-stray" }, strayed { "reads/with-a-stray" };
    Arm arm;
    SwingTwistConstraint &elbow = Elbow(arm);
    auto read = [&](float bend, float stray, float turn) {
        arm.Place(Posed(bend, stray, turn), Vec3::sZero());
        Quat swing, twist;
        elbow.GetRotationInConstraintSpace().GetSwingTwist(swing, twist);
        auto degrees = [](float sine, float cosine) { return RadiansToDegrees(2.0f * ATan2(sine, cosine)); };
        return Vec3(76.0f - degrees(twist.GetX(), twist.GetW()), -degrees(swing.GetY(), swing.GetW()),
            -degrees(swing.GetZ(), swing.GetW()));
    };
    for (float bend : { -5.0f, 0.0f, 40.0f, 90.0f, 150.0f, 157.0f })
        for (float turn = -80.0f; turn <= 80.0f; turn += 20.0f)
        {
            Vec3 off = read(bend, 0, turn) - Vec3(bend, 0, turn);
            straight.Add(off.Abs().ReduceMax() < 0.05f);
            for (float stray : { -5.0f, -2.0f, 2.0f, 5.0f })
            {
                off = read(bend, stray, turn) - Vec3(bend, stray, turn);
                bool more = off.GetY() * stray > -0.05f && off.GetX() * stray * turn > -0.05f;
                strayed.Add(more && abs(off.GetX()) < 4.25f && abs(off.GetY()) < 3.55f && abs(off.GetZ()) < 0.2f);
            }
        }
    Vec3 most = read(150, 5, 80), some = read(70, 2, 40);
    strayed.Add(most.IsClose(Vec3(154.2f, 8.5f, 79.82f), 1.0e-3f));
    strayed.Add(some.IsClose(Vec3(70.73f, 2.26f, 39.99f), 1.0e-3f));
    straight.Print();
    strayed.Print();
}

// Past its limits, whichever way, it has a row for its swing and one for its twist, over the three that hold its ends
// together: no more than a hinge has, which always solves for the two ways it doesn't turn.
void Rows()
{
    Tally rows { "rows" };
    uint most = 0;
    Arm arm;
    SwingTwistConstraint &elbow = Elbow(arm);
    for (float bend : { -10.0f, 70.0f, 165.0f })
        for (float stray : { -8.0f, 0.0f, 8.0f })
            for (float turn : { -90.0f, 0.0f, 90.0f })
                for (uint way = 0; way < 8; ++way)
                {
                    elbow.ResetWarmStart();
                    Vec3 spin(way & 1 ? 3.0f : -3.0f, way & 2 ? 3.0f : -3.0f, way & 4 ? 3.0f : -3.0f);
                    arm.Place(Posed(bend, stray, turn), spin);
                    arm.Step();
                    uint used = 0;
                    for (float pushed : { elbow.GetTotalLambdaSwingY(), elbow.GetTotalLambdaSwingZ(), elbow.GetTotalLambdaTwist() })
                        used += pushed != 0.0f;
                    most = max(most, used);
                    rows.Add(used <= 2);
                }
    rows.Add(most == 2); // or it was never held by both
    rows.Print();
}

} // namespace

int main()
{
    RegisterDefaultAllocator();
    Factory::sInstance = new Factory();
    RegisterTypes();
    Motor();
    Reads();
    Rows();
    return 0;
}
