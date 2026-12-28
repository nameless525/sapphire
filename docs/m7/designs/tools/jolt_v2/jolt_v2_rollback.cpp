// Sapphire Engine M7 — PhysicsCore v2 Real Upstream Jolt 5.7.0 C++17 Suite
// Workload J6:
//   (A) GroupPhysicsWorld (6x19 colliding ragdolls with I_min >= 0.500001*I_max and a Jolt
//       SoftBody foam mattress): measured TempAllocator peak <= 512 KiB (524,288 B), plus the
//       D7 4.4 soft-prop XPBD check of jolt_v2_pure.h.
//   (B) Rollback with SapphirePhysicsDeltaRecorder (jolt_v2_recorder.h): a restore image at the newest point, and
//       reverse deltas of DeltaSnapshotV2 format 3 and gameplay undo logs in DeltaRingV4. The world holds a ragdoll
//       chain, a vehicle, turned characters on a ramp and a body that falls asleep during the replay. Equality is byte
//       equality of Jolt's full SaveState, of every CharacterVirtual::SaveState and of the gameplay words at K, K+1
//       and K+60, for M in {1, 4, 8} ticks. Every character record is also compared, field by field, with what the
//       controller itself reports, and with a second controller restored from the record.
//   (C) Ten scenes as a networked session with inputs five ticks late, each against the run without prediction, and
//       the controls that a session must see. run_points.py has the long version.
// The baseline is a preallocated full SaveState of the same world.

#include "jolt_v2_common.h"
#include "jolt_v2_session.h"

#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Body/BodyInterface.h>
#include <Jolt/Physics/Body/BodyLock.h>
#include <Jolt/Physics/Character/CharacterVirtual.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/CapsuleShape.h>
#include <Jolt/Physics/Collision/Shape/MeshShape.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <Jolt/Physics/Constraints/SwingTwistConstraint.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/SoftBody/SoftBodyCreationSettings.h>
#include <Jolt/Physics/SoftBody/SoftBodySharedSettings.h>
#include <Jolt/Physics/StateRecorder.h>
#include <Jolt/Physics/StateRecorderImpl.h>
#include <Jolt/Physics/Vehicle/VehicleCollisionTester.h>
#include <Jolt/Physics/Vehicle/VehicleConstraint.h>
#include <Jolt/Physics/Vehicle/WheeledVehicleController.h>

#include <array>
#include <memory>

using namespace JPH;
using namespace sapphire::jolt_v2;

namespace {

LeafShape leaf_shape_of(const Shape &shape) {
    switch (shape.GetSubType()) {
    case EShapeSubType::Sphere: return LeafShape::Sphere;
    case EShapeSubType::Capsule: return LeafShape::Capsule;
    case EShapeSubType::TaperedCapsule: return LeafShape::TaperedCapsule;
    default: return LeafShape::OtherConvex;
    }
}

// Admission of the group impulse tap. The 95 limb contacts of the group are admitted; 17 props with
// box-on-box contacts more need 258 records and are refused before a prop enters the world.
bool check_group_tap_admission(PhysicsSystem &world, const std::vector<BodyID> &limbs, uint32_t &points) {
    const BodyLockInterfaceNoLock &bli = world.GetBodyLockInterfaceNoLock();
    std::vector<ExplicitContact> contacts;
    for (uint32_t k = 0; k < 95; ++k) { // the same link of the next ragdoll, 19 bodies further on
        const Body *a = bli.TryGetBody(limbs[k]), *b = bli.TryGetBody(limbs[k + 19]);
        if (!a || !b) return false;
        contacts.push_back(ExplicitContact{k, k + 19, leaf_shape_of(*a->GetShape()), leaf_shape_of(*b->GetShape())});
    }
    auto arrangement = std::make_unique<GroupArrangement>();
    GroupTapCapacity why{};
    if (!arrangement->admit(contacts.data(), contacts.size(), why)) return false;
    points = arrangement->points;

    Ref<BoxShape> prop = new BoxShape(Vec3::sReplicate(0.1f));
    BodyInterface &bi = world.GetBodyInterfaceNoLock();
    const auto place_props = [&](uint32_t count) {
        std::vector<ExplicitContact> proposed = contacts;
        for (uint32_t k = 0; k < count; ++k) proposed.push_back(ExplicitContact{200 + 2 * k, 201 + 2 * k, leaf_shape_of(*prop), leaf_shape_of(*prop)});
        if (!arrangement->admit(proposed.data(), proposed.size(), why)) return false;
        for (uint32_t k = 0; k < 2 * count; ++k) {
            bi.CreateAndAddBody(BodyCreationSettings(prop, RVec3(3.0 + 0.3 * k, 0.1, 3.0), Quat::sIdentity(), EMotionType::Dynamic, J6Layers::MOVING),
                                EActivation::Activate);
        }
        return true;
    };
    StateRecorderImpl before, after;
    world.SaveState(before, EStateRecorderState::All);
    const uint32_t bodies = world.GetNumBodies();
    const bool refused = !place_props(17) && why.needed == 258 && why.limit == 256;
    world.SaveState(after, EStateRecorderState::All);
    return refused && points == 190 && arrangement->points == 190 && arrangement->count == 95 && world.GetNumBodies() == bodies && before.GetData() == after.GetData();
}

// Part A: GroupPhysicsWorld with 6x19 colliding ragdolls and a Jolt SoftBody mattress. Returns the
// measured TempAllocator peak of 40 steady ticks.
uint64_t measure_group_physics_world_scratch(uint64_t &io_steady_allocs, uint64_t &io_arena_hits, bool &tap_ok, uint32_t &tap_points) {
    J6LayerTable layers;
    PhysicsSystem group_world;
    group_world.Init(512, 0, 512, 512, layers, layers, layers);
    PhysicsSettings gs = group_world.GetPhysicsSettings();
    gs.mUseLargeIslandSplitter = true;
    gs.mMaxInFlightBodyPairs = 512;
    group_world.SetPhysicsSettings(gs);

    BodyInterface &bi = group_world.GetBodyInterfaceNoLock();
    // Containment floor + low walls to keep the 6 interlocked ragdolls colliding in a real pile
    bi.CreateAndAddBody(BodyCreationSettings(new BoxShape(Vec3(10.0f, 1.0f, 10.0f)),
                                             RVec3(0.0, -1.0, 0.0), Quat::sIdentity(),
                                             EMotionType::Static, J6Layers::STATIC),
                        EActivation::DontActivate);

    // Jolt SoftBody foam mattress (6x6 grid)
    Ref<SoftBodySharedSettings> sb_settings = new SoftBodySharedSettings();
    constexpr int kGrid = 6;
    for (int z = 0; z < kGrid; ++z) {
        for (int x = 0; x < kGrid; ++x) {
            SoftBodySharedSettings::Vertex v;
            v.mPosition = Float3((x - 2.5f) * 0.45f, 0.12f, (z - 2.5f) * 0.45f);
            bool corner = (x == 0 || x == kGrid - 1) && (z == 0 || z == kGrid - 1);
            v.mInvMass = corner ? 0.0f : 1.0f;
            sb_settings->mVertices.push_back(v);
        }
    }
    for (int z = 0; z < kGrid; ++z) {
        for (int x = 0; x < kGrid; ++x) {
            uint32 idx = static_cast<uint32>(z * kGrid + x);
            if (x + 1 < kGrid) sb_settings->mEdgeConstraints.push_back(SoftBodySharedSettings::Edge(idx, idx + 1, 1e-4f));
            if (z + 1 < kGrid) sb_settings->mEdgeConstraints.push_back(SoftBodySharedSettings::Edge(idx, idx + kGrid, 1e-4f));
        }
    }
    sb_settings->CalculateEdgeLengths();
    sb_settings->Optimize();
    SoftBodyCreationSettings sbcs(sb_settings, RVec3(0.0, 0.15, 0.0), Quat::sIdentity(), J6Layers::MOVING);
    sbcs.mNumIterations = 4;
    sbcs.mFriction = 0.55f;
    bi.CreateAndAddSoftBody(sbcs, EActivation::Activate);

    // 6 x 19-link conditioned active ragdolls placed tightly in a 3x2 colliding pile (0.40 m spacing)
    // on top of the mattress, so the ragdolls touch each other and press into it
    Ref<CapsuleShape> limb = new CapsuleShape(0.18f, 0.08f);
    std::vector<BodyID> limbs;
    for (int r = 0; r < 6; ++r) {
        double rx = ((r % 3) - 1) * 0.40;
        double rz = ((r / 3) - 0.5) * 0.40;
        BodyID prev_id;
        for (int link = 0; link < 19; ++link) {
            double ly = 0.55 + link * 0.14;
            BodyCreationSettings bcs(limb, RVec3(rx, ly, rz + (link & 1) * 0.05),
                                     Quat::sIdentity(), EMotionType::Dynamic, J6Layers::MOVING);
            MassProperties mp = limb->GetMassProperties();
            mp.ScaleToMass(3.5f);
            float ix = mp.mInertia(0, 0);
            float iy = mp.mInertia(1, 1);
            float iz = mp.mInertia(2, 2);
            float imax = std::max({ix, iy, iz});
            float ifloor = static_cast<float>(kRagdollInertiaFloor) * imax;
            mp.mInertia(0, 0) = std::max(ix, ifloor);
            mp.mInertia(1, 1) = std::max(iy, ifloor);
            mp.mInertia(2, 2) = std::max(iz, ifloor);
            bcs.mOverrideMassProperties = EOverrideMassProperties::MassAndInertiaProvided;
            bcs.mMassPropertiesOverride = mp;

            BodyID id = bi.CreateAndAddBody(bcs, EActivation::Activate);
            if (link > 0) {
                Ref<SwingTwistConstraintSettings> st = new SwingTwistConstraintSettings();
                st->mPosition1 = st->mPosition2 = RVec3(rx, ly - 0.07, rz);
                st->mTwistAxis1 = st->mTwistAxis2 = Vec3::sAxisY();
                st->mPlaneAxis1 = st->mPlaneAxis2 = Vec3::sAxisX();
                st->mNormalHalfConeAngle = DegreesToRadians(35.0f);
                st->mPlaneHalfConeAngle = DegreesToRadians(35.0f);
                st->mTwistMinAngle = DegreesToRadians(-25.0f);
                st->mTwistMaxAngle = DegreesToRadians(25.0f);
                TwoBodyConstraint *con = bi.CreateConstraint(st, prev_id, id);
                group_world.AddConstraint(con);
            }
            limbs.push_back(id);
            prev_id = id;
        }
    }

    group_world.OptimizeBroadPhase();
    tap_ok = check_group_tap_admission(group_world, limbs, tap_points);
    PeakTempAllocator temp(1024 * 1024);
    JobSystemSingleThreaded jobs(cMaxPhysicsJobs);
    jobs.CreateJob("warm", Color::sRed, [] {});

    // Warm 4 ticks, then measure 40 steady ticks (2 collision steps/tick)
    for (int t = 0; t < 4; ++t) {
        group_world.Update(1.0f / 60.0f, 2, &temp, &jobs);
    }
    temp.ResetPeak();
    {
        ArmedAllocGuard armed(io_steady_allocs, io_arena_hits);
        for (int t = 0; t < 40; ++t) {
            EPhysicsUpdateError err = group_world.Update(1.0f / 60.0f, 2, &temp, &jobs);
            if (err != EPhysicsUpdateError::None) std::abort();
        }
    }
    return temp.peak;
}

// Rejects one body, and lets another block the character but not push it.
struct RollbackCharacterListener final : CharacterContactListener {
    BodyID rejected, no_push;
    bool OnContactValidate(const CharacterVirtual *, const CharacterContact &c) override { return c.mBodyB != rejected; }
    void set(const CharacterContact &c, CharacterContactSettings &s) const {
        if (c.mBodyB == no_push) s.mCanPushCharacter = false;
    }
    void OnContactAdded(const CharacterVirtual *, const CharacterContact &c, CharacterContactSettings &s) override { set(c, s); }
    void OnContactPersisted(const CharacterVirtual *, const CharacterContact &c, CharacterContactSettings &s) override { set(c, s); }
};

struct RollbackWorld final : RuledWorld {
    static constexpr uint32_t kBodies = 640;
    RollbackCharacterListener char_listener; // outlives the characters
    CharacterVsCharacterCollisionSimple peers;
    PeakTempAllocator temp{4 * 1024 * 1024};
    JobSystemSingleThreaded jobs{cMaxPhysicsJobs};
    std::vector<BodyID> all_ids;
    std::vector<BodyID> dyn_ids;
    std::vector<Ref<CharacterVirtual>> chars;
    BodyID platform; // moves and turns under a character
    // Characters from this index on fill the parts of a record that the four on the ramp leave at rest.
    size_t first_special = ~static_cast<size_t>(0);
    Ref<VehicleConstraint> vehicle;
    BodyID sleeper;       // activated at tick 50, at rest: it falls asleep inside the replayed window
    // Falls asleep in the first speculative tick. It is active before that step only, so no other tick
    // records it, and a dirty set of the bodies active after the step would lose it.
    BodyID early_sleeper;
    static constexpr uint32_t kEarlyWake = 31;

    ~RollbackWorld() override {
        if (vehicle != nullptr) sys.RemoveStepListener(vehicle);
    }

    RollbackWorld() : RuledWorld(kBodies, 64) {
        sys.Init(kBodies, 0, 4096, 4096, layers, layers, layers);
        PhysicsSettings ps = sys.GetPhysicsSettings();
        ps.mAllowSleeping = true;
        ps.mUseLargeIslandSplitter = true;
        sys.SetPhysicsSettings(ps);

        BodyInterface &bi = sys.GetBodyInterfaceNoLock();
        all_ids.push_back(bi.CreateAndAddBody(
            BodyCreationSettings(new BoxShape(Vec3(120.0f, 1.0f, 120.0f)),
                                 RVec3(0.0, -1.0, 0.0), Quat::sIdentity(),
                                 EMotionType::Static, J6Layers::STATIC),
            EActivation::DontActivate));

        Ref<BoxShape> pillar = new BoxShape(Vec3(0.6f, 2.0f, 0.6f));
        for (int i = 0; i < 31; ++i) {
            double px = -40.0 + (i % 8) * 11.0;
            double pz = -20.0 + (i / 8) * 14.0;
            all_ids.push_back(bi.CreateAndAddBody(
                BodyCreationSettings(pillar, RVec3(px, 2.0, pz), Quat::sIdentity(),
                                     EMotionType::Static, J6Layers::STATIC),
                EActivation::DontActivate));
        }

        Ref<BoxShape> box = new BoxShape(Vec3(0.4f, 0.4f, 0.4f));
        dyn_ids.reserve(480);
        for (int i = 0; i < 480; ++i) {
            bool active_zone = (i >= 456);
            double px, py, pz;
            if (!active_zone) {
                int gx = i % 24;
                int gz = i / 24;
                px = -35.0 + gx * 3.0;
                pz = -35.0 + gz * 3.0;
                py = 0.4;
            } else {
                int j = i - 456;
                int gx = j % 6;
                int gz = (j / 6) % 4;
                px = 2.0 + gx * 0.96;
                pz = 2.0 + gz * 0.96;
                py = 0.55 + (j % 2) * 0.92;
            }
            BodyCreationSettings bcs(box, RVec3(px, py, pz), Quat::sIdentity(), EMotionType::Dynamic, J6Layers::MOVING);
            BodyID id = bi.CreateAndAddBody(bcs, active_zone ? EActivation::Activate : EActivation::DontActivate);
            dyn_ids.push_back(id);
            all_ids.push_back(id);
        }
        sleeper = dyn_ids[0];
        early_sleeper = dyn_ids[430]; // no speculation wakes it

        // A chain of 8 limbs: its swing-twist constraints keep warm-start impulses between ticks.
        Ref<CapsuleShape> limb = new CapsuleShape(0.18f, 0.08f);
        BodyID prev_limb;
        for (int link = 0; link < 8; ++link) {
            const RVec3 at(-12.0, 0.6 + link * 0.4, -8.0 + (link & 1) * 0.05);
            BodyID id = bi.CreateAndAddBody(BodyCreationSettings(limb, at, Quat::sIdentity(), EMotionType::Dynamic, J6Layers::MOVING), EActivation::Activate);
            dyn_ids.push_back(id);
            all_ids.push_back(id);
            if (link > 0) {
                Ref<SwingTwistConstraintSettings> st = new SwingTwistConstraintSettings();
                st->mPosition1 = st->mPosition2 = at - RVec3(0.0, 0.2, 0.0);
                st->mTwistAxis1 = st->mTwistAxis2 = Vec3::sAxisY();
                st->mPlaneAxis1 = st->mPlaneAxis2 = Vec3::sAxisX();
                st->mNormalHalfConeAngle = st->mPlaneHalfConeAngle = DegreesToRadians(35.0f);
                st->mTwistMinAngle = DegreesToRadians(-25.0f);
                st->mTwistMaxAngle = DegreesToRadians(25.0f);
                sys.AddConstraint(bi.CreateConstraint(st, prev_limb, id));
            }
            prev_limb = id;
        }

        // A four-wheel vehicle: wheel speeds, suspension impulses and the drivetrain are constraint state.
        BodyCreationSettings car(new BoxShape(Vec3(0.9f, 0.3f, 2.0f)), RVec3(20.0, 1.2, -10.0), Quat::sIdentity(), EMotionType::Dynamic, J6Layers::MOVING);
        car.mOverrideMassProperties = EOverrideMassProperties::CalculateInertia;
        car.mMassPropertiesOverride.mMass = 1500.0f;
        Body *car_body = bi.CreateBody(car);
        if (!car_body) std::abort();
        bi.AddBody(car_body->GetID(), EActivation::Activate);
        dyn_ids.push_back(car_body->GetID());
        all_ids.push_back(car_body->GetID());
        VehicleConstraintSettings vs;
        for (int w = 0; w < 4; ++w) {
            WheelSettingsWV *ws = new WheelSettingsWV;
            ws->mPosition = Vec3((w & 1) ? -0.8f : 0.8f, -0.2f, (w & 2) ? -1.3f : 1.3f);
            ws->mRadius = 0.35f;
            ws->mWidth = 0.24f;
            ws->mMaxSteerAngle = (w & 2) ? 0.0f : DegreesToRadians(30.0f);
            vs.mWheels.push_back(ws);
        }
        WheeledVehicleControllerSettings *drive = new WheeledVehicleControllerSettings;
        drive->mDifferentials.resize(1);
        drive->mDifferentials[0].mLeftWheel = 0;
        drive->mDifferentials[0].mRightWheel = 1;
        vs.mController = drive;
        vehicle = new VehicleConstraint(*car_body, vs);
        clear_new_wheels(*vehicle);
        vehicle->SetVehicleCollisionTester(new VehicleCollisionTesterRay(J6Layers::MOVING));
        sys.AddConstraint(vehicle);
        sys.AddStepListener(vehicle);

        // A ramp for the characters
        all_ids.push_back(bi.CreateAndAddBody(
            BodyCreationSettings(new BoxShape(Vec3(12.0f, 0.5f, 6.0f)), RVec3(0.0, 0.5, 14.0),
                                 Quat::sRotation(Vec3::sAxisX(), DegreesToRadians(-14.0f)), EMotionType::Static, J6Layers::STATIC),
            EActivation::DontActivate));
        sys.OptimizeBroadPhase();
        jobs.CreateJob("warm", Color::sRed, [] {});

        Ref<CapsuleShape> cap = new CapsuleShape(0.6f, 0.35f);
        SpanCharacterSettings cvs;
        cvs.mShape = cap;
        chars.resize(4);
        for (int c = 0; c < 4; ++c) {
            chars[c] = new CharacterVirtual(&cvs, RVec3(-5.0 + c * 3.0, 2.3, 13.0),
                                            Quat::sRotation(Vec3::sAxisY(), 0.7f + 0.9f * static_cast<float>(c)),
                                            static_cast<uint64>(c + 1), &sys);
        }
        add_special_characters();
        for (BodyID id : all_ids) ids[id.GetIndex()] = id;
        begin_rules();
        view.characters = {chars.data(), chars.size()};
    }

    // Six characters far from everything else, each with something that the four on the ramp never meet:
    // a moving platform, a sensor, a peer below (two characters), more hits than it may keep, and a
    // wall that cannot push beside a body that the listener rejects.
    void add_special_characters() {
        BodyInterface &bi = sys.GetBodyInterfaceNoLock();
        constexpr double kZ = 60.0;
        const auto add_body = [&](const Shape *shape, RVec3Arg at, EMotionType motion, bool sensor = false) {
            BodyCreationSettings bcs(shape, at, Quat::sIdentity(), motion, motion == EMotionType::Static ? J6Layers::STATIC : J6Layers::MOVING);
            bcs.mIsSensor = sensor;
            all_ids.push_back(bi.CreateAndAddBody(bcs, motion == EMotionType::Static ? EActivation::DontActivate : EActivation::Activate));
            return all_ids.back();
        };
        first_special = chars.size();
        const auto add_character = [&](const Shape *shape, RVec3Arg at, uint max_hits = FixedContactSpan256::kMaxQueryHits) {
            SpanCharacterSettings cvs;
            cvs.mID = CharacterID(static_cast<uint32>(chars.size() + 1)); // saved in the contacts of a peer
            cvs.mShape = shape;
            cvs.mMaxNumHits = max_hits;
            chars.push_back(new CharacterVirtual(&cvs, at, Quat::sIdentity(), static_cast<uint64>(chars.size() + 1), &sys));
            return chars.back().GetPtr();
        };
        Ref<CapsuleShape> cap = new CapsuleShape(0.6f, 0.35f);
        platform = add_body(new BoxShape(Vec3(6.0f, 0.2f, 3.0f)), RVec3(-30.0, 0.2, kZ), EMotionType::Kinematic);
        add_character(cap, RVec3(-30.0, 1.4, kZ));
        // The character walks into one sensor, which Jolt discards while it solves, and stands on the edge
        // of another that ends at floor height, which Jolt mostly only marks as touched.
        add_body(new BoxShape(Vec3(3.0f, 1.0f, 3.0f)), RVec3(-7.0, 1.0, kZ), EMotionType::Static, true);
        add_body(new BoxShape(Vec3(3.0f, 0.5f, 3.0f)), RVec3(-13.0, -0.5, kZ), EMotionType::Static, true);
        add_character(cap, RVec3(-10.3, 0.97, kZ));
        CharacterVirtual *below = add_character(new BoxShape(Vec3(1.5f, 0.4f, 1.5f)), RVec3(10.0, 0.45, kZ));
        CharacterVirtual *above = add_character(cap, RVec3(10.0, 1.9, kZ));
        for (CharacterVirtual *ch : {below, above}) {
            peers.Add(ch);
            ch->SetCharacterVsCharacterCollision(&peers);
        }
        // A flat patch in thin strips: more triangles than the 16 hits kept, until Jolt merges those with
        // equal normals. move_characters() lifts this character while it stands, so StickToFloor lands
        // it again, often on a triangle that the merge has dropped: that contact is appended with the
        // fraction of its sweep. One mesh, because Jolt orders the hits of one body the same way in
        // every broadphase.
        TriangleList tris;
        for (int i = 0; i < 24; ++i) {
            for (int j = -10; j < 10; ++j) {
                const float x = 0.5f * static_cast<float>(i), z = 0.1f * static_cast<float>(j);
                tris.push_back(Triangle(Float3(x, 0.0f, z), Float3(x, 0.0f, z + 0.1f), Float3(x + 0.5f, 0.0f, z + 0.1f)));
                tris.push_back(Triangle(Float3(x, 0.0f, z), Float3(x + 0.5f, 0.0f, z + 0.1f), Float3(x + 0.5f, 0.0f, z)));
            }
        }
        Shape::ShapeResult patch = MeshShapeSettings(tris).Create();
        if (patch.HasError()) std::abort();
        add_body(patch.Get(), RVec3(30.0, 1.0, kZ), EMotionType::Static);
        add_character(cap, RVec3(36.25, 1.97, kZ), 16);
        char_listener.no_push = add_body(new BoxShape(Vec3(0.5f, 1.5f, 3.0f)), RVec3(61.0, 1.5, kZ), EMotionType::Static);
        char_listener.rejected = add_body(new BoxShape(Vec3(0.4f, 1.0f, 0.4f)), RVec3(60.0, 1.0, kZ + 0.5), EMotionType::Static);
        add_character(cap, RVec3(60.0, 0.97, kZ))->SetListener(&char_listener);
        sys.OptimizeBroadPhase();
    }

    void move_characters(float vx) {
        for (size_t c = 0; c < std::min(chars.size(), first_special); ++c) extended_update(*chars[c], Vec3(vx, -1.0f, 0.2f * static_cast<float>(c)), layers, temp);
        if (first_special >= chars.size()) return;
        BodyInterface &bi = sys.GetBodyInterfaceNoLock();
        bi.SetLinearAndAngularVelocity(platform, Vec3(-vx, 0.0f, 0.3f), Vec3(0.0f, 0.5f * vx, 0.0f));
        for (size_t c = first_special; c < chars.size(); ++c) {
            if (c == first_special + 4 && chars[c]->IsSupported()) chars[c]->SetPosition(chars[c]->GetPosition() + RVec3(0.0, 0.3, 0.0));
            const Vec3 ground = chars[c]->GetGroundVelocity(); // ride on what moves
            // One of them runs at twice the rate, so the saved delta time has two values.
            extended_update(*chars[c], Vec3(vx, -1.0f, 0.0f) + ground, layers, temp, c == first_special + 1 ? 1.0f / 120.0f : 1.0f / 60.0f);
        }
    }

    void update() {
        const EPhysicsUpdateError err = sys.Update(1.0f / 60.0f, 1, &temp, &jobs);
        if (err != EPhysicsUpdateError::None) {
            std::fprintf(stderr, "J6: PhysicsSystem::Update failed, error %u\n", static_cast<unsigned>(err));
            std::abort();
        }
        settle_slept();
        for (uint32_t i = 0; i < 8; ++i) write_game((game[0] + i * 7) % 64, game[i] * 31 + i + 1); // some gameplay in every tick
    }

    void step_confirmed(uint32_t tick) {
        BodyInterface &bi = sys.GetBodyInterfaceNoLock();
        uint32_t idx = 456u + (tick % 12u);
        bi.AddImpulse(dyn_ids[idx], Vec3(0.45f * ((tick & 1u) ? 1.0f : -1.0f), 0.1f, 0.3f));
        if (tick == 50) bi.ActivateBody(sleeper);
        if (tick == kEarlyWake) bi.ActivateBody(early_sleeper);
        static_cast<WheeledVehicleController *>(vehicle->GetController())->SetDriverInput(0.6f, (tick & 32u) ? 0.3f : -0.3f, 0.0f, 0.0f);
        move_characters(0.6f);
        update();
    }

    // The usual misprediction: another player pressed other buttons. Nothing teleports and no far
    // body wakes.
    void step_other_inputs(uint32_t spec_step) {
        BodyInterface &bi = sys.GetBodyInterfaceNoLock();
        bi.AddImpulse(dyn_ids[456u + (spec_step * 7u) % 24u], Vec3(-40.0f, 25.0f, -30.0f));
        static_cast<WheeledVehicleController *>(vehicle->GetController())->SetDriverInput(-1.0f, 1.0f, 0.0f, 0.0f);
        move_characters(-1.4f);
        update();
    }

    // A heavy misprediction: 24 more sleeping bodies wake in every tick and the characters teleport.
    void step_divergent(uint32_t spec_step) {
        BodyInterface &bi = sys.GetBodyInterfaceNoLock();
        static_cast<WheeledVehicleController *>(vehicle->GetController())->SetDriverInput(-1.0f, 1.0f, 0.0f, 0.0f);
        for (uint32_t k = 0; k < 24; ++k) {
            uint32_t sleeping_idx = (spec_step * 24u + k) % 400u;
            bi.ActivateBody(dyn_ids[sleeping_idx]);
            bi.AddImpulse(dyn_ids[sleeping_idx], Vec3(12.0f, 8.5f, -9.0f));
        }
        for (size_t c = 0; c < chars.size(); ++c) {
            chars[c]->SetPosition(chars[c]->GetPosition() + RVec3(2.5, 1.5, -1.8));
            chars[c]->SetLinearVelocity(Vec3(-7.0f, 4.0f, 3.0f));
        }
        update();
    }

    void extract_samples(std::vector<Sample64> &out) const {
        out.resize(dyn_ids.size());
        const BodyLockInterfaceNoLock &bli = sys.GetBodyLockInterfaceNoLock();
        for (size_t i = 0; i < dyn_ids.size(); ++i) {
            const Body *b = bli.TryGetBody(dyn_ids[i]);
            RVec3 p = b->GetPosition();
            Quat r = b->GetRotation();
            Vec3 v = b->GetLinearVelocity();
            Vec3 av = b->GetAngularVelocity();
            out[i] = Sample64{{p.GetX(), p.GetY(), p.GetZ()},
                              {r.GetX(), r.GetY(), r.GetZ(), r.GetW()},
                              {v.GetX(), v.GetY(), v.GetZ()},
                              {av.GetX(), av.GetY(), av.GetZ()}};
        }
    }
};

// Everything Jolt saves: bodies, contacts, constraints and each full character. And the gameplay words.
std::string full_state(const RollbackWorld &w) {
    StateRecorderImpl r;
    w.sys.SaveState(r, EStateRecorderState::All);
    for (const auto &ch : w.chars) {
        ch->SaveState(r);
        r.Write(ch->GetUserData());
    }
    r.WriteBytes(w.game.data(), w.game.size() * 4);
    return r.GetData();
}
bool worlds_bit_exact_equal(const RollbackWorld &a, const RollbackWorld &b) { return full_state(a) == full_state(b); }

enum class Speculation { OtherInputs, ManyWakes };

struct RollbackCase {
    bool equal = false;    // at K, K+1 and K+60
    bool slept = false;
    bool slept_in_speculation = false; // a body awake at K slept before the rollback, and is awake again after it
    bool limit_kept = false;     // a delta one byte over its limit is refused and changes nothing
    bool damage_refused = false; // one flipped bit in the delta, the gameplay log or the image stops the restore before it writes
    uint32_t points = 0;         // deltas in the pool
    size_t largest_delta = 0;
    uint32_t contacts_at_k = 0;  // saved character contacts
    size_t pool_bytes = 0, image_bytes = 0, overlay_bytes = 0;
};
struct RollbackTimes {
    double full_state_us = 0, point_us = 0, restore_us = 0;
    uint64_t digest = 0, stock_bytes = 0;
};

constexpr uint32_t kKeyTick = 60; // K
constexpr TierBudget kJ6Tier = kTierMH; // 640 body slots

// Runs the world to K, predicts `ticks` ticks with other inputs, rolls back, and compares with a world that never
// predicted.
RollbackCase run_rollback(Speculation kind, uint32_t ticks, CharacterAudit &audit, JWorkloadResultC &base, RollbackTimes *times) {
    RollbackCase out;
    auto w_ref = std::make_unique<RollbackWorld>(), w_rb = std::make_unique<RollbackWorld>();
    for (uint32_t t = 0; t < kKeyTick; ++t) {
        w_ref->step_confirmed(t);
        w_rb->step_confirmed(t);
        audit.check(w_ref->chars, w_ref->sys);
    }
    const BodyInterface &rb_bodies = w_rb->sys.GetBodyInterfaceNoLock();
    const bool awake_at_k = rb_bodies.IsActive(w_rb->sleeper), early_at_k = rb_bodies.IsActive(w_rb->early_sleeper);

    SessionMemory memory(kJ6Tier.pool, kJ6Tier.image, kJ6Tier.overlay);
    SapphirePhysicsDeltaRecorder rec(w_rb->view, memory.view);
    w_rb->recorder = &rec;
    const auto armed = [&](auto &&f) {
        ArmedAllocGuard guard(base.steady_allocs, base.arena_hits);
        return f();
    };
    if (!armed([&] { return rec.rebase(kKeyTick); })) return out;
    for (size_t c = 0; c < rec.work.char_count; ++c) out.contacts_at_k += rec.work.character(c).state.contact_count;
    const uint32_t last = kKeyTick + ticks;
    for (uint32_t t = kKeyTick + 1; t <= last; ++t) {
        if (t > kKeyTick + 1 && armed([&] { return rec.try_point(t - 1, rec.delta_limit(t - 1)); })) {
            ++out.points;
            out.largest_delta = std::max(out.largest_delta, rec.delta_bytes);
        }
        if (rec.admit() != PointAdmit::Ok) {
            std::fprintf(stderr, "J6: tick %u is not admitted\n", t);
            return out;
        }
        rec.begin_tick();
        if (kind == Speculation::ManyWakes) w_rb->step_divergent(t - kKeyTick - 1);
        else w_rb->step_other_inputs(t - kKeyTick - 1);
        rec.end_tick(t);
    }
    const std::string predicted = full_state(*w_rb);
    if (predicted == full_state(*w_ref)) return out; // the prediction must have changed something
    const bool early_slept = early_at_k && !rb_bodies.IsActive(w_rb->early_sleeper);

    if (times != nullptr) {
        // Baseline: the full state into one reused buffer. Candidate: one point, that is the changed bodies and the
        // streams, the delta to the image, its copy into the pool, and the new image, on spare memory so that each
        // repeat is the same.
        FlatMemoryStateRecorder full(1u << 20);
        std::vector<uint64_t> image_words(kJ6Tier.image / 8);
        std::vector<uint8_t> pool(kJ6Tier.pool);
        RestoreImage spare({reinterpret_cast<uint8_t *>(image_words.data()), kJ6Tier.image}, RollbackWorld::kBodies);
        const size_t asleep = w_rb->view.movers - w_rb->sys.GetNumActiveBodies(EBodyType::RigidBody);
        volatile uint64_t sink = 0;
        std::vector<double> b_times, o_times;
        for (int r = -2; r < 9; ++r) {
            for (int half = 0; half < 2; ++half) {
                const bool candidate = (half == 1) != ((r & 1) != 0);
                const uint64_t t0 = now_thread_ns();
                for (int k = 0; k < 16; ++k) {
                    if (candidate) {
                        if (!rec.encode(pool.size()) || !spare.store(rec.work, last, asleep)) std::abort();
                        std::memcpy(pool.data(), rec.work.code(0), rec.delta_bytes);
                        sink = sink ^ rec.delta_bytes;
                    } else {
                        full.Clear();
                        w_rb->sys.SaveState(full, EStateRecorderState::All);
                        for (const auto &ch : w_rb->chars) ch->SaveState(full);
                        if (full.failed) std::abort();
                        sink = sink ^ full.size;
                    }
                }
                const double us = static_cast<double>(now_thread_ns() - t0) / 16000.0;
                if (r >= 0) (candidate ? o_times : b_times).push_back(us);
            }
        }
        times->full_state_us = median_vec(b_times);
        times->point_us = median_vec(o_times);
        times->stock_bytes = full.size;
    }

    // One byte too little room refuses the point and leaves the pool and the image as they were. With the exact room
    // it is taken.
    {
        const uint64_t image_tick = rec.image.tick();
        const size_t used = rec.ring.used();
        const bool made = rec.encode(kJ6Tier.pool);
        const size_t n = rec.delta_bytes;
        out.limit_kept = made && !rec.try_point(last, n - 1) && rec.image.tick() == image_tick && rec.ring.used() == used && rec.image.intact() && rec.ring.intact(image_tick) &&
                         rec.try_point(last, n) && rec.delta_bytes == n && rec.image.tick() == last;
        out.points += 1;
        out.largest_delta = std::max(out.largest_delta, n);
    }
    // One flipped bit anywhere stops the restore, and the world stays as it is.
    {
        const TickEntry &first = rec.ring.at(0);
        const Span<uint8_t> image = rec.image.memory();
        out.damage_refused = first.phys_len != 0 && first.game_len != 0;
        for (uint8_t *p : {rec.ring.byte(first.begin), rec.ring.byte(first.begin + first.game_len + first.phys_len / 2), rec.ring.byte(first.begin + first.game_len + first.phys_len - 1),
                           image.data + sizeof(ImageHeader), image.data + rec.image.rows_at() + 77,
                           image.data + (rec.image.header().pose_count != 0 ? image.size - 5 : 8)}) {
            *p ^= 4u;
            out.damage_refused = out.damage_refused && rec.rewind(kKeyTick) == SapphirePhysicsDeltaRecorder::kNoPoint && full_state(*w_rb) == predicted;
            *p ^= 4u;
        }
    }

    uint64_t point = 0;
    const uint64_t r0 = now_thread_ns();
    armed([&] { point = rec.rewind(kKeyTick); });
    if (times != nullptr) times->restore_us = static_cast<double>(now_thread_ns() - r0) / 1000.0;
    w_rb->slept.clear();
    w_rb->recorder = nullptr;
    out.pool_bytes = rec.ring.high, out.image_bytes = rec.image.high, out.overlay_bytes = rec.work.high;
    if (point != kKeyTick) {
        std::fprintf(stderr, "J6: the restore was refused\n");
        return out;
    }

    out.equal = worlds_bit_exact_equal(*w_ref, *w_rb); // K
    out.slept_in_speculation = early_slept && rb_bodies.IsActive(w_rb->early_sleeper);
    for (uint32_t t = kKeyTick; t < kKeyTick + 60; ++t) {
        w_ref->step_confirmed(t);
        w_rb->step_confirmed(t);
        if (t == kKeyTick || t == kKeyTick + 59) out.equal = out.equal && worlds_bit_exact_equal(*w_ref, *w_rb); // K+1, K+60
    }
    out.slept = awake_at_k && !rb_bodies.IsActive(w_rb->sleeper);

    if (times != nullptr) {
        std::vector<Sample64> final_samples;
        w_rb->extract_samples(final_samples);
        uint64_t h = fnv1a_init();
        for (const auto &s : final_samples) h = hash_sample(h, s);
        FlatMemoryStateRecorder bytes(1u << 16);
        for (const auto &ch : w_rb->chars) {
            CharImage c;
            if (!read_character(*ch, bytes, c)) std::abort();
            h = fnv1a_bytes(h, &c, sizeof(c));
        }
        times->digest = h;
    }
    return out;
}

// A force or a torque that waits at the tick boundary is refused, and the same tick is taken once it is gone.
bool check_pending_force() {
    auto w = std::make_unique<RollbackWorld>();
    w->step_confirmed(0);
    SessionMemory memory(kJ6Tier.pool, kJ6Tier.image, kJ6Tier.overlay);
    SapphirePhysicsDeltaRecorder rec(w->view, memory.view);
    w->recorder = &rec;
    if (!rec.rebase(0)) return false;
    rec.begin_tick();
    w->step_confirmed(1);
    rec.end_tick(1);
    Body &body = *w->body(w->dyn_ids[456]);
    const auto refused = [&] { return !rec.try_point(1, rec.delta_limit(1)) && rec.image.tick() == 0; };
    body.AddForce(Vec3(0.0f, 1.0f, 0.0f));
    bool ok = body.IsActive() && refused();
    body.ResetForce();
    body.AddTorque(Vec3(0.0f, 1.0f, 0.0f));
    ok = ok && refused();
    body.ResetTorque();
    ok = ok && rec.try_point(1, rec.delta_limit(1)) && rec.image.tick() == 1;
    body.AddForce(Vec3(0.0f, 1.0f, 0.0f));
    ok = ok && !rec.rebase(1) && rec.admit() == PointAdmit::NoImage; // no base either: the next tick is not predicted
    body.ResetForce();
    w->recorder = nullptr;
    return ok;
}

struct SessionScene {
    Scene scene;
    uint32_t pieces, ticks; // rubble or crates
    TierBudget tier;
};
constexpr SessionScene kSessionScenes[] = {
    {Scene::Fight, 0, 600, kTierML},          {Scene::Collapse, 32, 240, kTierML},       {Scene::FightCollapse, 32, 300, kTierML}, {Scene::Crash, 0, 240, kTierML},
    {Scene::Joints, 0, 400, kTierML},         {Scene::Peak, 0, 240, kTierML},            {Scene::Pen, 200, 240, kTierML},          {Scene::Collapse, 128, 240, kTierDesktop},
    {Scene::FightCollapse, 128, 300, kTierDesktop}, {Scene::Pen, 1212, 120, kTierDesktop},
};
static_assert(std::size(kSessionScenes) == std::size(decltype(J6RollbackResultC::scenes){}), "one row for each scene");
constexpr uint32_t kSessionLag = 5;

SessionConfig session_of(const SessionScene &s) {
    SessionConfig c;
    c.scene.scene = s.scene;
    c.scene.rubble = c.scene.crates = s.pieces;
    c.scene.bodies = static_cast<uint32_t>(s.tier.bodies), c.scene.contacts = static_cast<uint32_t>(s.tier.contacts);
    c.tier = s.tier, c.ticks = s.ticks, c.lag = kSessionLag;
    return c;
}

J6SceneC measure_session(const SessionScene &scene, JWorkloadResultC &base, uint64_t &io_digest) {
    SessionConfig c = session_of(scene);
    c.guard_allocations = true;
    const SessionResult r = run_session(c);
    base.steady_allocs += r.allocations;
    base.arena_hits += r.arena_hits;
    io_digest = mix64(io_digest ^ r.digest);
    J6SceneC o{};
    o.ticks = c.ticks;
    o.frames = static_cast<uint32_t>(r.delay.size()) - c.lag;
    o.awake_max = r.awake_max, o.pairs_max = r.pairs_max;
    o.points = static_cast<uint32_t>(r.delta.size());
    o.delta_min = r.delta.empty() ? 0 : *std::min_element(r.delta.begin(), r.delta.end());
    o.delta_p50 = rank_of(r.delta, 50), o.delta_p95 = rank_of(r.delta, 95), o.delta_max = max_of(r.delta);
    o.gap_max = max_of(r.gap);
    o.pool_high = static_cast<uint32_t>(r.ring_high), o.image_high = static_cast<uint32_t>(r.image_high), o.overlay_high = static_cast<uint32_t>(r.work_high);
    o.late_frames = r.late_frames(), o.unpredicted_frames = r.unpredicted_frames(c.lag);
    o.steps_max = max_of(r.execs), o.back_past_confirmed_max = max_of(r.back_c);
    o.exact = r.exact() ? 1u : 0u;
    return o;
}

// One bit for each control that the session saw, in the order of the list. All must be seen.
constexpr uint32_t kSessionControls = 7;
uint32_t session_controls() {
    SessionConfig c = session_of({Scene::Fight, 0, 300, kTierML});
    uint32_t seen = 0, bit = 0;
    const auto run = [&](Fault f, bool exact) {
        c.fault = f;
        const SessionResult r = run_session(c);
        seen |= (r.exact() == exact && r.update_errors == 0 ? 1u : 0u) << bit++;
        return r;
    };
    run(Fault::LostLog, false);
    run(Fault::FlippedBit, false);
    run(Fault::StaleContacts, false);
    c.scene.sleepers = 100;
    run(Fault::LostWakes, false);
    c.scene.wake_far = 0, c.scene.teleport = 1;
    run(Fault::LostMoves, false);
    c.scene.sleepers = 0, c.scene.wake_far = 1, c.scene.teleport = 0;
    c.scene.log_records = static_cast<uint32_t>(kGameReserve / UndoLog::kRecord) + 1; // one record too many in every 40th tick
    run(Fault::KeptOverflow, false);
    if (run(Fault::None, true).overflows == 0) seen = 0; // the rule itself: the tick is undone and the session is exact
    return seen;
}

} // namespace

extern "C" __attribute__((noinline)) void jolt_v2_run_j6(J6RollbackResultC *out) {
    std::memset(out, 0, sizeof(*out));
    ScopedDeterministicFpMode fp_guard;

    bool tap_ok = false;
    const uint64_t group_peak = measure_group_physics_world_scratch(out->base.steady_allocs, out->base.arena_hits, tap_ok, out->group_tap_points);
    const bool soft_math_ok = verify_d7_soft_prop_xpbd_math();
    out->group_scratch_peak_bytes = group_peak;

    CharacterAudit audit;
    RollbackTimes times;
    constexpr uint32_t kTicks[3] = {1, 4, 8};
    RollbackCase usual[3], heavy[3]; // heavy: 24 more bodies wake in every tick
    bool equal = true, wakes_exact = true, slept = true, limits = true, damage = true;
    for (int i = 0; i < 3; ++i) {
        usual[i] = run_rollback(Speculation::OtherInputs, kTicks[i], audit, out->base, i == 2 ? &times : nullptr);
        heavy[i] = run_rollback(Speculation::ManyWakes, kTicks[i], audit, out->base, nullptr);
        equal = equal && usual[i].equal && usual[i].points == kTicks[i];
        wakes_exact = wakes_exact && heavy[i].equal && heavy[i].slept;
        slept = slept && usual[i].slept && usual[i].slept_in_speculation;
        limits = limits && usual[i].limit_kept && heavy[i].limit_kept;
        damage = damage && usual[i].damage_refused && heavy[i].damage_refused;
    }
    const RollbackCase &m8 = usual[2];

    { // more characters for the audit: other inputs for a long time, and a crowd that fights and one that pushes boxes
        RollbackWorld w;
        for (uint32_t t = 0; t < kKeyTick; ++t) w.step_confirmed(t);
        for (uint32_t t = 0; t < 240; ++t) w.step_other_inputs(t), audit.check(w.chars, w.sys);
        for (Scene scene : {Scene::Fight, Scene::Peak}) {
            SceneConfig c;
            c.scene = scene;
            SceneWorld s(c);
            for (uint32_t t = 1; t <= 240; ++t) s.step(t, real_input(0, t)), audit.check(s.chars, s.sys);
        }
    }
    uint64_t digest = times.digest;
    bool scenes_ok = true;
    for (size_t i = 0; i < std::size(kSessionScenes); ++i) {
        out->scenes[i] = measure_session(kSessionScenes[i], out->base, digest);
        scenes_ok = scenes_ok && out->scenes[i].exact == 1 && out->scenes[i].unpredicted_frames == 0 && out->scenes[i].points != 0;
    }
    out->session_controls = session_controls();

    const bool controls = limits && damage && audit.swap_seen && out->session_controls == (1u << kSessionControls) - 1;
    const bool characters_ok = audit.ok && audit.missing() == 0;
    const bool force_ok = check_pending_force();
    out->force_refused = force_ok ? 1u : 0u;
    out->character_records = audit.records;
    out->character_fields_missing = audit.missing();
    out->contacts_at_k = m8.contacts_at_k;
    out->stock_snapshot_bytes = times.stock_bytes;
    out->delta_snapshot_bytes = m8.largest_delta;
    out->delta_wakes_bytes = heavy[2].largest_delta;
    out->pool_bytes = m8.pool_bytes;
    out->restore_image_bytes = m8.image_bytes;
    out->overlay_bytes = m8.overlay_bytes;
    out->restore_m8_us = times.restore_us;
    out->eq_m1_k_k1_k60 = usual[0].equal ? 1u : 0u;
    out->eq_m4_k_k1_k60 = usual[1].equal ? 1u : 0u;
    out->eq_m8_k_k1_k60 = usual[2].equal ? 1u : 0u;
    out->eq_wakes = wakes_exact ? 1u : 0u;
    out->limit_kept = limits ? 1u : 0u;
    out->damage_refused = damage ? 1u : 0u;
    out->slept_in_window = slept ? 1u : 0u;

    out->base.baseline_us = times.full_state_us;
    out->base.optimized_us = times.point_us;
    out->base.cpu_saved_pct = times.full_state_us > 0.0 ? (1.0 - times.point_us / times.full_state_us) * 100.0 : 0.0;
    out->base.baseline_work = times.stock_bytes;
    out->base.optimized_work = m8.largest_delta;
    out->base.work_saved_pct = times.stock_bytes > 0 ? (1.0 - static_cast<double>(m8.largest_delta) / static_cast<double>(times.stock_bytes)) * 100.0 : 0.0;
    // Eight ticks of history: eight full states, or the bytes in use in the pool, the image and the overlay.
    out->base.mem_baseline_bytes = 8 * times.stock_bytes;
    out->base.mem_optimized_bytes = m8.pool_bytes + m8.image_bytes + m8.overlay_bytes;
    out->base.mem_saved_pct = times.stock_bytes > 0 ? (1.0 - static_cast<double>(out->base.mem_optimized_bytes) / static_cast<double>(out->base.mem_baseline_bytes)) * 100.0 : 0.0;
    out->base.temp_peak_bytes = group_peak;
    out->base.state_digest = digest;
    out->base.max_err = equal ? 0.0 : 1.0;
    out->base.parity_ok = (equal && soft_math_ok && slept && wakes_exact && scenes_ok && characters_ok && m8.contacts_at_k != 0) ? 1u : 0u;
    out->base.neg_control_ok = (controls && tap_ok && force_ok) ? 1u : 0u;
    out->base.passed = (group_peak <= 524288ULL && m8.largest_delta != 0 && out->base.parity_ok && out->base.neg_control_ok && out->base.steady_allocs == 0) ? 1u : 0u;
    if (out->base.passed == 0) {
        std::fprintf(stderr, "J6: equal %d soft %d slept %d wakes %d scenes %d characters %d (missing %#x) contacts %u force %d limits %d damage %d swap %d session controls %#x tap %d allocations %llu\n",
                     equal, soft_math_ok, slept, wakes_exact, scenes_ok, audit.ok, audit.missing(), m8.contacts_at_k, force_ok, limits, damage, audit.swap_seen, out->session_controls, tap_ok,
                     static_cast<unsigned long long>(out->base.steady_allocs));
    }
}
