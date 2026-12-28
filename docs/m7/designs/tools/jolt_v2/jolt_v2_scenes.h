// Sapphire Engine M7 — jolt_v2: modelled scenes for the restore points of D40, and the inputs of four players.
// Every scene is a pure function of its SceneConfig and of the inputs. They follow the rules that a world must keep:
// the previous step time is set before the first step, a body that fell asleep gets a fresh sleep test, gameplay
// names a sleeping body before it moves it, and the set of bodies changes only on confirmed input.
#pragma once

#include "jolt_v2_recorder.h"

#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Core/JobSystemThreadPool.h>
#include <Jolt/Physics/Body/BodyActivationListener.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Body/BodyInterface.h>
#include <Jolt/Physics/Collision/ContactListener.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/CapsuleShape.h>
#include <Jolt/Physics/Collision/Shape/ConvexHullShape.h>
#include <Jolt/Physics/Constraints/DistanceConstraint.h>
#include <Jolt/Physics/Constraints/HingeConstraint.h>
#include <Jolt/Physics/Constraints/SwingTwistConstraint.h>
#include <Jolt/Physics/Vehicle/VehicleCollisionTester.h>
#include <Jolt/Physics/Vehicle/VehicleConstraint.h>
#include <Jolt/Physics/Vehicle/WheeledVehicleController.h>

#include <memory>

namespace sapphire::jolt_v2 {

inline uint64_t mix64(uint64_t x) {
    x ^= x >> 33;
    x *= 0xff51afd7ed558ccdULL;
    x ^= x >> 33;
    x *= 0xc4ceb9fe1a85ec53ULL;
    return x ^ (x >> 33);
}
inline float unit(uint64_t h) { return static_cast<float>(static_cast<double>(mix64(h) >> 40) / 16777216.0); }

struct Input {
    int8_t mx[4], mz[4];
    uint8_t press[4];
};
// A player holds one direction for 6 to 25 ticks and presses the kick button now and then.
inline Input real_input(uint64_t seed, uint32_t t) {
    Input in{};
    const uint64_t sd = seed * 1000003ULL;
    for (uint32_t p = 0; p < 4; ++p) {
        uint32_t at = 0, k = 0;
        while (true) {
            const uint32_t hold = 6 + static_cast<uint32_t>(mix64(sd + p * 977 + k) % 20);
            if (t < at + hold) break;
            at += hold, ++k;
        }
        const uint64_t h = mix64(sd + p * 7919 + k * 31 + 5);
        in.mx[p] = static_cast<int8_t>(static_cast<int>(h % 255) - 127);
        in.mz[p] = static_cast<int8_t>(static_cast<int>((h >> 16) % 255) - 127);
        in.press[p] = mix64(sd + p * 131 + t * 17 + 3) % 41 == 0 ? 1 : 0;
    }
    return in;
}
// Slot 0 is the local player. The others repeat their last known movement and press nothing.
inline Input predicted_input(uint64_t seed, uint32_t t, uint32_t known) {
    Input in = real_input(seed, t);
    const Input last = real_input(seed, known);
    for (uint32_t p = 1; p < 4; ++p) in.mx[p] = last.mx[p], in.mz[p] = last.mz[p], in.press[p] = 0;
    return in;
}
inline bool same_input(const Input &a, const Input &b) { return std::memcmp(&a, &b, sizeof(Input)) == 0; }

enum class Scene : uint32_t { Fight, Collapse, Crash, Peak, FightCollapse, Joints, Pen, Plates, Bullets, Bolts };
constexpr const char *kSceneNames[] = {"fight", "collapse", "crash", "peak", "fight_collapse", "joints", "pen", "plates", "bullets", "bolts"};

struct SceneConfig {
    Scene scene = Scene::Fight;
    uint32_t workers = 1;
    uint32_t bodies = 512;     // the body limit of the PhysicsSystem
    uint32_t contacts = 8192;  // C = P: the limits of body pairs and of contact constraints
    uint32_t rubble = 32;      // pieces of a collapse
    uint32_t crates = 200;     // in the pen
    uint32_t stir = 5;         // every n-th crate of the pen gets an impulse in each tick
    uint32_t tester = 0;       // the wheels use a ray (0), a sphere (1) or a cylinder (2)
    uint32_t sleepers = 0;     // far boxes that sleep until a press wakes them
    uint32_t wake_far = 1;     // a press wakes none (0), all (1) or the first n of them
    bool push_far = false;     // the pen pushes the far boxes like its crates, so they are awake
    uint32_t log_records = 0;  // this many gameplay writes in every 40th tick, 12 B each
    uint32_t barrier = 0;      // the tick of a fracture
    uint32_t teleport = 0;     // every 7 ticks moves a sleeping body without waking it (1), or moves and wakes it in one call (2)
    bool toggle = false;       // a player switches allow_sleeping of the far boxes
    bool listener = false;     // with a contact listener, so continuous collision saves its keys
    bool prime = true;         // set the previous step time of the new world
};

// A world that keeps the rules of the recorder: it lists its bodies, names every body that wakes, and gives a body that
// fell asleep the record that waking it would give.
struct RuledWorld : BodyActivationListener {
    J6LayerTable layers;
    PhysicsSystem sys;
    std::vector<BodyID> ids; // by body index
    std::vector<BodyID> slept;
    Constraints constraints;
    std::vector<uint32_t> game; // gameplay words
    RecordedWorld view;
    SapphirePhysicsDeltaRecorder *recorder = nullptr;
    std::vector<SapphirePhysicsDeltaRecorder *> observers; // recorders that only measure
    bool lose_wakes = false, lose_moved = false; // controls: the call of the rule is left out
    uint64_t wakes_seen = 0;                     // under Jolt's activation lock

    RuledWorld(uint32_t bodies, size_t game_words) : ids(bodies), game(game_words, 0) { slept.reserve(bodies); }
    RuledWorld(const RuledWorld &) = delete;
    RuledWorld &operator=(const RuledWorld &) = delete;

    // Once, when the first bodies are in: they sleep like bodies that fell asleep, and the first step has a predecessor.
    void begin_rules(bool prime = true) {
        for (BodyID id : ids) if (!id.IsInvalid() && !body(id)->IsStatic()) settle(id);
        if (prime && !prime_global_state(sys, 1.0f / 60.0f)) std::abort();
        sys.SetBodyActivationListener(this);
        publish();
    }
    // After every change of the set of bodies, characters or constraints. The characters are the caller's.
    void publish() {
        constraints = sys.GetConstraints();
        view.system = &sys;
        view.bodies = {ids.data(), ids.size()};
        view.movers = 0;
        for (BodyID id : ids) view.movers += !id.IsInvalid() && !body(id)->IsStatic() ? 1u : 0u;
        view.constraints = {constraints.data(), constraints.size()};
        view.game = {game.data(), game.size()};
    }
    void write_game(uint32_t i, uint32_t v) {
        if (recorder != nullptr) recorder->log.write(view.game, i, v);
        else game[i] = v;
    }
    // Gameplay names a sleeping body before it moves it, or changes its flag, without waking it.
    void name_sleeper(BodyID id) {
        if (recorder != nullptr && !lose_moved && !body(id)->IsActive()) recorder->on_wake(*body(id));
    }
    Body *body(BodyID id) const { return sys.GetBodyLockInterfaceNoLock().TryGetBody(id); }
    // Its pose and allow_sleeping then say everything about a sleeping body.
    void settle(BodyID id) {
        Body *b = body(id);
        if (b != nullptr && !b->IsActive()) b->ResetSleepTimer(); // null: RemoveBody reports a removed body too
    }
    void settle_slept() {
        for (BodyID id : slept) settle(id);
        slept.clear();
    }
    void OnBodyActivated(const BodyID &id, uint64) override {
        ++wakes_seen;
        if (recorder != nullptr && !lose_wakes) recorder->on_wake(*body(id));
        for (SapphirePhysicsDeltaRecorder *r : observers) r->on_wake(*body(id));
    }
    void OnBodyDeactivated(const BodyID &id, uint64) override { slept.push_back(id); } // Jolt serializes these calls
};

struct SceneWorld final : RuledWorld {
    SceneConfig cfg;
    ContactListener quiet; // Jolt saves the keys of continuous collision only while a listener is installed
    PeakTempAllocator temp{16 * 1024 * 1024};
    std::unique_ptr<JobSystem> jobs;
    std::vector<BodyID> dyn, props, rubble, far, plate, bullet, bolt;
    std::vector<Ref<CharacterVirtual>> chars;
    Ref<VehicleConstraint> vehicle;
    Ref<HingeConstraint> door;
    BodyID platform;
    uint32_t game_writes = 224; // 224 one-word fields = 2,688 B, the "heavy combat" average of D40
    uint64_t errors = 0;                         // steps in which Jolt reported an error

    explicit SceneWorld(const SceneConfig &config) : RuledWorld(config.bodies, 4096), cfg(config) { // game word 0: rubble rest count, 1: kicks
        if (cfg.workers <= 1) {
            jobs = std::make_unique<JobSystemSingleThreaded>(cMaxPhysicsJobs);
        } else {
            auto pool = std::make_unique<JobSystemThreadPool>();
            pool->SetThreadInitFunction([](int) { enter_deterministic_fp_mode(); });
            pool->Init(cMaxPhysicsJobs, cMaxPhysicsBarriers, static_cast<int>(cfg.workers) - 1);
            jobs = std::move(pool);
        }
        sys.Init(cfg.bodies, 0, cfg.contacts, cfg.contacts, layers, layers, layers);
        PhysicsSettings ps = sys.GetPhysicsSettings();
        ps.mUseLargeIslandSplitter = true;
        sys.SetPhysicsSettings(ps);
        box(RVec3(0, -1, 0), Vec3(80, 1, 80), 0, false);
        switch (cfg.scene) {
        case Scene::Fight: arena(), loose_props(24), fighters(24); break;
        case Scene::Collapse: pit(), collapse(cfg.rubble), fighters(4), game_writes = 73; break; // 876 B, a typical tick
        case Scene::Crash: crash(), fighters(4); break;
        case Scene::Peak: peak(); break;
        case Scene::FightCollapse: arena(), loose_props(24), pit(), collapse(cfg.rubble), fighters(24); break;
        case Scene::Pen: pen(); break;
        case Scene::Plates: plates(true); break;
        case Scene::Bolts: plates(false), bolts(); break;
        case Scene::Bullets: arena(), loose_props(24), bullets(), fighters(8); break;
        case Scene::Joints: arena(), loose_props(12), joints(), fighters(12); break;
        }
        for (uint32_t i = 0; i < cfg.sleepers; ++i) far.push_back(box(RVec3(-60.0 + (i % 64) * 1.0, 0.3, 30.0 + (i / 64) * 0.7), Vec3::sReplicate(0.3f), 20, false));
        sys.OptimizeBroadPhase();
        begin_rules(cfg.prime);
        if (cfg.listener) sys.SetContactListener(&quiet);
        jobs->CreateJob("warm", Color::sRed, [] {});
        view.characters = {chars.data(), chars.size()};
    }
    ~SceneWorld() override {
        if (vehicle != nullptr) sys.RemoveStepListener(vehicle);
    }
    BodyID add(BodyCreationSettings &s, bool awake) {
        BodyID id = sys.GetBodyInterfaceNoLock().CreateAndAddBody(s, awake ? EActivation::Activate : EActivation::DontActivate);
        if (id.IsInvalid()) std::abort(); // the scene passes the body limit
        ids[id.GetIndex()] = id;
        if (s.mMotionType == EMotionType::Dynamic) dyn.push_back(id);
        return id;
    }
    BodyID box(RVec3 at, Vec3 half, float mass, bool awake) {
        BodyCreationSettings s(new BoxShape(half, 0.02f), at, Quat::sIdentity(), mass > 0 ? EMotionType::Dynamic : EMotionType::Static, mass > 0 ? J6Layers::MOVING : J6Layers::STATIC);
        if (mass > 0) s.mOverrideMassProperties = EOverrideMassProperties::CalculateInertia, s.mMassPropertiesOverride.mMass = mass;
        return add(s, awake);
    }
    void arena() { for (int k = 0; k < 4; ++k) box(RVec3(k == 0 ? 9 : k == 1 ? -9 : 0, 1, k == 2 ? 9 : k == 3 ? -9 : 0), k < 2 ? Vec3(0.5f, 2, 9.5f) : Vec3(9.5f, 2, 0.5f), 0, false); }
    void pit() { // the corner of a ruined house: pieces pile up between low walls
        for (int k = 0; k < 3; ++k) box(RVec3(k == 0 ? 2.4 : k == 1 ? -2.4 : 0, 0.75, k == 2 ? 2.4 : 0), k < 2 ? Vec3(0.2f, 0.75f, 2.4f) : Vec3(2.4f, 0.75f, 0.2f), 0, false);
    }
    void loose_props(uint32_t n) {
        for (uint32_t i = 0; i < n; ++i) {
            const float h = 0.2f + 0.15f * unit(i * 3 + 1);
            const double r = 4.0 + 3.0 * unit(i * 5 + 2);
            const float a = 6.2831853f * static_cast<float>(i) / static_cast<float>(n);
            props.push_back(box(RVec3(r * static_cast<double>(Cos(a)), h + 0.02, r * static_cast<double>(Sin(a))), Vec3(h, h, h * 0.8f), 20, true));
        }
    }
    static float Sin(float x) { return sc(x, true); }
    static float Cos(float x) { return sc(x, false); }
    static float sc(float x, bool s) { Vec4 a, b; Vec4::sReplicate(x).SinCos(a, b); return s ? a.GetX() : b.GetX(); }
    void collapse(uint32_t n) { // stone pieces of 0.4 m cells, thrown a little outwards, just after the fracture
        const uint32_t wx = n > 64 ? 8 : 4, wz = n > 64 ? 4 : 2;
        for (uint32_t i = 0; i < n; ++i) {
            const uint64_t h = 1000 + i * 101;
            Ref<Shape> shape;
            const Vec3 e(0.12f + 0.09f * unit(h), 0.10f + 0.09f * unit(h + 1), 0.12f + 0.09f * unit(h + 2));
            if (i % 20 < 9) shape = new BoxShape(e, 0.01f);
            else {
                Array<Vec3> pts;
                for (uint32_t k = 0; k < 14; ++k) {
                    Vec3 v(2 * unit(h + 10 + 3 * k) - 1, 2 * unit(h + 11 + 3 * k) - 1, 2 * unit(h + 12 + 3 * k) - 1);
                    pts.push_back(v.Normalized() * e * 1.25f);
                }
                shape = ConvexHullShapeSettings(pts, 0.01f).Create().Get();
            }
            const uint32_t x = i % wx, z = i / wx % wz, y = i / (wx * wz);
            const RVec3 at((x - (wx - 1) * 0.5) * 0.44, 1.2 + y * 0.42, (z - (wz - 1) * 0.5) * 0.44);
            BodyCreationSettings s(shape, at, Quat::sIdentity(), EMotionType::Dynamic, J6Layers::MOVING);
            s.mOverrideMassProperties = EOverrideMassProperties::CalculateInertia;
            s.mMassPropertiesOverride.mMass = 40.0f + 60.0f * unit(h + 3);
            s.mAllowSleeping = false; // D8: the island rest rule puts rubble to sleep
            s.mNumVelocityStepsOverride = 4, s.mNumPositionStepsOverride = 1;
            s.mLinearVelocity = Vec3(unit(h + 4) - 0.5f, 0.4f * unit(h + 5), unit(h + 6) - 0.5f) * 2.0f;
            s.mAngularVelocity = Vec3(unit(h + 7) - 0.5f, unit(h + 8) - 0.5f, unit(h + 9) - 0.5f) * 4.0f;
            rubble.push_back(add(s, true));
        }
    }
    void crash() {
        for (uint32_t i = 0; i < 40; ++i) props.push_back(box(RVec3(8.0 + (i / 20) * 0.82, 0.41 + (i / 5 % 4) * 0.81, -1.64 + (i % 5) * 0.82), Vec3::sReplicate(0.4f), 20, false));
        car_at(RVec3(-8.0, 0.85, 0.0), 20.0f);
    }
    void car_at(RVec3 where, float speed) {
        BodyCreationSettings car(new BoxShape(Vec3(0.9f, 0.3f, 2.0f)), where, Quat::sRotation(Vec3::sAxisY(), 0.5f * JPH_PI), EMotionType::Dynamic, J6Layers::MOVING);
        car.mOverrideMassProperties = EOverrideMassProperties::CalculateInertia;
        car.mMassPropertiesOverride.mMass = 1500.0f;
        car.mLinearVelocity = Vec3(speed, 0, 0);
        BodyID id = add(car, true);
        VehicleConstraintSettings vs;
        for (int w = 0; w < 4; ++w) {
            WheelSettingsWV *ws = new WheelSettingsWV;
            ws->mPosition = Vec3((w & 1) ? -0.8f : 0.8f, -0.2f, (w & 2) ? -1.3f : 1.3f);
            ws->mRadius = 0.35f, ws->mWidth = 0.24f;
            ws->mMaxSteerAngle = (w & 2) ? 0.0f : DegreesToRadians(30.0f);
            vs.mWheels.push_back(ws);
        }
        WheeledVehicleControllerSettings *drive = new WheeledVehicleControllerSettings;
        drive->mDifferentials.resize(1);
        drive->mDifferentials[0].mLeftWheel = 0, drive->mDifferentials[0].mRightWheel = 1;
        vs.mController = drive;
        vehicle = new VehicleConstraint(*body(id), vs);
        clear_new_wheels(*vehicle);
        if (cfg.tester == 0) vehicle->SetVehicleCollisionTester(new VehicleCollisionTesterRay(J6Layers::MOVING));
        else if (cfg.tester == 1) vehicle->SetVehicleCollisionTester(new VehicleCollisionTesterCastSphere(J6Layers::MOVING, 0.12f));
        else vehicle->SetVehicleCollisionTester(new VehicleCollisionTesterCastCylinder(J6Layers::MOVING));
        sys.AddConstraint(vehicle);
        sys.AddStepListener(vehicle);
    }
    void peak() { // the scene of J6: 50 loose stacks of four and 24 characters
        for (uint32_t i = 0; i < 200; ++i) {
            BodyCreationSettings s(new BoxShape(Vec3::sReplicate(0.25f)), RVec3(-9.0 + (i / 4 % 10) * 2.0, 0.3 + (i % 4) * 0.55, -4.0 + (i / 40) * 2.0), Quat::sIdentity(), EMotionType::Dynamic, J6Layers::MOVING);
            props.push_back(add(s, true));
        }
        character_shape();
        for (uint32_t c = 0; c < 24; ++c) spawn(RVec3(-8.0 + (c % 8) * 2.0, 1.0, -3.0 + (c / 8) * 2.0));
    }
    void pen() { // cfg.crates crates in one pen, the same crates and characters as peak
        for (int k = 0; k < 4; ++k) box(RVec3(k == 0 ? 2.2 : k == 1 ? -2.2 : 0, 2, k == 2 ? 2.2 : k == 3 ? -2.2 : 0), k < 2 ? Vec3(0.2f, 2, 2.4f) : Vec3(2.4f, 2, 0.2f), 0, false);
        for (uint32_t i = 0; i < cfg.crates; ++i) {
            BodyCreationSettings s(new BoxShape(Vec3::sReplicate(0.25f)), RVec3(-1.6 + (i % 7) * 0.53, 0.3 + (i / 49) * 0.53, -1.6 + (i / 7 % 7) * 0.53), Quat::sIdentity(), EMotionType::Dynamic, J6Layers::MOVING);
            props.push_back(add(s, true));
        }
        character_shape();
        for (uint32_t c = 0; c < 24; ++c) spawn(RVec3(-8.0 + (c % 8) * 2.0, 1.0, 5.0 + (c / 8) * 2.0));
    }
    void plates(bool with_car) { // a moving bridge of flush kinematic plates under a car
        for (uint32_t i = 0; i < 160; ++i) { // 2 m x 0.5 m, 10 lanes: a wheel often stands on two of them
            BodyCreationSettings p(new BoxShape(Vec3(1.0f, 0.1f, 0.25f)), RVec3(-8.0 + (i / 10) * 2.0, 0.5, -2.25 + (i % 10) * 0.5), Quat::sIdentity(), EMotionType::Kinematic, J6Layers::MOVING);
            plate.push_back(add(p, true));
        }
        if (with_car) car_at(RVec3(-6.0, 1.45, 0.0), 6.0f);
        character_shape();
        for (uint32_t c = 0; c < 4; ++c) spawn(RVec3(2.0 + c * 2.0, 1.6, 2.5));
    }
    void bolts() { // fast bodies with continuous collision over flush plates, and crates that slide between them
        for (uint32_t i = 0; i < 24; ++i) {
            BodyCreationSettings s(i % 2 == 0 ? static_cast<Shape *>(new SphereShape(0.1f)) : static_cast<Shape *>(new BoxShape(Vec3::sReplicate(0.12f), 0.02f)), RVec3(-7.0 + (i % 8) * 2.0, 3.0 + (i / 8) * 0.5, -1.5 + (i / 8) * 1.5), Quat::sIdentity(), EMotionType::Dynamic, J6Layers::MOVING);
            s.mMotionQuality = EMotionQuality::LinearCast;
            bolt.push_back(add(s, true));
        }
        for (uint32_t i = 0; i < 24; ++i) props.push_back(box(RVec3(-7.5 + (i % 12) * 1.3, 0.85, i < 12 ? -2.0 : 2.0), Vec3::sReplicate(0.22f), 12, true));
    }
    void bullets() {
        for (uint32_t i = 0; i < 8; ++i) {
            BodyCreationSettings s(new SphereShape(0.1f), RVec3(-6.0 + i * 1.5, 1.5, 0.0), Quat::sIdentity(), EMotionType::Dynamic, J6Layers::MOVING);
            s.mMotionQuality = EMotionQuality::LinearCast;
            bullet.push_back(add(s, true));
        }
    }
    // Four falling chains of eight limbs, a motor-driven door, a tethered crate and a moving platform.
    void joints() {
        BodyInterface &bi = sys.GetBodyInterfaceNoLock();
        Ref<CapsuleShape> limb = new CapsuleShape(0.18f, 0.08f);
        for (int r = 0; r < 4; ++r) {
            BodyID prev;
            for (int link = 0; link < 8; ++link) {
                const RVec3 at(-3.0 + r * 2.0, 0.6 + link * 0.4, 1.5 + (link & 1) * 0.05);
                BodyCreationSettings s(limb, at, Quat::sIdentity(), EMotionType::Dynamic, J6Layers::MOVING);
                const BodyID id = add(s, true);
                props.push_back(id);
                if (link > 0) {
                    Ref<SwingTwistConstraintSettings> st = new SwingTwistConstraintSettings();
                    st->mPosition1 = st->mPosition2 = at - RVec3(0.0, 0.2, 0.0);
                    st->mTwistAxis1 = st->mTwistAxis2 = Vec3::sAxisY();
                    st->mPlaneAxis1 = st->mPlaneAxis2 = Vec3::sAxisX();
                    st->mNormalHalfConeAngle = st->mPlaneHalfConeAngle = DegreesToRadians(35.0f);
                    st->mTwistMinAngle = DegreesToRadians(-25.0f), st->mTwistMaxAngle = DegreesToRadians(25.0f);
                    sys.AddConstraint(bi.CreateConstraint(st, prev, id));
                }
                prev = id;
            }
        }
        const BodyID leaf = box(RVec3(0.0, 1.0, -5.0), Vec3(0.6f, 0.95f, 0.05f), 30, true);
        HingeConstraintSettings h;
        h.mPoint1 = h.mPoint2 = RVec3(-0.6, 1.0, -5.0);
        h.mHingeAxis1 = h.mHingeAxis2 = Vec3::sAxisY(), h.mNormalAxis1 = h.mNormalAxis2 = Vec3::sAxisX();
        h.mMotorSettings = MotorSettings(2.0f, 1.0f);
        door = static_cast<HingeConstraint *>(h.Create(*body(ids[0]), *body(leaf)));
        door->SetMotorState(EMotorState::Velocity);
        sys.AddConstraint(door);
        const BodyID crate = box(RVec3(4.0, 2.0, -3.0), Vec3::sReplicate(0.3f), 15, true);
        props.push_back(crate);
        DistanceConstraintSettings d;
        d.mPoint1 = RVec3(4.0, 5.0, -3.0), d.mPoint2 = RVec3(4.0, 2.0, -3.0), d.mMaxDistance = 3.0f;
        sys.AddConstraint(d.Create(*body(ids[0]), *body(crate)));
        BodyCreationSettings p(new BoxShape(Vec3(1.5f, 0.1f, 1.5f)), RVec3(-4.0, 0.3, -4.0), Quat::sIdentity(), EMotionType::Kinematic, J6Layers::MOVING);
        platform = add(p, true);
    }
    Ref<CapsuleShape> cap;
    void character_shape() { cap = new CapsuleShape(0.6f, 0.35f); }
    void spawn(RVec3 at) {
        SpanCharacterSettings cvs;
        cvs.mShape = cap;
        chars.push_back(new CharacterVirtual(&cvs, at, Quat::sIdentity(), static_cast<uint64>(chars.size() + 1), &sys));
        if (!fits_span(*chars.back())) std::abort(); // see SpanCharacterSettings
    }
    void fighters(uint32_t n) {
        character_shape();
        for (uint32_t c = 0; c < n; ++c) {
            const float a = 6.2831853f * static_cast<float>(c) / static_cast<float>(n);
            const double r = cfg.scene == Scene::Collapse || cfg.scene == Scene::Crash ? 5.0 : 2.8 + (c % 3) * 1.1;
            spawn(RVec3(r * static_cast<double>(Cos(a)) + (cfg.scene == Scene::Crash ? 9.0 : 0.0), 1.0, r * static_cast<double>(Sin(a))));
        }
    }

    void kick(RVec3 from, double range, const std::vector<BodyID> &what, float speed) {
        BodyInterface &bi = sys.GetBodyInterfaceNoLock();
        for (BodyID id : what) {
            const Vec3 d(body(id)->GetPosition() - from);
            if (d.LengthSq() < static_cast<float>(range * range)) bi.AddImpulse(id, (d.NormalizedOr(Vec3::sAxisY()) + Vec3(0, 0.4f, 0)) * (speed / body(id)->GetMotionProperties()->GetInverseMass()));
        }
    }

    // A fracture: eight props go, twelve pieces come. Only a confirmed tick may do this.
    void fracture() {
        BodyInterface &bi = sys.GetBodyInterfaceNoLock();
        for (int k = 0; k < 8 && !props.empty(); ++k) { // the first props are loose boxes without a constraint
            const BodyID id = props.front();
            props.erase(props.begin());
            dyn.erase(std::find(dyn.begin(), dyn.end(), id));
            bi.RemoveBody(id);
            ids[id.GetIndex()] = BodyID();
            bi.DestroyBody(id);
        }
        for (int k = 0; k < 12; ++k) props.push_back(box(RVec3(-1.0 + (k % 4) * 0.5, 2.0 + (k / 4) * 0.5, 0.5), Vec3(0.2f, 0.15f, 0.2f), 10, true));
        publish();
    }
    void step(uint32_t t, const Input &in) {
        if (t == cfg.barrier) fracture();
        BodyInterface &bi = sys.GetBodyInterfaceNoLock();
        if (cfg.scene == Scene::Peak) {
            for (uint32_t k = t % 5u; k < 200; k += 5u) {
                const float side = ((k + t) & 8u) ? 1.0f : -1.0f;
                bi.AddImpulse(dyn[k], Vec3(60.0f * side, 90.0f, ((k & 4u) ? 45.0f : -45.0f)));
            }
        }
        if (cfg.scene == Scene::Pen) for (uint32_t k = t % cfg.stir; k < (cfg.push_far ? dyn.size() : cfg.crates); k += cfg.stir) { // a push wakes a body
            const float side = ((k + t) & 8u) ? 1.0f : -1.0f;
            bi.AddImpulse(dyn[k], Vec3(60.0f * side, 90.0f, ((k & 4u) ? 45.0f : -45.0f)));
        }
        for (size_t i = 0; i < plate.size(); ++i) { // telescopic bridge: neighbours slide over each other, tops flush
            const float d = (t / 30u) % 2u == 0u ? 1.0f : -1.0f;
            bi.SetLinearVelocity(plate[i], Vec3(((i / 10) & 1) ? 0.8f * d : -0.8f * d, 0.0f, (i & 1) ? 0.5f * d : -0.5f * d));
        }
        for (size_t i = 0; i < bolt.size(); ++i) if ((t + 7 * i) % 24 == 0) { // back above a seam, then straight down or along a row of crates
            const uint64_t h = mix64(t * 977 + i);
            const RVec3 at(-7.0 + 2.0 * static_cast<double>(h % 14) + 0.5 * static_cast<double>(h >> 8 & 1), (h >> 9 & 1) ? 2.5 : 0.85, -2.0 + 0.5 * static_cast<double>(h >> 12 & 7));
            bi.SetPosition(bolt[i], at, EActivation::Activate);
            bi.SetLinearVelocity(bolt[i], ((h >> 9 & 1) ? Vec3(in.mx[i % 4] / 127.0f, -1.0f, 0.0f) : Vec3((h >> 10 & 1) ? 1.0f : -1.0f, 0.0f, in.mz[i % 4] / 127.0f)) * 50.0f);
        }
        if (!bolt.empty()) for (size_t i = 0; i < props.size(); ++i) if ((t + 5 * i) % 30 == 0) bi.SetLinearVelocity(props[i], Vec3(0.0f, 1.0f, (body(props[i])->GetPosition().GetZ() > 0.0 ? -14.0f : 14.0f)));
        for (size_t i = 0; i < bullet.size(); ++i) if ((t + 11 * i) % 40 == 0) { // fired along the aim of a player
            const float x = in.mx[i % 4] / 127.0f, z = in.mz[i % 4] / 127.0f;
            bi.SetLinearVelocity(bullet[i], Vec3(x, 0.05f, z).NormalizedOr(Vec3::sAxisX()) * 60.0f);
        }
        if (cfg.toggle && t % 5 == 0) for (BodyID id : far) { // the player decides
            name_sleeper(id);
            body(id)->SetAllowSleeping(in.mx[1] > 0);
        }
        for (uint32_t p = 0; p < 4; ++p) {
            if (in.press[p] == 0) continue;
            kick(chars[p]->GetPosition(), 2.5, props, 4.0f);
            if (cfg.scene == Scene::FightCollapse) kick(chars[p]->GetPosition(), 1.6, rubble, 1.5f);
            write_game(1, game[1] + 1);
            if (p < 2 && cfg.wake_far != 0) { // 1: all wake in one tick, n > 1: the first n
                for (size_t i = 0; i < (cfg.wake_far == 1 ? far.size() : std::min<size_t>(cfg.wake_far, far.size())); ++i) bi.AddImpulse(far[i], Vec3(0, 40.0f, 0));
            }
        }
        if (cfg.teleport != 0 && t % 7 == 0 && !far.empty()) {
            const BodyID id = far[t / 7 % far.size()];
            if (!body(id)->IsActive()) {
                name_sleeper(id); // also before the call that wakes it: Jolt writes the new pose first and then reports the wake
                const RVec3 at = body(id)->GetPosition() + RVec3(0.0, 0.0, 0.05);
                if (cfg.teleport == 1) bi.SetPosition(id, at, EActivation::DontActivate);
                else bi.SetPositionAndRotation(id, at, body(id)->GetRotation(), EActivation::Activate);
            }
        }
        if (door != nullptr) door->SetTargetAngularVelocity((t / 50u) % 2u == 0u ? 1.5f : -1.5f);
        if (cfg.scene == Scene::Joints) bi.SetLinearVelocity(platform, Vec3(0.0f, (t / 45u) % 2u == 0u ? 0.4f : -0.4f, 0.6f * ((t / 90u) % 2u == 0u ? 1.0f : -1.0f)));
        if (vehicle != nullptr) static_cast<WheeledVehicleController *>(vehicle->GetController())->SetDriverInput(0.8f, in.mx[1] / 127.0f, t > 90 ? 0.6f : 0.0f, 0.0f);
        for (uint32_t c = 0; c < chars.size(); ++c) {
            Vec3 v;
            if (c < 4) v = Vec3(in.mx[c] / 127.0f, 0, in.mz[c] / 127.0f) * 4.0f;
            else if (cfg.scene == Scene::Peak) v = Vec3((t / 40u) % 2u == 0u ? 1.2f : -1.2f, 0, 0.2f * static_cast<float>(c));
            else { // chase the player c % 4, stop at 1.2 m, kick a prop every 1.5 s
                const Vec3 d(chars[c % 4]->GetPosition() - chars[c]->GetPosition());
                v = d.LengthSq() > 1.44f ? Vec3(d.GetX(), 0, d.GetZ()).NormalizedOr(Vec3::sZero()) * 3.0f : Vec3::sZero();
                if ((t + 37 * c) % 90 == 0) kick(chars[c]->GetPosition(), 1.5, props, 3.0f);
            }
            extended_update(*chars[c], v + Vec3(0, -1.0f, 0), layers, temp);
        }
        if (sys.Update(1.0f / 60.0f, 1, &temp, jobs.get()) != EPhysicsUpdateError::None) ++errors;
        rest_rule();
        settle_slept();
        uint64_t h = mix64(t + 1);
        // A negative number has no unsigned value in C++, so west of the origin counts as 0
        for (size_t c = 0; c < 4; ++c) h = mix64(h ^ static_cast<uint64_t>(std::max(0.0, static_cast<double>(chars[c]->GetPosition().GetX()) * 4096.0)));
        const uint32_t gw = cfg.log_records != 0 && t % 40 == 20 ? cfg.log_records : game_writes;
        for (uint32_t k = 0; k < gw; ++k) {
            h = mix64(h + k);
            const uint32_t i = 16 + static_cast<uint32_t>(h % (4096 - 16));
            write_game(i, game[i] * 31u + static_cast<uint32_t>(h >> 32));
        }
    }
    void rest_rule() { // D8: ten quiet steps of the whole rubble island, then all of it sleeps
        if (rubble.empty()) return;
        bool quiet = true, any = false;
        for (BodyID id : rubble) {
            const Body *b = body(id);
            any = any || b->IsActive();
            quiet = quiet && b->GetLinearVelocity().LengthSq() < 0.0004f && b->GetAngularVelocity().LengthSq() < 0.0025f;
        }
        const uint32_t n = any && quiet ? game[0] + 1 : 0;
        if (n != game[0]) write_game(0, n);
        if (n >= 10) {
            sys.GetBodyInterfaceNoLock().DeactivateBodies(rubble.data(), static_cast<int>(rubble.size()));
            write_game(0, 0);
        }
    }

    FlatMemoryStateRecorder all{1u << 21};
    uint64_t hash() {
        all.Clear();
        sys.SaveState(all, EStateRecorderState::All);
        for (const auto &c : chars) c->SaveState(all);
        all.WriteBytes(game.data(), game.size() * 4); // the stock state, the characters and the gameplay words
        if (all.failed) std::abort();
        uint64_t h = 0x9E3779B97F4A7C15ULL ^ all.size, x = 0;
        size_t i = 0;
        for (; i + 8 <= all.size; i += 8) std::memcpy(&x, all.buf.data + i, 8), h = (h ^ x) * 0x9FB21C651E98DF25ULL, h ^= h >> 29;
        x = 0;
        std::memcpy(&x, all.buf.data + i, all.size - i);
        return mix64(h ^ x);
    }
};

} // namespace sapphire::jolt_v2
