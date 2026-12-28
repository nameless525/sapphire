// One figure in a world: its parts are bodies that stay in the world for good, and a start puts them back where the
// caller says, so nothing is made or freed after the first. Its joints are made anew at each start, in place.
//
// Jolt solves contacts, joints and limits. What a figure does besides (damping, being driven to a pose, coming to rest)
// is the caller's: it changes the velocities between steps.

#include "library.h"

#include "ground.h"

#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Collision/CollisionCollectorImpl.h>
#include <Jolt/Physics/Collision/CollisionDispatch.h>
#include <Jolt/Physics/Collision/ContactListener.h>
#include <Jolt/Physics/Collision/GroupFilter.h>
#include <Jolt/Physics/Collision/ManifoldBetweenTwoFaces.h>
#include <Jolt/Physics/Constraints/HingeConstraint.h>
#include <Jolt/Physics/Constraints/SwingTwistConstraint.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/PhysicsUpdateContext.h>
#include <Jolt/Physics/StateRecorder.h>

#include <cmath>
#include <cstring>
#include <new>
#include <optional>

using namespace JPH;

// src/figure.rs holds its own to the same sizes.
static_assert(sizeof(SjPart) == 32);
static_assert(sizeof(SjJoint) == 96);
static_assert(sizeof(SjFigure) == 48);
static_assert(sizeof(SjPartState) == 52);
static_assert(sizeof(SjPiece) == 44);
static_assert(sizeof(SjFigureStep) == 56);
static_assert(sizeof(SjFigureReport) == 32);

namespace {

// ---- Values

template <size_t N>
bool Within(const float (&values)[N], float limit)
{
    for (float value : values)
        if (!(std::abs(value) <= limit)) // so that NaN fails too
            return false;
    return true;
}

Vec3 Load(const float (&v)[3]) { return Vec3(v[0], v[1], v[2]); }
Quat Turn(const float (&q)[4]) { return Quat(q[0], q[1], q[2], q[3]).Normalized(); }

bool NearUnit(float length_squared) { return std::abs(length_squared - 1.0f) <= 1.0e-3f; }
bool IsUnit(const float (&v)[3]) { return Within(v, 1.1f) && NearUnit(Load(v).LengthSq()); }
bool IsTurn(const float (&q)[4]) { return Within(q, 1.1f) && NearUnit(Vec4(q[0], q[1], q[2], q[3]).LengthSq()); }

constexpr float cMaxSpeed = 500.0f;
constexpr float cMaxSpin = 0.25f * JPH_PI * 60.0f;
constexpr float cMaxAway = 1.0e4f;
constexpr float cFastest = 1.0e15f; // more than a step returns, a held part's speed included, wherever it fell to
// How much of a joint's gap, or of its turn past a limit, a position pass puts right. By Jolt's 0.2 an arm caught under
// a chest stays past its limits for most of a second.
constexpr float cJointCorrection = 0.5f;
// The same of each point of a contact. It has up to four, and Jolt works them all out from where the bodies were before
// the first: with a larger share they'd put right more than is wrong together, and the limb would hop.
constexpr float cContactCorrection = 0.25f;
constexpr float cShortest = 1.0e-4f; // m: a capsule with less between its ends is a sphere

bool IsValid(const SjPart &part)
{
    if (part.shape > SJ_CAPSULE || !(part.mass > 0.0f && part.mass <= 1.0e6f))
        return false;
    for (float moment : part.inertia)
        if (!(moment > 0.0f && moment <= 1.0e9f))
            return false;
    // Jolt takes the inertia of a body this hard to tell from a point for that of a sphere of 1 m.
    if (Load(part.inertia).IsNearZero())
        return false;
    for (uint i = 0; i < 3; ++i)
    {
        bool has = i == 0 || part.shape == SJ_BOX || (i == 1 && part.shape == SJ_CAPSULE);
        bool may_be_none = i == 0 && part.shape == SJ_CAPSULE && part.size[0] >= 0.0f && part.size[0] < cShortest;
        if (!(has ? (part.size[i] >= cShortest && part.size[i] <= 100.0f) || may_be_none : part.size[i] == 0.0f))
            return false;
    }
    return true;
}

bool IsValid(const SjJoint &joint, uint parts)
{
    if (joint.parent >= parts || joint.child >= parts || joint.parent == joint.child || joint.kind > SJ_HINGE)
        return false;
    for (uint side = 0; side < 2; ++side)
        if (!Within(joint.anchor[side], 100.0f) || !IsUnit(joint.axis[side]) || !IsUnit(joint.reference[side])
            || !(std::abs(Load(joint.axis[side]).Dot(Load(joint.reference[side]))) <= 1.0e-2f))
            return false;
    if (!Within(joint.limit, 3.1416f))
        return false;
    return joint.kind == SJ_CONE ? joint.limit[0] > 0.0f && joint.limit[1] <= joint.limit[2]
                                 : joint.limit[0] <= joint.limit[1] && joint.limit[2] == 0.0f;
}

bool IsValid(const SjFigure &figure)
{
    if (figure.part_count < 1 || figure.part_count > SJ_MAX_PARTS || figure.joint_count >= SJ_MAX_PARTS)
        return false;
    for (uint i = 0; i < figure.part_count; ++i)
        if (!IsValid(figure.parts[i]))
            return false;
    for (uint i = 0; i < figure.joint_count; ++i)
        if (!IsValid(figure.joints[i], figure.part_count))
            return false;
    return figure.friction >= 0.0f && figure.friction <= 100.0f && figure.restitution >= 0.0f && figure.restitution <= 1.0f
        && figure.overlap >= 0.0f && figure.overlap <= 1.0f && figure.max_speed > 0.0f && figure.max_speed <= cMaxSpeed
        && figure.max_spin > 0.0f && figure.max_spin <= cMaxSpin;
}

bool IsValid(const SjPartState &state)
{
    return Within(state.position, cMaxAway) && IsTurn(state.rotation) && Within(state.linear, cFastest)
        && Within(state.angular, cFastest);
}

bool IsValid(const SjFigureStep &step)
{
    return step.seconds >= 1.0e-7f && step.seconds <= 0.1f && Within(step.gravity, 1000.0f) && step.velocity_passes >= 2
        && step.velocity_passes <= 32 && step.position_passes <= 32 && step.hold <= 1
        && (step.hold == 0 || (Within(step.place.position, cMaxAway) && IsTurn(step.place.rotation)));
}

template <class T>
bool AllValid(const T *values, uint count)
{
    for (uint i = 0; i < count; ++i)
        if (!IsValid(values[i]))
            return false;
    return true;
}

// ---- The pieces of a figure

// Which parts never meet.
class Apart final : public GroupFilter
{
public:
    Apart() { SetEmbedded(); }
    void Set(uint a, uint b)
    {
        mMasks[a] |= 1u << b;
        mMasks[b] |= 1u << a;
    }
    bool CanCollide(const CollisionGroup &a, const CollisionGroup &b) const override
    {
        // The ground's body has no filter, and no part either.
        return b.GetGroupFilter() == nullptr || (mMasks[a.GetSubGroupID()] >> b.GetSubGroupID() & 1) == 0;
    }

private:
    uint32 mMasks[SJ_MAX_PARTS] = {};
};

// Jolt finds where two bodies touch by clipping their faces against each other. For a limb across a box's edge neither
// face is what touches: the points it leaves may be apart, however deep the limb is, and nothing pushes it out. Without
// the faces Jolt takes the deepest point alone.
class Deepest final : public CollideShapeCollector
{
public:
    explicit Deepest(CollideShapeCollector &to) : CollideShapeCollector(to), mTo(to) { }
    void AddHit(const CollideShapeResult &hit) override
    {
        ContactPoints on1, on2;
        ManifoldBetweenTwoFaces(hit.mContactPointOn1, hit.mContactPointOn2, hit.mPenetrationAxis, cFar, hit.mShape1Face, hit.mShape2Face, on1, on2);
        Vec3 axis = hit.mPenetrationAxis.NormalizedOr(Vec3::sZero());
        float deepest = -cFar;
        for (uint i = 0; i < on1.size(); ++i)
            deepest = max(deepest, axis.Dot(on1[i] - on2[i]));
        if (deepest >= hit.mPenetrationDepth - cMissed)
            mTo.AddHit(hit);
        else
        {
            CollideShapeResult point = hit;
            point.mShape1Face.clear();
            point.mShape2Face.clear();
            mTo.AddHit(point);
        }
        if (mTo.ShouldEarlyOut())
            ForceEarlyOut();
    }

    static void sCollide(const Body &a, const Body &b, Mat44Arg at_a, Mat44Arg at_b, CollideShapeSettings &settings, CollideShapeCollector &to, const ShapeFilter &filter)
    {
        Deepest deepest(to);
        PhysicsSystem::sDefaultSimCollideBodyVsBody(a, b, at_a, at_b, settings, deepest, filter);
    }

private:
    static constexpr float cFar = 1.0f;
    static constexpr float cMissed = 1.0e-3f;
    CollideShapeCollector &mTo;
};

// A fixed number of things that never move.
template <class T>
class Row
{
public:
    explicit Row(uint count) : mThings(new T[count]), mCount(count) { }
    ~Row() { delete[] mThings; }
    Row(const Row &) = delete;
    Row &operator=(const Row &) = delete;

    uint size() const { return mCount; }
    T *begin() const { return mThings; }
    T *end() const { return mThings + mCount; }
    T &operator[](uint i) const { return mThings[i]; }

private:
    T *mThings;
    uint mCount;
};

struct Part
{
    JPH_OVERRIDE_NEW_DELETE

    Body *body = nullptr;
    Placed shape;
};

// One of Jolt's joints, put right by cJointCorrection a pass. Jolt has one share for a world's joints and contacts alike.
class FirmJoint final : public TwoBodyConstraint
{
public:
    JPH_OVERRIDE_NEW_DELETE

    // Of the settings, which could be any joint's, only the passes and the priority are read.
    FirmJoint(Body &parent, Body &child, TwoBodyConstraint &joint) :
        TwoBodyConstraint(parent, child, HingeConstraintSettings()), mJoint(joint) { SetEmbedded(); }

    EConstraintSubType GetSubType() const override { return mJoint.GetSubType(); }
    void NotifyShapeChanged(const BodyID &body, Vec3Arg by) override { mJoint.NotifyShapeChanged(body, by); }
    void ResetWarmStart() override { mJoint.ResetWarmStart(); }
    void SetupVelocityConstraint(float seconds) override { mJoint.SetupVelocityConstraint(seconds); }
    void WarmStartVelocityConstraint(float ratio) override { mJoint.WarmStartVelocityConstraint(ratio); }
    bool SolveVelocityConstraint(float seconds) override { return mJoint.SolveVelocityConstraint(seconds); }
    bool SolvePositionConstraint(float seconds, float) override { return mJoint.SolvePositionConstraint(seconds, cJointCorrection); }
    void SaveState(StateRecorder &out) const override { mJoint.SaveState(out); }
    void RestoreState(StateRecorder &in) override { mJoint.RestoreState(in); }
    Ref<ConstraintSettings> GetConstraintSettings() const override { return mJoint.GetConstraintSettings(); }
    Mat44 GetConstraintToBody1Matrix() const override { return mJoint.GetConstraintToBody1Matrix(); }
    Mat44 GetConstraintToBody2Matrix() const override { return mJoint.GetConstraintToBody2Matrix(); }

private:
    TwoBodyConstraint &mJoint;
};

// Room for a joint, made in place.
class Joint
{
public:
    JPH_OVERRIDE_NEW_DELETE

    Joint() = default;
    Joint(const Joint &) = delete;
    Joint &operator=(const Joint &) = delete;
    ~Joint() { Clear(); }

    void Clear()
    {
        mFirm.reset();
        if (mMade != nullptr)
            mMade->~TwoBodyConstraint();
        mMade = nullptr;
    }
    TwoBodyConstraint *Get() { return mFirm ? &*mFirm : nullptr; }

    void Make(const SjJoint &from, Body &parent, Body &child)
    {
        Clear();
        Vec3 axis1 = Load(from.axis[0]).Normalized(), axis2 = Load(from.axis[1]).Normalized();
        Vec3 across1 = Across(Load(from.reference[0]), axis1), across2 = Across(Load(from.reference[1]), axis2);
        // Jolt's hinge wants limits either side of 0, and they needn't be. So the parent's reference is turned to the
        // middle of them.
        float least = from.kind == SJ_CONE ? from.limit[1] : from.limit[0];
        float most = from.kind == SJ_CONE ? from.limit[2] : from.limit[1];
        float half = max(0.5f * (most - least), 1.0e-3f);
        across1 = Quat::sRotation(axis1, 0.5f * (most + least)) * across1;
        if (from.kind == SJ_CONE)
        {
            SwingTwistConstraintSettings settings;
            settings.mSpace = EConstraintSpace::LocalToBodyCOM;
            settings.mPosition1 = RVec3(Load(from.anchor[0]));
            settings.mPosition2 = RVec3(Load(from.anchor[1]));
            settings.mTwistAxis1 = axis1;
            settings.mTwistAxis2 = axis2;
            settings.mPlaneAxis1 = across1;
            settings.mPlaneAxis2 = across2;
            settings.mNormalHalfConeAngle = settings.mPlaneHalfConeAngle = min(from.limit[0], JPH_PI);
            settings.mTwistMinAngle = -min(half, JPH_PI);
            settings.mTwistMaxAngle = min(half, JPH_PI);
            mMade = ::new (static_cast<void *>(mStorage)) SwingTwistConstraint(parent, child, settings);
        }
        else
        {
            HingeConstraintSettings settings;
            settings.mSpace = EConstraintSpace::LocalToBodyCOM;
            settings.mPoint1 = RVec3(Load(from.anchor[0]));
            settings.mPoint2 = RVec3(Load(from.anchor[1]));
            settings.mHingeAxis1 = axis1;
            settings.mHingeAxis2 = axis2;
            settings.mNormalAxis1 = across1;
            settings.mNormalAxis2 = across2;
            settings.mLimitsMin = -min(half, JPH_PI);
            settings.mLimitsMax = min(half, JPH_PI);
            mMade = ::new (static_cast<void *>(mStorage)) HingeConstraint(parent, child, settings);
        }
        mMade->SetEmbedded();
        mFirm.emplace(parent, child, *mMade);
    }

private:
    static Vec3 Across(Vec3Arg reference, Vec3Arg axis) { return (reference - axis * axis.Dot(reference)).Normalized(); }

    alignas(16) uint8 mStorage[max(sizeof(SwingTwistConstraint), sizeof(HingeConstraint))];
    static_assert(alignof(SwingTwistConstraint) <= 16 && alignof(HingeConstraint) <= 16);
    TwoBodyConstraint *mMade = nullptr;
    std::optional<FirmJoint> mFirm; // what the world holds
};

// A saved state with no contacts and, with `Global`, no step before it, which is how a world begins.
class Nothing final : public StateRecorder
{
public:
    explicit Nothing(EStateRecorderState has) : mHas(has) { }
    void WriteBytes(const void *, size_t) override { }
    void ReadBytes(void *data, size_t size) override
    {
        std::memset(data, 0, size);
        if (!mBegan)
        {
            JPH_ASSERT(size == sizeof(EStateRecorderState));
            std::memcpy(data, &mHas, sizeof(mHas));
        }
        mBegan = true;
    }
    bool IsEOF() const override { return false; }
    bool IsFailed() const override { return false; }

private:
    EStateRecorderState mHas;
    bool mBegan = false;
};

enum : ObjectLayer { cLayerStatic = 0, cLayerMoving = 1 }; // bridge.cpp's

class Figure final : public WorldPart, public ContactListener
{
public:
    Figure(WorldView &world, const SjFigure &figure, const SjPartState *rest) :
        mSystem(world.System()),
        mParts(figure.part_count),
        mJoints(figure.joint_count)
    {
        mStandIn.SetEmbedded();
        mGround.SetEmbedded();
        BodyInterface &bodies = mSystem.GetBodyInterfaceNoLock();

        BodyCreationSettings still(&mGround, RVec3::sZero(), Quat::sIdentity(), EMotionType::Static, cLayerStatic);
        mGroundBody = bodies.CreateBody(still);
        bodies.AddBody(mGroundBody->GetID(), EActivation::DontActivate);
        for (uint i = 0; i < figure.part_count; ++i)
        {
            BodyCreationSettings settings(&mStandIn, RVec3::sZero(), Quat::sIdentity(), EMotionType::Dynamic, cLayerMoving);
            settings.mMotionQuality = EMotionQuality::LinearCast;
            settings.mAllowSleeping = false; // the caller says when it rests
            settings.mLinearDamping = settings.mAngularDamping = 0.0f;
            settings.mCollisionGroup = CollisionGroup(&mApart, 0, i);
            mParts[i].body = bodies.CreateBody(settings);
            bodies.AddBody(mParts[i].body->GetID(), EActivation::DontActivate);
        }
        mSystem.SetContactListener(this);
        mSystem.SetSimCollideBodyVsBody(&Deepest::sCollide);

        world.Reserve(StepMemory());
        Build(figure);
        for (uint i = 0; i < figure.joint_count; ++i)
            mApart.Set(figure.joints[i].parent, figure.joints[i].child);
        KeepApart(rest);
        // Jolt's lists take their room as they're first used. This uses them all.
        Start(figure, rest);
    }

    ~Figure() override
    {
        mSystem.SetContactListener(nullptr);
        ClearJoints();
        BodyInterface &bodies = mSystem.GetBodyInterfaceNoLock();
        for (Part &part : mParts)
            Drop(bodies, part.body);
        Drop(bodies, mGroundBody);
    }

    uint PartCount() const { return mParts.size(); }
    uint JointCount() const { return mJoints.size(); }

    void Start(const SjFigure &figure, const SjPartState *states)
    {
        Build(figure);
        BodyInterface &bodies = mSystem.GetBodyInterfaceNoLock();
        // Jolt meets pairs in the order of its tree, which it builds from the one before, and that says which contacts it
        // drops when there's no room for all. So the tree is emptied first, and filled in the parts' order.
        for (const Part &part : mParts)
            bodies.RemoveBody(part.body->GetID());
        mSystem.OptimizeBroadPhase();
        for (uint i = 0; i < mParts.size(); ++i)
        {
            BodyID id = mParts[i].body->GetID();
            bodies.SetPositionAndRotation(id, RVec3(Load(states[i].position)), Turn(states[i].rotation), EActivation::DontActivate);
            bodies.AddBody(id, EActivation::Activate);
        }
        Nothing nothing(EStateRecorderState::Global | EStateRecorderState::Contacts);
        mSystem.RestoreState(nothing);
        // A tree built from where the parts now are, in room Jolt already has.
        mSystem.OptimizeBroadPhase();
    }

    void SetGround(const SjPiece *pieces, uint count)
    {
        mGround.Set(pieces, count);
        // Jolt knows a contact by its piece's number, and would begin the next step with the friction of whatever had
        // that number before.
        Nothing nothing(EStateRecorderState::Contacts);
        mSystem.RestoreState(nothing);
    }

    void Step(WorldView &world, const SjFigureStep &step, SjPartState *states, SjFigureReport &out)
    {
        PhysicsSettings settings = mSystem.GetPhysicsSettings();
        settings.mNumVelocitySteps = step.velocity_passes;
        settings.mNumPositionSteps = step.position_passes;
        settings.mPenetrationSlop = mOverlap;
        settings.mBaumgarte = cContactCorrection;
        mSystem.SetPhysicsSettings(settings);
        mSystem.SetGravity(Load(step.gravity));

        for (uint i = 0; i < mParts.size(); ++i)
        {
            Body &body = *mParts[i].body;
            if (i == 0)
                body.SetMotionType(step.hold != 0 ? EMotionType::Kinematic : EMotionType::Dynamic);
            if (i == 0 && step.hold != 0)
                body.MoveKinematic(RVec3(Load(step.place.position)), Turn(step.place.rotation), step.seconds);
            else
            {
                body.SetLinearVelocityClamped(Load(states[i].linear));
                body.SetAngularVelocityClamped(Load(states[i].angular));
            }
        }
        mTouching = 0;
        mContacts = 0;
        SjStepReport stepped;
        world.Step(step.seconds, stepped);
        out = { mTouching, mContacts, stepped.overflow, 0, stepped.temp_peak, stepped.temp_capacity };

        for (uint i = 0; i < mParts.size(); ++i)
        {
            const Body &body = *mParts[i].body;
            Vec3(body.GetPosition()).StoreFloat3(reinterpret_cast<Float3 *>(states[i].position));
            body.GetRotation().GetXYZW().StoreFloat4(reinterpret_cast<Float4 *>(states[i].rotation));
            body.GetLinearVelocity().StoreFloat3(reinterpret_cast<Float3 *>(states[i].linear));
            body.GetAngularVelocity().StoreFloat3(reinterpret_cast<Float3 *>(states[i].angular));
        }
    }

    void Write(StreamOut &out) const override
    {
        for (const Part &part : mParts)
        {
            part.shape.Get()->SaveBinaryState(out);
            out.Write(part.body->GetMotionType());
        }
        mGround.Write(out);
    }

    void OnContactAdded(const Body &a, const Body &b, const ContactManifold &manifold, ContactSettings &) override { Touch(a, b, manifold); }
    void OnContactPersisted(const Body &a, const Body &b, const ContactManifold &manifold, ContactSettings &) override { Touch(a, b, manifold); }

private:
    static void Drop(BodyInterface &bodies, Body *body)
    {
        bodies.RemoveBody(body->GetID());
        bodies.DestroyBody(body->GetID());
    }

    void Touch(const Body &a, const Body &b, const ContactManifold &manifold)
    {
        ++mContacts;
        const Body &part = a.IsStatic() ? b : a;
        // Jolt hands over surfaces up to 2 cm apart, for what the step may bring.
        if ((a.IsStatic() || b.IsStatic()) && manifold.mPenetrationDepth > -1.0e-3f)
            mTouching |= 1u << part.GetCollisionGroup().GetSubGroupID();
    }

    void ClearJoints()
    {
        for (uint i = mJoints.size(); i-- > 0;)
            if (mJoints[i].Get() != nullptr)
            {
                mSystem.RemoveConstraint(mJoints[i].Get());
                mJoints[i].Clear();
            }
    }

    // Gives every part its shape and mass, and makes the joints. Leaves the parts at rest.
    void Build(const SjFigure &figure)
    {
        ClearJoints();
        BodyInterface &bodies = mSystem.GetBodyInterfaceNoLock();
        for (uint i = 0; i < mParts.size(); ++i)
        {
            Part &part = mParts[i];
            const SjPart &from = figure.parts[i];
            Body &body = *part.body;
            bodies.DeactivateBody(body.GetID());
            body.SetMotionType(EMotionType::Dynamic);
            body.SetShapeInternal(&mStandIn, false); // lets go of the shape about to go
            const Shape *shape = from.shape == SJ_BOX ? part.shape.Make<BoxShape>(Load(from.size), Rounding(Load(from.size)))
                : from.shape == SJ_SPHERE             ? part.shape.Make<SphereShape>(from.size[0])
                : from.size[0] < cShortest            ? part.shape.Make<SphereShape>(from.size[1])
                                                      : part.shape.Make<CapsuleShape>(from.size[0], from.size[1]);
            body.SetShapeInternal(shape, false);
            body.SetFriction(figure.friction);
            body.SetRestitution(figure.restitution);
            MotionProperties &motion = *body.GetMotionProperties();
            motion.SetInverseMass(1.0f / from.mass);
            motion.SetInverseInertia(Vec3::sOne() / Load(from.inertia), Quat::sIdentity());
            motion.SetMaxLinearVelocity(figure.max_speed);
            motion.SetMaxAngularVelocity(figure.max_spin);
        }
        mGroundBody->SetFriction(figure.friction);
        mGroundBody->SetRestitution(figure.restitution);
        mOverlap = figure.overlap;
        for (uint i = 0; i < mJoints.size(); ++i)
        {
            const SjJoint &from = figure.joints[i];
            mJoints[i].Make(from, *mParts[from.parent].body, *mParts[from.child].body);
            mSystem.AddConstraint(mJoints[i].Get());
        }
    }

    void KeepApart(const SjPartState *rest)
    {
        CollideShapeSettings settings;
        for (uint a = 0; a < mParts.size(); ++a)
            for (uint b = 0; b < a; ++b)
            {
                Mat44 at_a = Mat44::sRotationTranslation(Turn(rest[a].rotation), Load(rest[a].position));
                Mat44 at_b = Mat44::sRotationTranslation(Turn(rest[b].rotation), Load(rest[b].position));
                AnyHitCollisionCollector<CollideShapeCollector> hit;
                CollisionDispatch::sCollideShapeVsShape(mParts[a].shape.Get(), mParts[b].shape.Get(), Vec3::sOne(), Vec3::sOne(),
                    at_a, at_b, SubShapeIDCreator(), SubShapeIDCreator(), settings, hit);
                if (hit.HadHit())
                    mApart.Set(a, b);
            }
    }

    // What a step takes besides StepMemory() in bridge.cpp: for the joints and for the parts that are swept.
    size_t StepMemory() const
    {
        size_t parts = mParts.size(), joints = mJoints.size(), total = 0;
        auto add = [&total](size_t count, size_t size) { total += AlignUp(count * size, size_t(JPH_RVECTOR_ALIGNMENT)); };
        add(joints, sizeof(Constraint *));   // the active ones
        add(joints, sizeof(uint32));         // the body each links to
        add(joints, sizeof(uint32));         // joints by island
        add(parts + 2, sizeof(uint32));      // where each island's end
        add(joints, 2 * sizeof(uint32));     // a large island's splits, and the joints by split
        add(parts, sizeof(PhysicsUpdateContext::Step::CCDBody));
        add(parts, sizeof(void *));          // those in order
        return total;
    }

    PhysicsSystem &mSystem;
    Apart mApart;
    SphereShape mStandIn { 1.0f };
    Ground mGround;
    Body *mGroundBody = nullptr;
    Row<Part> mParts;
    Row<Joint> mJoints;
    float mOverlap = 0.0f;
    uint32 mTouching = 0;
    uint32 mContacts = 0;
};

// Runs `visit` on a world's figure.
template <class Visit>
SjStatus WithFigure(uint64_t world, Visit visit)
{
    return WithWorld(world, [&visit](WorldView &view) {
        // Only this file makes a world's part.
        Figure *figure = static_cast<Figure *>(view.Part());
        return figure == nullptr ? SjStatus(SJ_NO_FIGURE) : visit(view, *figure);
    });
}

} // namespace

extern "C" {

SjStatus sj_figure_create(uint64_t world, const SjFigure *figure, const SjPartState *rest) noexcept
{
    if (figure == nullptr || figure->parts == nullptr || (figure->joints == nullptr && figure->joint_count != 0) || rest == nullptr)
        return SJ_NULL_POINTER;
    if (!IsValid(*figure) || !AllValid(rest, figure->part_count))
        return SJ_INVALID_VALUE;
    return WithWorld(world, [&](WorldView &view) -> SjStatus {
        const PhysicsSystem &system = view.System();
        if (view.Part() != nullptr || system.GetNumBodies() != 0 || figure->part_count + 1 > system.GetMaxBodies())
            return SJ_WORLD_FULL;
        view.SetPart(new Figure(view, *figure, rest));
        return SJ_OK;
    });
}

SjStatus sj_figure_start(uint64_t world, const SjFigure *figure, const SjPartState *states) noexcept
{
    if (figure == nullptr || figure->parts == nullptr || (figure->joints == nullptr && figure->joint_count != 0) || states == nullptr)
        return SJ_NULL_POINTER;
    if (!IsValid(*figure) || !AllValid(states, figure->part_count))
        return SJ_INVALID_VALUE;
    return WithFigure(world, [&](WorldView &, Figure &in) -> SjStatus {
        if (figure->part_count != in.PartCount() || figure->joint_count != in.JointCount())
            return SJ_INVALID_VALUE;
        in.Start(*figure, states);
        return SJ_OK;
    });
}

SjStatus sj_figure_ground(uint64_t world, const SjPiece *pieces, uint32_t count) noexcept
{
    if (pieces == nullptr && count != 0)
        return SJ_NULL_POINTER;
    if (count > SJ_MAX_PIECES)
        return SJ_INVALID_VALUE;
    for (uint i = 0; i < count; ++i)
        if (!Ground::IsValid(pieces[i]))
            return SJ_INVALID_VALUE;
    return WithFigure(world, [&](WorldView &, Figure &in) -> SjStatus {
        in.SetGround(pieces, count);
        return SJ_OK;
    });
}

SjStatus sj_figure_step(uint64_t world, const SjFigureStep *step, SjPartState *states, SjFigureReport *out) noexcept
{
    if (step == nullptr || states == nullptr || out == nullptr)
        return SJ_NULL_POINTER;
    if (!IsValid(*step))
        return SJ_INVALID_VALUE;
    return WithFigure(world, [&](WorldView &view, Figure &in) -> SjStatus {
        for (uint i = step->hold; i < in.PartCount(); ++i) // a held part's isn't read
            if (!Within(states[i].linear, cFastest) || !Within(states[i].angular, cFastest))
                return SJ_INVALID_VALUE;
        in.Step(view, *step, states, *out);
        return out->overflow == 0 ? SJ_OK : SJ_STEP_OVERFLOW;
    });
}

} // extern "C"
