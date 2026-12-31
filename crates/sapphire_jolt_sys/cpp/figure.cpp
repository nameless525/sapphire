// One figure in a world: its parts are bodies that stay in the world for good, and a start puts them back where the
// caller says, so nothing is made or freed after the first. A part whose place is empty is a body that isn't in the
// world. Its joints are made anew at each start, in place, and so is one that's held to something else between steps.
//
// The same calls give the same bits, however much room there is. That hangs on three things: the ground's body is made
// first and the parts after it by number, joints are solved in the order of their places, and nothing overflows. The
// rest of the room only says where things lie.
//
// Jolt solves contacts, joints and limits. What a figure does besides (damping, being driven to a pose, coming to rest)
// is the caller's: it changes the velocities between steps.

#include "library.h"

#include "ground.h"
#include "solver.h"
#include "visitor.h"

#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Collision/CollisionCollectorImpl.h>
#include <Jolt/Physics/Collision/CollisionDispatch.h>
#include <Jolt/Physics/Collision/ContactListener.h>
#include <Jolt/Physics/Collision/GroupFilter.h>
#include <Jolt/Physics/Collision/ManifoldBetweenTwoFaces.h>
#include <Jolt/Physics/Collision/Shape/MutableCompoundShape.h>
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
static_assert(sizeof(SjLimb) == 68);
static_assert(sizeof(SjJoint) == 108);
static_assert(sizeof(SjFigureRoom) == 12);
static_assert(sizeof(SjFigure) == 56);
static_assert(sizeof(SjPartState) == 52);
static_assert(sizeof(SjPiece) == 44);
static_assert(sizeof(SjLed) == 32);
static_assert(sizeof(SjPush) == 36);
static_assert(sizeof(SjFigureStep) == 40);
static_assert(sizeof(SjFigureReport) == 56);
static_assert(SJ_PART_WORDS * 32 == SJ_MAX_PARTS);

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
// A joint this far past its limit gets its people more passes over places: the cosine of half of 3°, and how many. A body's
// weight can hold an elbow 16° past its own against 3 passes, and lie so for good.
constexpr float cHalfPast = 0.99965732f;
constexpr uint32 cPastPasses = 12;
constexpr float cLeastSwing = 0.01f; // rad: Jolt locks an axis that swings by less than half a degree
constexpr float cShortest = 1.0e-4f; // m: a capsule with less between its ends is a sphere

bool IsValid(const SjPart &part)
{
    if ((part.shape > SJ_CAPSULE && part.shape != SJ_LIMB) || !(part.mass > 0.0f && part.mass <= 1.0e6f))
        return false;
    for (float moment : part.inertia)
        if (!(moment > 0.0f && moment <= 1.0e9f))
            return false;
    // Jolt takes the inertia of a body this hard to tell from a point for that of a sphere of 1 m.
    if (Load(part.inertia).IsNearZero())
        return false;
    for (uint i = 0; i < 3; ++i)
    {
        bool has = part.shape != SJ_LIMB && (i == 0 || part.shape == SJ_BOX || (i == 1 && part.shape == SJ_CAPSULE));
        bool may_be_none = i == 0 && part.shape == SJ_CAPSULE && part.size[0] >= 0.0f && part.size[0] < cShortest;
        if (!(has ? (part.size[i] >= cShortest && part.size[i] <= 100.0f) || may_be_none : part.size[i] == 0.0f))
            return false;
    }
    return true;
}

bool IsValid(const SjLimb &limb)
{
    if (limb.count != 1 && limb.count != 2)
        return false;
    for (uint i = 0; i < 2; ++i)
        for (const float (&ball)[4] : limb.balls[i])
            if (i < limb.count ? !(Within(ball, 100.0f) && ball[3] >= cShortest) : !(ball[0] == 0.0f && ball[1] == 0.0f && ball[2] == 0.0f && ball[3] == 0.0f))
                return false;
    return true;
}

bool IsValid(const SjJoint &joint, uint parts)
{
    if (joint.parent >= parts || joint.child >= parts || joint.parent == joint.child || joint.kind > SJ_LOOSE_HINGE)
        return false;
    for (uint side = 0; side < 2; ++side)
        if (!Within(joint.anchor[side], 100.0f) || !IsUnit(joint.axis[side]) || !IsUnit(joint.reference[side])
            || !(std::abs(Load(joint.axis[side]).Dot(Load(joint.reference[side]))) <= 1.0e-2f))
            return false;
    if (!Within(joint.limit, 3.1416f))
        return false;
    const float (&limit)[6] = joint.limit;
    switch (joint.kind)
    {
    case SJ_BALL:
        return limit[0] <= 0.0f && limit[1] >= 0.0f && limit[2] <= 0.0f && limit[3] >= 0.0f && limit[4] <= limit[5];
    case SJ_HINGE:
        return limit[0] <= limit[1] && limit[2] == 0.0f && limit[3] == 0.0f && limit[4] == 0.0f && limit[5] == 0.0f;
    default:
        return limit[0] <= limit[1] && limit[2] > 0.0f && limit[2] < 0.5f * JPH_PI && limit[3] <= limit[4] && limit[5] == 0.0f;
    }
}

bool IsThere(const SjFigure &figure, uint part) { return part < figure.part_count && figure.parts[part].shape != SJ_NONE; }
bool IsLimb(const SjFigure &figure, uint part) { return part < figure.part_count && figure.parts[part].shape == SJ_LIMB; }
bool HasJoint(const SjFigure &figure, uint joint) { return joint < figure.joint_count && figure.joints[joint].kind != SJ_NONE; }

// Whether some part is a limb and there's no list of them.
bool LacksLimbs(const SjFigure &figure)
{
    for (uint i = 0; figure.limbs == nullptr && i < figure.part_count && i < SJ_MAX_PARTS; ++i)
        if (IsLimb(figure, i))
            return true;
    return false;
}

// Whether a part's bit is set.
bool IsIn(const uint32 *parts, uint part) { return (parts[part / 32] >> part % 32 & 1) != 0; }

template <class T>
bool IsSame(const T &a, const T &b) { return std::memcmp(&a, &b, sizeof(T)) == 0; }

// `limbs` is how many places have room for one.
bool IsValid(const SjFigure &figure, uint limbs)
{
    if (figure.part_count < 1 || figure.part_count > SJ_MAX_PARTS || figure.joint_count > SJ_MAX_JOINTS)
        return false;
    for (uint i = 0; i < figure.part_count; ++i)
        if (IsThere(figure, i) && !(IsValid(figure.parts[i]) && (!IsLimb(figure, i) || (i < limbs && IsValid(figure.limbs[i])))))
            return false;
    for (uint i = 0; i < figure.joint_count; ++i)
    {
        const SjJoint &joint = figure.joints[i];
        if (HasJoint(figure, i)
            && !(IsValid(joint, figure.part_count) && IsThere(figure, joint.parent) && IsThere(figure, joint.child)))
            return false;
    }
    return figure.friction >= 0.0f && figure.friction <= 100.0f && figure.restitution >= 0.0f && figure.restitution <= 1.0f
        && figure.overlap >= 0.0f && figure.overlap <= 1.0f
        && figure.parting >= 0.0f && figure.parting <= 10.0f && figure.max_speed > 0.0f && figure.max_speed <= cMaxSpeed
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
        && step.velocity_passes <= 32 && step.position_passes <= 32 && step.reach >= 0.02f && step.reach <= 0.2f;
}

// One for each of the figure's places.
bool AllValid(const SjFigure &figure, const SjPartState *states)
{
    for (uint i = 0; i < figure.part_count; ++i)
        if (IsThere(figure, i) && !IsValid(states[i]))
            return false;
    return true;
}

// ---- The pieces of a figure

// Some pairs of parts.
class Pairs
{
public:
    explicit Pairs(uint parts) : mWords((parts + 31) / 32), mMasks(parts * mWords) { Clear(); }

    void Clear() { std::fill(mMasks.begin(), mMasks.end(), 0u); }
    bool Has(uint a, uint b) const { return (mMasks[a * mWords + b / 32] >> b % 32 & 1) != 0; }
    void Set(uint a, uint b)
    {
        mMasks[a * mWords + b / 32] |= 1u << b % 32;
        mMasks[b * mWords + a / 32] |= 1u << a % 32;
    }
    void Unset(uint a, uint b)
    {
        mMasks[a * mWords + b / 32] &= ~(1u << b % 32);
        mMasks[b * mWords + a / 32] &= ~(1u << a % 32);
    }
    // Takes out every pair with this part.
    void Forget(uint part)
    {
        for (uint other = 0; other * mWords < mMasks.size(); ++other)
            Unset(part, other);
    }
    void Add(const Pairs &others)
    {
        for (uint i = 0; i < mMasks.size(); ++i)
            mMasks[i] |= others.mMasks[i];
    }
    // Whether it has none but those in `others`.
    bool IsWithin(const Pairs &others) const
    {
        for (uint i = 0; i < mMasks.size(); ++i)
            if ((mMasks[i] & ~others.mMasks[i]) != 0)
                return false;
        return true;
    }

private:
    uint mWords;
    Row<uint32> mMasks; // a part's, a bit for each other
};

// Which parts don't meet now.
class Apart final : public GroupFilter, public Pairs
{
public:
    explicit Apart(uint parts) : Pairs(parts) { SetEmbedded(); }

    bool CanCollide(const CollisionGroup &a, const CollisionGroup &b) const override
    {
        // The ground's body has no filter, and no part either.
        return b.GetGroupFilter() == nullptr || !Has(a.GetSubGroupID(), b.GetSubGroupID());
    }
};

// Room for a limb's capsules, made in place as one shape. Jolt keeps what a compound is made of in lists, which take their
// room as this is made and never more.
class Limb
{
public:
    JPH_OVERRIDE_NEW_DELETE

    Limb()
    {
        mShape.SetEmbedded();
        Make({ 2, { { { 0.0f, 0.0f, 0.0f, 1.0f } }, { { 0.0f, 0.0f, 0.0f, 1.0f } } } });
    }
    ~Limb() { Clear(); }

    const Shape *Make(const SjLimb &from)
    {
        Clear();
        for (uint i = 0; i < from.count; ++i)
        {
            const float (&a)[4] = from.balls[i][0], (&b)[4] = from.balls[i][1];
            Vec3 low(a[0], a[1], a[2]), high(b[0], b[1], b[2]);
            float length = (high - low).Length();
            // One ball holds the other, or as good as.
            if (length < std::abs(a[3] - b[3]) + cShortest)
                mShape.AddShape(a[3] < b[3] ? high : low, Quat::sIdentity(), mCapsules[i].Make<SphereShape>(max(a[3], b[3])));
            else
                mShape.AddShape(0.5f * (low + high), Quat::sFromTo(Vec3::sAxisY(), (high - low) / length), Capsule(mCapsules[i], 0.5f * length, a[3], b[3]));
        }
        mFrom = from;
        return &mShape;
    }
    // What it was last made as.
    const SjLimb &From() const { return mFrom; }

private:
    void Clear()
    {
        for (uint i = mShape.GetNumSubShapes(); i-- > 0;)
            mShape.RemoveShape(i);
        for (Placed &capsule : mCapsules)
            capsule.Clear();
    }

    // Along +Y, from its lower ball to its upper.
    static const Shape *Capsule(Placed &place, float half, float low, float high)
    {
        if (low == high)
            return place.Make<CapsuleShape>(half, low);
        TaperedCapsuleShapeSettings settings(half, high, low);
        settings.SetEmbedded();
        ShapeSettings::ShapeResult made;
        return place.Make<TaperedCapsuleShape>(settings, made);
    }

    Placed mCapsules[2];
    MutableCompoundShape mShape; // goes first, as it holds on to them
    SjLimb mFrom = {};
};

struct Part
{
    JPH_OVERRIDE_NEW_DELETE

    Body *body = nullptr;
    Placed placed; // what it's made of, unless it's a limb
    const Shape *shape = nullptr; // none for an empty place
    SjPart from = {}; // what it was last made as
};

// One of Jolt's joints, put right by cJointCorrection a pass. Jolt has one share for a world's joints and contacts alike.
//
// Jolt's cone takes one bound for both ways about an axis, and a limb's two differ. So a ball gives it, before each use, the
// two that hold the side its swing is on. Sides that meet share the bound between them, so nothing jumps at a crossing.
class FirmJoint final : public TwoBodyConstraint
{
public:
    JPH_OVERRIDE_NEW_DELETE

    // Of the settings, which could be any joint's, only the passes and the priority are read.
    // It adds each pass it takes over its place to `passes`.
    FirmJoint(TwoBodyConstraint &joint, uint32 &passes) :
        TwoBodyConstraint(*joint.GetBody1(), *joint.GetBody2(), HingeConstraintSettings()), mJoint(joint), mPasses(passes) { SetEmbedded(); }

    EConstraintSubType GetSubType() const override { return mJoint.GetSubType(); }
    void NotifyShapeChanged(const BodyID &body, Vec3Arg by) override { mJoint.NotifyShapeChanged(body, by); }
    void ResetWarmStart() override { mJoint.ResetWarmStart(); }
    void SetupVelocityConstraint(float seconds) override
    {
        FaceSwing();
        mJoint.SetupVelocityConstraint(seconds);
    }
    void WarmStartVelocityConstraint(float ratio) override { mJoint.WarmStartVelocityConstraint(ratio); }
    bool SolveVelocityConstraint(float seconds) override { return mJoint.SolveVelocityConstraint(seconds); }
    bool SolvePositionConstraint(float seconds, float) override
    {
        ++mPasses;
        FaceSwing();
        return mJoint.SolvePositionConstraint(seconds, cJointCorrection);
    }
    void SaveState(StateRecorder &out) const override { mJoint.SaveState(out); }
    void RestoreState(StateRecorder &in) override { mJoint.RestoreState(in); }
    Ref<ConstraintSettings> GetConstraintSettings() const override { return mJoint.GetConstraintSettings(); }
    Mat44 GetConstraintToBody1Matrix() const override { return mJoint.GetConstraintToBody1Matrix(); }
    Mat44 GetConstraintToBody2Matrix() const override { return mJoint.GetConstraintToBody2Matrix(); }

    // The four bounds of `ball`, which is the joint itself, as an SjJoint has them.
    void SetSwing(SwingTwistConstraint &ball, const float *swing)
    {
        mBall = &ball;
        mSide = 4;
        // Jolt's X is the axis, its Z the reference and its Y the reference × the axis, so against the way the second two are.
        const float sides[] = {swing[3], swing[2], swing[0], swing[1]};
        for (uint i = 0; i < 4; ++i)
            mSwing[i] = Clamp(std::abs(sides[i]), cLeastSwing, JPH_PI);
    }

    // Whether its parts, as they now stand, have it well past its limit, by the way back that Jolt takes.
    bool IsPast()
    {
        if (GetSubType() == EConstraintSubType::Hinge)
        {
            const HingeConstraint &hinge = static_cast<const HingeConstraint &>(mJoint);
            float angle = hinge.GetCurrentAngle();
            if (angle >= hinge.GetLimitsMin() && angle <= hinge.GetLimitsMax())
                return false;
            return max(abs(Cos(0.5f * (angle - hinge.GetLimitsMin()))), abs(Cos(0.5f * (angle - hinge.GetLimitsMax())))) < cHalfPast;
        }
        FaceSwing();
        const SwingTwistConstraint &joint = static_cast<const SwingTwistConstraint &>(mJoint);
        float plane = joint.GetPlaneHalfConeAngle(), normal = joint.GetNormalHalfConeAngle();
        SwingTwistConstraintPart limit;
        limit.SetSwingType(mBall != nullptr ? ESwingType::Cone : ESwingType::Pyramid);
        limit.SetLimits(joint.GetTwistMinAngle(), joint.GetTwistMaxAngle(), -plane, plane, -normal, normal);
        Quat turn = joint.GetRotationInConstraintSpace(), swing, twist;
        turn.GetSwingTwist(swing, twist);
        uint clamped;
        limit.ClampSwingTwist(swing, twist, clamped);
        return clamped != 0 && abs(turn.Dot(swing * twist)) < cHalfPast;
    }

private:
    void FaceSwing()
    {
        if (mBall == nullptr)
            return;
        // The turn is a swing after a twist, so taking the twist back out leaves these signs of the swing's Y and Z.
        Quat turn = mBall->GetRotationInConstraintSpace();
        bool y = turn.GetW() * turn.GetY() > turn.GetX() * turn.GetZ();
        bool z = turn.GetW() * turn.GetZ() > -turn.GetX() * turn.GetY();
        uint side = (y ? 1 : 0) | (z ? 2 : 0);
        if (side == mSide)
            return;
        mSide = side;
        mBall->SetPlaneHalfConeAngle(mSwing[side & 1]);
        mBall->SetNormalHalfConeAngle(mSwing[2 + (side >> 1)]);
    }

    TwoBodyConstraint &mJoint;
    uint32 &mPasses;
    SwingTwistConstraint *mBall = nullptr; // it, if it's a ball
    float mSwing[4] = {}; // about its Y, least and most, then its Z
    uint mSide = 4; // none yet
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
        Unmake();
    }
    FirmJoint *Get() { return mFirm ? &*mFirm : nullptr; }

    void Make(const SjJoint &from, Body &parent, Body &child, uint place, uint32 &passes)
    {
        Clear();
        MakeInside(from, parent, child);
        mFirm.emplace(*mMade, passes);
        // Jolt solves joints by priority and then by their order in its list, and fills a gap there with the last.
        mFirm->SetConstraintPriority(place + 1);
        SetSwing(from);
        mFrom = from;
    }

    // Whether Remake can hold the same two parts to `from`.
    bool CanBe(const SjJoint &from) const { return from.parent == mFrom.parent && from.child == mFrom.child && from.kind == mFrom.kind; }
    // What it was last made as.
    const SjJoint &From() const { return mFrom; }

    // Makes the inside anew where the old one was. What the world holds stays, and so does its place among the others.
    void Remake(const SjJoint &from, Body &parent, Body &child)
    {
        Unmake();
        MakeInside(from, parent, child);
        SetSwing(from);
        mFrom = from;
    }

private:
    static Vec3 Across(Vec3Arg reference, Vec3Arg axis) { return (reference - axis * axis.Dot(reference)).Normalized(); }

    void Unmake()
    {
        if (mMade != nullptr)
            mMade->~TwoBodyConstraint();
        mMade = nullptr;
    }

    void SetSwing(const SjJoint &from)
    {
        if (from.kind == SJ_BALL)
            mFirm->SetSwing(*static_cast<SwingTwistConstraint *>(mMade), from.limit);
    }

    void MakeInside(const SjJoint &from, Body &parent, Body &child)
    {
        Vec3 axis1 = Load(from.axis[0]).Normalized(), axis2 = Load(from.axis[1]).Normalized();
        Vec3 across1 = Across(Load(from.reference[0]), axis1), across2 = Across(Load(from.reference[1]), axis2);
        // Jolt's hinge wants limits either side of 0, and they needn't be. So the parent's reference is turned to the
        // middle of them. A ball's twist has its own two, and its swing is about its reference as it stands.
        float least = from.limit[0], most = from.limit[1];
        float half = max(0.5f * (most - least), 1.0e-3f);
        if (from.kind != SJ_BALL)
            across1 = Quat::sRotation(axis1, 0.5f * (most + least)) * across1;
        if (from.kind == SJ_BALL)
        {
            SwingTwistConstraintSettings settings;
            settings.mSpace = EConstraintSpace::LocalToBodyCOM;
            settings.mPosition1 = RVec3(Load(from.anchor[0]));
            settings.mPosition2 = RVec3(Load(from.anchor[1]));
            settings.mTwistAxis1 = axis1;
            settings.mTwistAxis2 = axis2;
            settings.mPlaneAxis1 = across1;
            settings.mPlaneAxis2 = across2;
            settings.mTwistMinAngle = max(from.limit[4], -JPH_PI);
            settings.mTwistMaxAngle = min(from.limit[5], JPH_PI);
            mMade = ::new (static_cast<void *>(mStorage)) SwingTwistConstraint(parent, child, settings);
        }
        else if (from.kind == SJ_LOOSE_HINGE)
        {
            // Jolt takes a turn for a twist and then a swing, and its pyramid takes the swing for a turn about Y and then
            // one about Z. This joint is a turn about its child's length, a stray and then a bend. Backward, from the child
            // to the parent, that's the bend first: so the child is the first body, and the bend is the twist.
            // The child's own turn has its middle too, which its axis is turned back by.
            float turn = 0.5f * (from.limit[3] + from.limit[4]), half_turn = 0.5f * (from.limit[4] - from.limit[3]);
            SwingTwistConstraintSettings settings;
            settings.mSpace = EConstraintSpace::LocalToBodyCOM;
            settings.mSwingType = ESwingType::Pyramid;
            settings.mPosition1 = RVec3(Load(from.anchor[1]));
            settings.mPosition2 = RVec3(Load(from.anchor[0]));
            settings.mTwistAxis1 = Quat::sRotation(across2, -turn) * axis2;
            settings.mTwistAxis2 = axis1;
            settings.mPlaneAxis1 = across2;
            settings.mPlaneAxis2 = across1;
            settings.mPlaneHalfConeAngle = from.limit[2];
            settings.mNormalHalfConeAngle = min(half_turn, JPH_PI);
            settings.mTwistMinAngle = -min(half, JPH_PI);
            settings.mTwistMaxAngle = min(half, JPH_PI);
            mMade = ::new (static_cast<void *>(mStorage)) SwingTwistConstraint(child, parent, settings);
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
    }

    alignas(16) uint8 mStorage[max(sizeof(SwingTwistConstraint), sizeof(HingeConstraint))];
    static_assert(alignof(SwingTwistConstraint) <= 16 && alignof(HingeConstraint) <= 16);
    TwoBodyConstraint *mMade = nullptr;
    std::optional<FirmJoint> mFirm; // what the world holds
    SjJoint mFrom = {};
};

class Figure final : public WorldPart, public ContactListener
{
public:
    Figure(WorldView &world, const SjFigureRoom &room, const SjFigure &figure, const SjPartState *rest) :
        WorldPart(EKind::Figure),
        mSystem(world.System()),
        mApart(room.parts),
        mAtRest(room.parts),
        mListed(room.parts),
        mHeld(room.parts),
        mLimbs(room.limbs),
        mParts(room.parts),
        mJoints(room.joints),
        mPartPlaces(figure.part_count),
        mJointPlaces(figure.joint_count)
    {
        mStandIn.SetEmbedded();
        mGround.SetEmbedded();
        BodyInterface &bodies = mSystem.GetBodyInterfaceNoLock();

        BodyCreationSettings still(&mGround, RVec3::sZero(), Quat::sIdentity(), EMotionType::Static, cLayerStatic);
        mGroundBody = bodies.CreateBody(still);
        bodies.AddBody(mGroundBody->GetID(), EActivation::DontActivate);
        for (uint i = 0; i < mParts.size(); ++i)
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
        FillJoints();
        Build(figure);
        FindOverlaps(rest, nullptr);
        // Jolt's lists take their room as they're first used. All the bodies and joints have been in, and this uses the rest.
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

    uint PartPlaces() const { return mPartPlaces; }
    uint LimbPlaces() const { return mLimbs.size(); }
    bool IsThere(uint part) const { return part < mPartPlaces && mParts[part].shape != nullptr; }

    // Whether it has the same places filled as `figure`.
    bool IsFilledAs(const SjFigure &figure) const
    {
        if (figure.part_count != mPartPlaces || figure.joint_count != mJointPlaces)
            return false;
        for (uint i = 0; i < mPartPlaces; ++i)
            if (IsThere(i) != ::IsThere(figure, i))
                return false;
        for (uint i = 0; i < mJointPlaces; ++i)
            if ((mJoints[i].Get() != nullptr) != HasJoint(figure, i))
                return false;
        return true;
    }

    void Start(const SjFigure &figure, const SjPartState *states)
    {
        Build(figure);
        mApart.Clear();
        mListed.Clear();
        // The first step lets those meet who are clear of each other.
        if (mParting > 0.0f)
            for (uint a = 0; a < mPartPlaces; ++a)
                for (uint b = 0; b < a; ++b)
                    if (IsThere(a) && IsThere(b))
                        mApart.Set(a, b);
        Separate();
        BodyInterface &bodies = mSystem.GetBodyInterfaceNoLock();
        // Jolt meets pairs in the order of its tree, which it builds from the one before, and that says which contacts it
        // drops when there's no room for all. So the tree is emptied first, and filled in the parts' order.
        for (const Part &part : mParts)
            if (part.body->IsInBroadPhase())
                bodies.RemoveBody(part.body->GetID());
        mSystem.OptimizeBroadPhase();
        for (uint i = 0; i < mPartPlaces; ++i)
            if (IsThere(i))
                Put(i, states[i]);
        Nothing nothing(EStateRecorderState::Global | EStateRecorderState::Contacts);
        mSystem.RestoreState(nothing);
        // A tree built from where the parts now are, in room Jolt already has.
        mSystem.OptimizeBroadPhase();
    }

    // Whether a change to `figure` leaves every part that isn't new the same.
    bool CanBecome(const SjFigure &figure, const uint32 *is_new) const
    {
        for (uint i = 0; i < SJ_MAX_PARTS; ++i)
        {
            bool is_there = ::IsThere(figure, i);
            if (IsIn(is_new, i) ? !is_there : is_there && !(IsThere(i) && IsSame(figure.parts[i], mParts[i].from)))
                return false;
            if (IsLimb(figure, i) && !IsIn(is_new, i) && !IsSame(figure.limbs[i], mLimbs[i].From()))
                return false;
        }
        return figure.part_count <= mParts.size() && figure.joint_count <= mJoints.size();
    }

    void Change(const SjFigure &figure, const SjPartState *rest, const SjPartState *states, const uint32 *is_new)
    {
        for (uint i = mJoints.size(); i-- > 0;)
        {
            if (mJoints[i].Get() == nullptr)
                continue;
            const SjJoint &from = mJoints[i].From();
            if (!HasJoint(figure, i) || !IsSame(figure.joints[i], from) || IsIn(is_new, from.parent) || IsIn(is_new, from.child))
                ClearJoint(i);
        }
        BodyInterface &bodies = mSystem.GetBodyInterfaceNoLock();
        for (uint i = 0; i < mParts.size(); ++i)
        {
            if (::IsThere(figure, i) && !IsIn(is_new, i))
                continue;
            if (mParts[i].body->IsInBroadPhase())
                bodies.RemoveBody(mParts[i].body->GetID());
            mApart.Forget(i);
            mAtRest.Forget(i);
            mListed.Forget(i);
            BuildPart(figure, i);
        }
        mPartPlaces = figure.part_count;
        mJointPlaces = figure.joint_count;
        BuildRest(figure);
        for (uint i = 0; i < mPartPlaces; ++i)
            if (IsIn(is_new, i))
            {
                Put(i, states[i]);
                // Whoever had the number before may have touched the same things in the last step.
                bodies.InvalidateContactCache(mParts[i].body->GetID());
            }
        FindOverlaps(rest, is_new);
        Separate();
        mSystem.OptimizeBroadPhase();
    }

    // Returns whether everybody stays within reach.
    bool Shift(Vec3Arg by)
    {
        auto is_near = [&](const Part &part) {
            DVec3 to = part.body->GetPosition() + by;
            return part.shape == nullptr || max(max(std::abs(to.GetX()), std::abs(to.GetY())), std::abs(to.GetZ())) <= cMaxAway;
        };
        if (!std::all_of(mParts.begin(), mParts.end(), is_near))
            return false;
        BodyInterface &bodies = mSystem.GetBodyInterfaceNoLock();
        for (const Part &part : mParts)
            if (part.shape != nullptr)
                bodies.SetPositionAndRotation(part.body->GetID(), part.body->GetPosition() + by, part.body->GetRotation(), EActivation::DontActivate);
        return true;
    }

    // Returns whether it took it.
    bool SetLimb(uint i, const SjLimb &from)
    {
        if (!IsThere(i) || mParts[i].from.shape != SJ_LIMB)
            return false;
        mLimbs[i].Make(from);
        // As large as it is now, and with nothing kept of whoever it touched.
        mSystem.GetBodyInterfaceNoLock().NotifyShapeChanged(mParts[i].body->GetID(), Vec3::sZero(), false, EActivation::DontActivate);
        return true;
    }

    // Returns whether it took it.
    bool SetApart(const uint32 *apart)
    {
        for (uint a = 0; a < mPartPlaces; ++a)
            for (uint b = 0; b < SJ_MAX_PARTS; ++b)
                if (IsIn(apart + a * SJ_PART_WORDS, b) && (a == b || !IsThere(a) || !IsThere(b)))
                    return false;
        mListed.Clear();
        for (uint a = 0; a < mPartPlaces; ++a)
            for (uint b = 0; b < mPartPlaces; ++b)
                if (IsIn(apart + a * SJ_PART_WORDS, b))
                    mListed.Set(a, b);
        Separate();
        return true;
    }

    // Returns whether it took it.
    bool SetJoint(uint index, const SjJoint &from)
    {
        if (index >= mJointPlaces || mJoints[index].Get() == nullptr || !mJoints[index].CanBe(from))
            return false;
        mJoints[index].Remake(from, *mParts[from.parent].body, *mParts[from.child].body);
        return true;
    }

    // Forgets the contacts with a piece that isn't the one of its number before, and no other. Jolt knows a contact by that
    // number, and would begin the next step with the friction of whatever had it.
    void SetGround(const SjPiece *pieces, uint count)
    {
        if (mGround.IsMadeOf(pieces, count))
            return;
        bool is_other[SJ_MAX_PIECES];
        for (uint i = 0; i < SJ_MAX_PIECES; ++i)
            is_other[i] = i >= count || !mGround.Has(i, pieces[i]);
        mGround.Set(pieces, count);
        SapphireStateVisitor::sForget(mSystem, mGroundBody->GetID(), [&](const SubShapeID &part) { return is_other[Ground::sPlace(part)]; });
    }

    void Step(WorldView &world, const SjFigureStep &step, SjPartState *states, SjTell tell, void *context, SjFigureReport &out)
    {
        PhysicsSettings settings = mSystem.GetPhysicsSettings();
        settings.mNumVelocitySteps = step.velocity_passes;
        settings.mNumPositionSteps = step.position_passes;
        settings.mPenetrationSlop = mOverlap;
        // Jolt wouldn't look again at two that haven't moved, as what's about to be struck hasn't.
        if (step.reach > settings.mSpeculativeContactDistance)
            SapphireStateVisitor::sLookAgain(mSystem);
        settings.mSpeculativeContactDistance = step.reach;
        settings.mBaumgarte = cContactCorrection;
        mSystem.SetPhysicsSettings(settings);
        mSystem.SetGravity(Load(step.gravity));

        const SjLed *led = step.led, *last = led + step.led_count;
        for (uint i = 0; i < mPartPlaces; ++i)
        {
            if (!IsThere(i))
                continue;
            Body &body = *mParts[i].body;
            bool is_led = led != last && led->part == i;
            body.SetMotionType(is_led ? EMotionType::Kinematic : EMotionType::Dynamic);
            if (is_led)
            {
                body.MoveKinematic(RVec3(Load(led->place.position)), Turn(led->place.rotation), step.seconds);
                ++led;
            }
            else
            {
                body.SetLinearVelocityClamped(Load(states[i].linear));
                body.SetAngularVelocityClamped(Load(states[i].angular));
            }
        }
        LetMeet();
        // Jolt keeps a point in the spaces of the two bodies, as they stood before the step.
        Stood stood[SJ_MAX_PARTS];
        if (tell != nullptr)
            for (uint i = 0; i < mPartPlaces; ++i)
                stood[i] = { mParts[i].body->GetPosition(), mParts[i].body->GetRotation() };
        // Jolt gives everybody who hangs together, by joints and touches, the most passes that one of their joints asks for,
        // and no fewer than the step's.
        for (Joint &joint : mJoints)
            if (FirmJoint *firm = joint.Get())
                firm->SetNumPositionStepsOverride(firm->IsPast() ? cPastPasses : 0);
        std::memset(mTouching, 0, sizeof(mTouching));
        mContacts = 0;
        mJointPasses = 0;
        SjStepReport stepped;
        world.Step(step.seconds, stepped);
        // One with no room for a contact may have kept an old impulse of it.
        if (stepped.overflow == 0 && tell != nullptr)
            Tell(stood, tell, context);
        std::memcpy(out.touching, mTouching, sizeof(mTouching));
        out.contacts = mContacts;
        out.overflow = stepped.overflow;
        out.joint_passes = mJointPasses;
        out.waiting = mWaiting;
        out.temp_peak = stepped.temp_peak;
        out.temp_capacity = stepped.temp_capacity;

        for (uint i = 0; i < mPartPlaces; ++i)
        {
            if (!IsThere(i))
                continue;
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
            if (part.shape == nullptr)
            {
                out.Write(uint32(SJ_NONE));
                continue;
            }
            part.shape->SaveBinaryState(out);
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

    struct Stood
    {
        RVec3 position;
        Quat rotation;
    };

    void Tell(const Stood *stood, SjTell tell, void *context)
    {
        const BodyLockInterface &bodies = mSystem.GetBodyLockInterfaceNoLock();
        SapphireStateVisitor::sPairs(mSystem, [&](BodyID id_a, BodyID id_b, auto points) {
            const Body &a = *bodies.TryGetBody(id_a), &b = *bodies.TryGetBody(id_b);
            bool on_ground = &a == mGroundBody;
            uint number_a = a.GetCollisionGroup().GetSubGroupID(), number_b = b.GetCollisionGroup().GetSubGroupID();
            const Stood ground { RVec3::sZero(), Quat::sIdentity() };
            const Stood &stood_a = on_ground ? ground : stood[number_a], &stood_b = stood[number_b];
            // Bodies are made by number, the ground's first. So `a` is the lower, but for the ground.
            const Stood &own = on_ground ? stood_b : stood_a;
            Vec3 to_a(stood_a.position - own.position), to_b(stood_b.position - own.position);
            // In `f64`, in Jolt's own order: one thread solves, so that's always the same.
            DVec3 push = DVec3::sZero(), at = DVec3::sZero();
            double impulse = 0.0;
            points([&](Vec3Arg normal, Vec3Arg on_a, Vec3Arg on_b, float each) {
                push += DVec3(stood_b.rotation * normal) * double(each);
                at += DVec3(0.5f * (to_a + stood_a.rotation * on_a + to_b + stood_b.rotation * on_b)) * double(each);
                impulse += double(each);
            });
            // Jolt lists every surface within 2 cm.
            if (!(impulse > 0.0))
                return;
            SjPush out { on_ground ? number_b : number_a, on_ground ? SJ_NONE : number_b, {}, float(impulse), {} };
            Vec3(on_ground ? push : -push).StoreFloat3(reinterpret_cast<Float3 *>(out.push));
            Vec3(own.position + at / impulse).StoreFloat3(reinterpret_cast<Float3 *>(out.at));
            tell(context, &out);
        });
    }

    void Touch(const Body &a, const Body &b, const ContactManifold &manifold)
    {
        ++mContacts;
        uint part = (a.IsStatic() ? b : a).GetCollisionGroup().GetSubGroupID();
        // Jolt hands over surfaces up to 2 cm apart, for what the step may bring.
        if ((a.IsStatic() || b.IsStatic()) && manifold.mPenetrationDepth > -1.0e-3f)
            mTouching[part / 32] |= 1u << part % 32;
    }

    // Fills every place with some joint.
    void FillJoints()
    {
        if (mParts.size() < 2)
            return;
        SjJoint any {};
        any.child = 1;
        any.kind = SJ_HINGE;
        any.axis[0][0] = any.axis[1][0] = any.reference[0][1] = any.reference[1][1] = 1.0f;
        for (uint i = 0; i < mJoints.size(); ++i)
        {
            mJoints[i].Make(any, *mParts[0].body, *mParts[1].body, i, mJointPasses);
            mSystem.AddConstraint(mJoints[i].Get());
        }
    }

    void ClearJoint(uint i)
    {
        mSystem.RemoveConstraint(mJoints[i].Get());
        mJoints[i].Clear();
    }

    void ClearJoints()
    {
        for (uint i = mJoints.size(); i-- > 0;)
            if (mJoints[i].Get() != nullptr)
                ClearJoint(i);
    }

    // Gives every part its shape and mass, and makes the joints. Leaves the parts at rest.
    void Build(const SjFigure &figure)
    {
        ClearJoints();
        for (uint i = 0; i < mParts.size(); ++i)
            BuildPart(figure, i);
        BuildRest(figure);
    }

    // Gives a part its shape and mass, or nothing if its place is empty.
    void BuildPart(const SjFigure &figure, uint i)
    {
        Part &part = mParts[i];
        Body &body = *part.body;
        mSystem.GetBodyInterfaceNoLock().DeactivateBody(body.GetID());
        body.SetMotionType(EMotionType::Dynamic);
        body.SetShapeInternal(&mStandIn, false); // lets go of the shape about to go
        part.placed.Clear();
        part.shape = nullptr;
        if (!::IsThere(figure, i))
            return;
        const SjPart &from = part.from = figure.parts[i];
        part.shape = from.shape == SJ_LIMB ? mLimbs[i].Make(figure.limbs[i])
                : from.shape == SJ_BOX     ? part.placed.Make<BoxShape>(Load(from.size), Rounding(Load(from.size)))
                : from.shape == SJ_SPHERE  ? part.placed.Make<SphereShape>(from.size[0])
                : from.size[0] < cShortest ? part.placed.Make<SphereShape>(from.size[1])
                                           : part.placed.Make<CapsuleShape>(from.size[0], from.size[1]);
        body.SetShapeInternal(part.shape, false);
        MotionProperties &motion = *body.GetMotionProperties();
        motion.SetInverseMass(1.0f / from.mass);
        motion.SetInverseInertia(Vec3::sOne() / Load(from.inertia), Quat::sIdentity());
    }

    // What all parts share, and the joints that aren't there yet.
    void BuildRest(const SjFigure &figure)
    {
        for (const Part &part : mParts)
        {
            part.body->SetFriction(figure.friction);
            part.body->SetRestitution(figure.restitution);
            part.body->GetMotionProperties()->SetMaxLinearVelocity(figure.max_speed);
            part.body->GetMotionProperties()->SetMaxAngularVelocity(figure.max_spin);
        }
        mGroundBody->SetFriction(figure.friction);
        mGroundBody->SetRestitution(figure.restitution);
        mOverlap = figure.overlap;
        mParting = figure.parting;
        for (uint i = 0; i < figure.joint_count; ++i)
        {
            if (!HasJoint(figure, i) || mJoints[i].Get() != nullptr)
                continue;
            const SjJoint &from = figure.joints[i];
            mJoints[i].Make(from, *mParts[from.parent].body, *mParts[from.child].body, i, mJointPasses);
            mSystem.AddConstraint(mJoints[i].Get());
        }
    }

    // Puts a part in the world, awake.
    void Put(uint i, const SjPartState &state)
    {
        BodyInterface &bodies = mSystem.GetBodyInterfaceNoLock();
        BodyID id = mParts[i].body->GetID();
        bodies.SetPositionAndRotation(id, RVec3(Load(state.position)), Turn(state.rotation), EActivation::DontActivate);
        bodies.AddBody(id, EActivation::Activate);
    }

    using Hit = ClosestHitCollisionCollector<CollideShapeCollector>;

    // Where two parts are deepest in each other, if they are.
    Hit Overlap(uint a, uint b, Mat44Arg at_a, Mat44Arg at_b) const
    {
        CollideShapeSettings settings;
        Hit hit;
        CollisionDispatch::sCollideShapeVsShape(mParts[a].shape, mParts[b].shape, Vec3::sOne(), Vec3::sOne(),
            at_a, at_b, SubShapeIDCreator(), SubShapeIDCreator(), settings, hit);
        return hit;
    }

    // Finds which pairs overlap as they stand in `rest`: all, or those with one that's new.
    void FindOverlaps(const SjPartState *rest, const uint32 *is_new)
    {
        Mat44 at[SJ_MAX_PARTS];
        AABox bounds[SJ_MAX_PARTS];
        for (uint a = 0; a < mPartPlaces; ++a)
        {
            if (!IsThere(a))
                continue;
            at[a] = Mat44::sRotationTranslation(Turn(rest[a].rotation), Load(rest[a].position));
            bounds[a] = mParts[a].shape->GetWorldSpaceBounds(at[a], Vec3::sOne());
            for (uint b = 0; b < a; ++b)
                // Of several people nearly every pair lies apart, which their bounds say for next to nothing.
                if (IsThere(b) && (is_new == nullptr || IsIn(is_new, a) || IsIn(is_new, b)) && bounds[a].Overlaps(bounds[b])
                    && Overlap(a, b, at[a], at[b]).HadHit())
                    mAtRest.Set(a, b);
        }
    }

    // Keeps apart whoever is held so now. Who no longer is stays so until LetMeet.
    void Separate()
    {
        mHeld.Clear();
        mHeld.Add(mAtRest);
        mHeld.Add(mListed);
        for (Joint &joint : mJoints)
            if (joint.Get() != nullptr)
                mHeld.Set(joint.From().parent, joint.From().child);
        mApart.Add(mHeld);
        mIsWaiting = !mApart.IsWithin(mHeld);
    }

    // Lets those meet whom nothing holds apart any more, once they're clear of each other. At once they'd be thrown apart.
    // Until then they're moved apart at mParting, so that nobody stays in anybody.
    void LetMeet()
    {
        mWaiting = 0;
        if (!mIsWaiting)
            return;
        for (uint a = 0; a < mPartPlaces; ++a)
            for (uint b = 0; b < a; ++b)
            {
                if (!mApart.Has(a, b) || mHeld.Has(a, b))
                    continue;
                Body &body_a = *mParts[a].body, &body_b = *mParts[b].body;
                Mat44 at_a = Mat44::sRotationTranslation(body_a.GetRotation(), Vec3(body_a.GetPosition() - body_b.GetPosition()));
                Hit hit = Overlap(a, b, at_a, Mat44::sRotation(body_b.GetRotation()));
                if (!hit.HadHit() || hit.mHit.mPenetrationDepth <= mOverlap)
                {
                    mApart.Unset(a, b);
                    continue;
                }
                ++mWaiting;
                if (mParting > 0.0f)
                    MoveApart(body_a, body_b, hit.mHit.mPenetrationAxis.NormalizedOr(Vec3::sZero()));
            }
        mIsWaiting = !mApart.IsWithin(mHeld);
    }

    // Has two move apart at mParting or faster, by their middles: `b` goes `way`, a unit vector. Where they're deepest is any
    // of a face's corners, and a push there would turn them. So neither gets a spin of its own, though the two together may turn:
    // `way` needn't be along the line between their middles.
    void MoveApart(Body &a, Body &b, Vec3Arg way) const
    {
        auto give = [](const Body &body) { return body.IsDynamic() ? body.GetMotionProperties()->GetInverseMass() : 0.0f; };
        float slow = mParting - way.Dot(b.GetLinearVelocity() - a.GetLinearVelocity()), gives = give(a) + give(b);
        if (slow <= 0.0f || gives <= 0.0f)
            return;
        if (a.IsDynamic())
            a.SetLinearVelocityClamped(a.GetLinearVelocity() - slow * give(a) / gives * way);
        if (b.IsDynamic())
            b.SetLinearVelocityClamped(b.GetLinearVelocity() + slow * give(b) / gives * way);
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
    // Why they don't meet: they overlap at rest, the caller listed them, or those two and a joint.
    Pairs mAtRest;
    Pairs mListed;
    Pairs mHeld;
    bool mIsWaiting = false; // whether some are apart that nothing holds so
    SphereShape mStandIn { 1.0f };
    Ground mGround;
    Body *mGroundBody = nullptr;
    Row<Limb> mLimbs; // by the parts' places, the first ones
    Row<Part> mParts;
    Row<Joint> mJoints;
    // How many of each the figure has now, filled or empty.
    uint mPartPlaces;
    uint mJointPlaces;
    float mOverlap = 0.0f;
    float mParting = 0.0f;
    uint32 mTouching[SJ_PART_WORDS] = {};
    uint32 mContacts = 0;
    uint32 mJointPasses = 0;
    uint32 mWaiting = 0;
};

// Runs `visit` on a world's figure.
template <class Visit>
SjStatus WithFigure(uint64_t world, Visit visit)
{
    return WithWorld(world, [&visit](WorldView &view) -> SjStatus {
        WorldPart *part = view.Part();
        if (part == nullptr || part->GetKind() != WorldPart::EKind::Figure)
            return SJ_NO_FIGURE;
        return visit(view, *static_cast<Figure *>(part));
    });
}

} // namespace

extern "C" {

SjStatus sj_figure_create(uint64_t world, const SjFigureRoom *room, const SjFigure *figure, const SjPartState *rest) noexcept
{
    if (room == nullptr || figure == nullptr || figure->parts == nullptr || (figure->joints == nullptr && figure->joint_count != 0) || rest == nullptr || LacksLimbs(*figure))
        return SJ_NULL_POINTER;
    if (room->parts > SJ_MAX_PARTS || room->joints > SJ_MAX_JOINTS || room->limbs > room->parts || figure->part_count > room->parts
        || figure->joint_count > room->joints || !IsValid(*figure, room->limbs) || !AllValid(*figure, rest))
        return SJ_INVALID_VALUE;
    return WithWorld(world, [&](WorldView &view) -> SjStatus {
        const PhysicsSystem &system = view.System();
        if (view.Part() != nullptr || system.GetNumBodies() != 0 || room->parts + 1 > system.GetMaxBodies())
            return SJ_WORLD_FULL;
        view.SetPart(new Figure(view, *room, *figure, rest));
        return SJ_OK;
    });
}

SjStatus sj_figure_start(uint64_t world, const SjFigure *figure, const SjPartState *states) noexcept
{
    if (figure == nullptr || figure->parts == nullptr || (figure->joints == nullptr && figure->joint_count != 0) || states == nullptr || LacksLimbs(*figure))
        return SJ_NULL_POINTER;
    return WithFigure(world, [&](WorldView &, Figure &in) -> SjStatus {
        if (!IsValid(*figure, in.LimbPlaces()) || !AllValid(*figure, states) || !in.IsFilledAs(*figure))
            return SJ_INVALID_VALUE;
        in.Start(*figure, states);
        return SJ_OK;
    });
}

SjStatus sj_figure_change(uint64_t world, const SjFigure *figure, const SjPartState *rest, const SjPartState *states, const uint32_t is_new[SJ_PART_WORDS]) noexcept
{
    if (figure == nullptr || figure->parts == nullptr || (figure->joints == nullptr && figure->joint_count != 0) || rest == nullptr || states == nullptr || is_new == nullptr || LacksLimbs(*figure))
        return SJ_NULL_POINTER;
    for (uint i = 0; i < figure->part_count; ++i)
        if (IsIn(is_new, i) && !IsValid(states[i]))
            return SJ_INVALID_VALUE;
    return WithFigure(world, [&](WorldView &, Figure &in) -> SjStatus {
        if (!IsValid(*figure, in.LimbPlaces()) || !AllValid(*figure, rest) || !in.CanBecome(*figure, is_new))
            return SJ_INVALID_VALUE;
        in.Change(*figure, rest, states, is_new);
        return SJ_OK;
    });
}

SjStatus sj_figure_limb(uint64_t world, uint32_t part, const SjLimb *limb) noexcept
{
    if (limb == nullptr)
        return SJ_NULL_POINTER;
    if (!IsValid(*limb))
        return SJ_INVALID_VALUE;
    return WithFigure(world, [&](WorldView &, Figure &in) -> SjStatus { return in.SetLimb(part, *limb) ? SJ_OK : SJ_INVALID_VALUE; });
}

SjStatus sj_figure_shift(uint64_t world, const float by[3]) noexcept
{
    if (by == nullptr)
        return SJ_NULL_POINTER;
    const float way[3] = { by[0], by[1], by[2] };
    if (!Within(way, 2.0f * cMaxAway))
        return SJ_INVALID_VALUE;
    return WithFigure(world, [&](WorldView &, Figure &in) -> SjStatus { return in.Shift(Load(way)) ? SJ_OK : SJ_INVALID_VALUE; });
}

SjStatus sj_figure_apart(uint64_t world, const uint32_t *apart) noexcept
{
    if (apart == nullptr)
        return SJ_NULL_POINTER;
    return WithFigure(world, [&](WorldView &, Figure &in) -> SjStatus { return in.SetApart(apart) ? SJ_OK : SJ_INVALID_VALUE; });
}

SjStatus sj_figure_joint(uint64_t world, uint32_t index, const SjJoint *joint) noexcept
{
    if (joint == nullptr)
        return SJ_NULL_POINTER;
    return WithFigure(world, [&](WorldView &, Figure &in) -> SjStatus {
        return IsValid(*joint, in.PartPlaces()) && in.SetJoint(index, *joint) ? SJ_OK : SJ_INVALID_VALUE;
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

SjStatus sj_figure_step(uint64_t world, const SjFigureStep *step, SjPartState *states, SjTell tell, void *context, SjFigureReport *out) noexcept
{
    if (step == nullptr || (step->led == nullptr && step->led_count != 0) || states == nullptr || out == nullptr)
        return SJ_NULL_POINTER;
    if (!IsValid(*step))
        return SJ_INVALID_VALUE;
    return WithFigure(world, [&](WorldView &view, Figure &in) -> SjStatus {
        uint next = 0;
        for (uint i = 0; i < in.PartPlaces(); ++i)
        {
            if (next < step->led_count && step->led[next].part == i)
            {
                // Its state isn't read.
                const SjPlace &place = step->led[next++].place;
                if (!in.IsThere(i) || !Within(place.position, cMaxAway) || !IsTurn(place.rotation))
                    return SJ_INVALID_VALUE;
            }
            else if (in.IsThere(i) && !(Within(states[i].linear, cFastest) && Within(states[i].angular, cFastest)))
                return SJ_INVALID_VALUE;
        }
        if (next != step->led_count) // twice, out of order or past the last
            return SJ_INVALID_VALUE;
        in.Step(view, *step, states, tell, context, *out);
        return out->overflow == 0 ? SJ_OK : SJ_STEP_OVERFLOW;
    });
}

} // extern "C"
