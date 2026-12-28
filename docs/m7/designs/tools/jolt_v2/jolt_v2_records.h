// Sapphire Engine M7 — jolt_v2: the Jolt side of the character records, and small helpers that J6, the scenes
// and the sessions share.
#pragma once

#include "jolt_v2_common.h"
#include "jolt_v2_points.h"

#include <Jolt/Physics/Character/CharacterVirtual.h>
#include <Jolt/Physics/Collision/BroadPhase/BroadPhaseLayer.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/StateRecorder.h>
#include <Jolt/Physics/StateRecorderImpl.h>
#include <Jolt/Physics/Vehicle/VehicleConstraint.h>

namespace sapphire::jolt_v2 {

using namespace JPH; // the file is included by the Jolt sources of this kit only

namespace J6Layers {
static constexpr ObjectLayer STATIC = 0;
static constexpr ObjectLayer MOVING = 1;
} // namespace J6Layers

struct J6LayerTable final : BroadPhaseLayerInterface, ObjectVsBroadPhaseLayerFilter, ObjectLayerPairFilter {
    uint GetNumBroadPhaseLayers() const override { return 2; }
    BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer layer) const override {
        return layer == J6Layers::STATIC ? BroadPhaseLayer(0) : BroadPhaseLayer(1);
    }
    bool ShouldCollide(ObjectLayer a, BroadPhaseLayer b) const override {
        return a == J6Layers::STATIC ? (b == BroadPhaseLayer(1)) : true;
    }
    bool ShouldCollide(ObjectLayer a, ObjectLayer b) const override {
        return !(a == J6Layers::STATIC && b == J6Layers::STATIC);
    }
};

// StateRecorder over memory that somebody else owns. It never grows: a write past the end sets IsFailed(),
// and the capture that sees the flag is refused.
class SpanStateRecorder : public StateRecorder {
public:
    Span<uint8_t> buf;
    size_t size = 0;
    size_t read_pos = 0;
    bool failed = false;

    explicit SpanStateRecorder(Span<uint8_t> memory) : buf(memory) {}

    void Clear() {
        size = read_pos = 0;
        failed = false;
    }
    void Rewind() { read_pos = 0; }
    void WriteBytes(const void *inData, size_t inNumBytes) override {
        if (inNumBytes > buf.size - size) {
            failed = true;
            return;
        }
        std::memcpy(buf.data + size, inData, inNumBytes);
        size += inNumBytes;
    }
    void ReadBytes(void *outData, size_t inNumBytes) override {
        if (inNumBytes > size - read_pos) {
            failed = true;
            std::memset(outData, 0, inNumBytes);
            return;
        }
        std::memcpy(outData, buf.data + read_pos, inNumBytes);
        read_pos += inNumBytes;
    }
    bool IsEOF() const override { return failed; }
    bool IsFailed() const override { return failed; }
    bool all_read() const { return !failed && read_pos == size; }
};
// The same with its own memory, for tests and for scenes.
struct OwnedBytes {
    std::vector<uint8_t> memory;
};
struct FlatMemoryStateRecorder final : private OwnedBytes, SpanStateRecorder {
    explicit FlatMemoryStateRecorder(size_t capacity) : OwnedBytes{std::vector<uint8_t>(capacity)}, SpanStateRecorder({memory.data(), capacity}) {}
    FlatMemoryStateRecorder(const FlatMemoryStateRecorder &) = delete;
    FlatMemoryStateRecorder &operator=(const FlatMemoryStateRecorder &) = delete;
};

// Jolt's Wheel has no initial value for its contact position, normal and lateral axis, and SaveState writes them from the
// first tick on. Until the wheel touches something the saved state then holds what the memory held before, which
// differs between two peers. Call this once for each new vehicle: it sets the three to zero and keeps the rest.
inline void clear_new_wheels(VehicleConstraint &vehicle) {
    struct Recorder final : private OwnedBytes, SpanStateRecorder {
        explicit Recorder(size_t capacity) : OwnedBytes{std::vector<uint8_t>(capacity)}, SpanStateRecorder({memory.data(), capacity}) {}
        void WriteBytes(const void *inData, size_t inNumBytes) override {
            if (inNumBytes == 3 * sizeof(double)) fields = 3; // the contact position, the only f64 vector here; the two axes follow it
            const size_t at = size;
            SpanStateRecorder::WriteBytes(inData, inNumBytes);
            if (fields != 0 && !failed) std::memset(buf.data + at, 0, inNumBytes), --fields, ++cleared;
        }
        uint32_t fields = 0, cleared = 0;
    } rec(1024 * vehicle.GetWheels().size() + 4096);
    vehicle.SaveState(rec);
    if (rec.failed || rec.cleared != 3 * vehicle.GetWheels().size()) std::abort();
    vehicle.RestoreState(rec);
    if (!rec.all_read()) std::abort();
}

// Jolt's CharacterVirtual::SaveState stream to and from the A3 records. The order below is
// CharacterBase (ground state, body, sub-shape, position, normal, velocity), then CharacterVirtual
// (position, rotation, velocity, last delta time, max-hits flag, contacts that had a collision).
// A contact is its key first (body, character, sub-shape), then position, velocity, both normals,
// distance, fraction, motion type and the four flags sensor, had collision, discarded, can push
// (CharacterVirtual.cpp, CharacterContact::SaveState, 5.7.0).
// Typed reads take each size from Jolt, and the capture fails when the stream is not used up exactly.
// Neither this nor byte equality after a restore shows a wrong order that read and write share, such as
// distance and fraction swapped in both. CharacterAudit therefore compares each record with the getters
// and GetActiveContacts() of the controller.
// The stock stream has no back-facing flag and no contact order; order is the position in the
// stream, and flag bit 4 stays 0 until CharacterVirtual is patched.
inline bool read_character(const CharacterVirtual &ch, SpanStateRecorder &rec, CharImage &out) {
    std::memset(&out, 0, sizeof(out));
    rec.Clear();
    ch.SaveState(rec);
    rec.Rewind();
    CharVirtualState120 &s = out.state;
    CharacterBase::EGroundState ground_state{};
    BodyID ground_body;
    SubShapeID ground_sub;
    RVec3 ground_pos, pos;
    Vec3 ground_normal, ground_vel, vel;
    Quat rot;
    bool max_hits = false;
    uint32 contacts = 0;
    rec.Read(ground_state);
    rec.Read(ground_body);
    rec.Read(ground_sub);
    rec.Read(ground_pos);
    rec.Read(ground_normal);
    rec.Read(ground_vel);
    rec.Read(pos);
    rec.Read(rot);
    rec.Read(vel);
    rec.Read(s.last_dt_f32);
    rec.Read(max_hits);
    rec.Read(contacts);
    if (rec.failed || contacts > out.contacts.size()) return false;
    const auto put_d = [](double (&d)[3], RVec3Arg v) { d[0] = v.GetX(), d[1] = v.GetY(), d[2] = v.GetZ(); };
    const auto put_f = [](float (&d)[3], Vec3Arg v) { d[0] = v.GetX(), d[1] = v.GetY(), d[2] = v.GetZ(); };
    put_d(s.pos_f64, pos);
    put_d(s.ground_pos_f64, ground_pos);
    s.rot_f32[0] = rot.GetX(), s.rot_f32[1] = rot.GetY(), s.rot_f32[2] = rot.GetZ(), s.rot_f32[3] = rot.GetW();
    put_f(s.vel_f32, vel);
    put_f(s.ground_normal_f32, ground_normal);
    put_f(s.ground_vel_f32, ground_vel);
    s.ground_body_id = ground_body.GetIndexAndSequenceNumber();
    s.ground_sub_shape_id = ground_sub.GetValue();
    s.ground_state = static_cast<uint8_t>(ground_state);
    // The ground has no body and yet is not air: the character stands on, or touches, a peer.
    s.ground_source = !ground_body.IsInvalid() ? 1u : ground_state != CharacterBase::EGroundState::InAir ? 2u : 0u;
    s.flags = static_cast<uint8_t>((max_hits ? 1u : 0u) | (ch.IsSupported() ? 2u : 0u));
    s.contact_count = static_cast<uint8_t>(contacts);
    s.shape_variant = static_cast<uint16_t>(ch.GetUserData() & 0xFFFFu);
    for (uint32 k = 0; k < contacts; ++k) {
        CharVirtualContact88 &q = out.contacts[k];
        RVec3 cpos;
        Vec3 linear, contact_normal, surface_normal;
        BodyID body;
        CharacterID character;
        SubShapeID sub;
        EMotionType motion{};
        bool sensor = false, had = false, discarded = false, can_push = false;
        rec.Read(body);
        rec.Read(character);
        rec.Read(sub);
        rec.Read(cpos);
        rec.Read(linear);
        rec.Read(contact_normal);
        rec.Read(surface_normal);
        rec.Read(q.distance_f32);
        rec.Read(q.fraction_f32);
        rec.Read(motion);
        rec.Read(sensor);
        rec.Read(had);
        rec.Read(discarded);
        rec.Read(can_push);
        put_d(q.pos_f64, cpos);
        put_f(q.linear_vel_f32, linear);
        put_f(q.contact_normal_f32, contact_normal);
        put_f(q.surface_normal_f32, surface_normal);
        q.body_b = body.GetIndexAndSequenceNumber();
        q.character_id_b = character.GetValue();
        q.sub_shape_b = sub.GetValue();
        q.motion_type_b = static_cast<uint8_t>(motion);
        q.flags = static_cast<uint8_t>((sensor ? 1u : 0u) | (had ? 2u : 0u) | (discarded ? 4u : 0u) | (can_push ? 8u : 0u));
        q.order = static_cast<uint16_t>(k);
    }
    return rec.all_read();
}

inline bool write_character(CharacterVirtual &ch, SpanStateRecorder &rec, const CharImage &in) {
    const CharVirtualState120 &s = in.state;
    const auto get_d = [](const double (&d)[3]) { return RVec3(d[0], d[1], d[2]); };
    const auto get_f = [](const float (&d)[3]) { return Vec3(d[0], d[1], d[2]); };
    const auto sub_shape = [](uint32_t v) {
        SubShapeID id;
        id.SetValue(v);
        return id;
    };
    rec.Clear();
    rec.Write(static_cast<CharacterBase::EGroundState>(s.ground_state));
    rec.Write(BodyID(s.ground_body_id));
    rec.Write(sub_shape(s.ground_sub_shape_id));
    rec.Write(get_d(s.ground_pos_f64));
    rec.Write(get_f(s.ground_normal_f32));
    rec.Write(get_f(s.ground_vel_f32));
    rec.Write(get_d(s.pos_f64));
    rec.Write(Quat(s.rot_f32[0], s.rot_f32[1], s.rot_f32[2], s.rot_f32[3]));
    rec.Write(get_f(s.vel_f32));
    rec.Write(s.last_dt_f32);
    rec.Write((s.flags & 1u) != 0);
    rec.Write(static_cast<uint32>(s.contact_count));
    for (size_t k = 0; k < s.contact_count; ++k) {
        const CharVirtualContact88 &q = in.contacts[k];
        rec.Write(BodyID(q.body_b));
        rec.Write(CharacterID(q.character_id_b));
        rec.Write(sub_shape(q.sub_shape_b));
        rec.Write(get_d(q.pos_f64));
        rec.Write(get_f(q.linear_vel_f32));
        rec.Write(get_f(q.contact_normal_f32));
        rec.Write(get_f(q.surface_normal_f32));
        rec.Write(q.distance_f32);
        rec.Write(q.fraction_f32);
        rec.Write(static_cast<EMotionType>(q.motion_type_b));
        rec.Write((q.flags & 1u) != 0);
        rec.Write((q.flags & 2u) != 0);
        rec.Write((q.flags & 4u) != 0);
        rec.Write((q.flags & 8u) != 0);
    }
    if (rec.failed) return false;
    rec.Rewind();
    ch.RestoreState(rec);
    ch.SetUserData(s.shape_variant);
    return rec.all_read();
}

inline bool same_bytes(const void *a, const void *b, size_t n) { return std::memcmp(a, b, n) == 0; }
inline bool same_d(const double (&d)[3], RVec3Arg v) {
    const double w[3] = {v.GetX(), v.GetY(), v.GetZ()};
    return same_bytes(d, w, sizeof(w));
}
inline bool same_f(const float (&d)[3], Vec3Arg v) {
    const float w[3] = {v.GetX(), v.GetY(), v.GetZ()};
    return same_bytes(d, w, sizeof(w));
}

// The record against the controller itself, bit for bit: the getters and GetActiveContacts(), which
// do not go through SaveState. Jolt saves the contacts that had a collision, in list order. The last
// delta time has no getter; the audit below compares it as saved bytes.
inline bool record_matches_controller(const CharImage &in, const CharacterVirtual &ch) {
    const CharVirtualState120 &s = in.state;
    const Quat q = ch.GetRotation();
    const float rot[4] = {q.GetX(), q.GetY(), q.GetZ(), q.GetW()};
    bool ok = same_d(s.pos_f64, ch.GetPosition()) && same_bytes(s.rot_f32, rot, sizeof(rot)) && same_f(s.vel_f32, ch.GetLinearVelocity()) &&
              same_d(s.ground_pos_f64, ch.GetGroundPosition()) && same_f(s.ground_normal_f32, ch.GetGroundNormal()) &&
              same_f(s.ground_vel_f32, ch.GetGroundVelocity()) && s.ground_body_id == ch.GetGroundBodyID().GetIndexAndSequenceNumber() &&
              s.ground_sub_shape_id == ch.GetGroundSubShapeID().GetValue() && s.ground_state == static_cast<uint8_t>(ch.GetGroundState()) &&
              ((s.flags & 1u) != 0) == ch.GetMaxHitsExceeded() && ((s.flags & 2u) != 0) == ch.IsSupported() &&
              s.shape_variant == static_cast<uint16_t>(ch.GetUserData());
    size_t k = 0;
    for (const CharacterContact &c : ch.GetActiveContacts()) {
        if (!c.mHadCollision) continue;
        if (k == s.contact_count) return false;
        const CharVirtualContact88 &r = in.contacts[k];
        const uint8_t flags = static_cast<uint8_t>((c.mIsSensorB ? 1u : 0u) | 2u | (c.mWasDiscarded ? 4u : 0u) | (c.mCanPushCharacter ? 8u : 0u));
        ok = ok && same_d(r.pos_f64, c.mPosition) && same_f(r.linear_vel_f32, c.mLinearVelocity) && same_f(r.contact_normal_f32, c.mContactNormal) &&
             same_f(r.surface_normal_f32, c.mSurfaceNormal) && same_bytes(&r.distance_f32, &c.mDistance, 4) && same_bytes(&r.fraction_f32, &c.mFraction, 4) &&
             r.body_b == c.mBodyB.GetIndexAndSequenceNumber() && r.character_id_b == c.mCharacterIDB.GetValue() && r.sub_shape_b == c.mSubShapeIDB.GetValue() &&
             r.motion_type_b == static_cast<uint8_t>(c.mMotionTypeB) && r.flags == flags && r.order == k;
        ++k;
    }
    return ok && k == s.contact_count;
}

// Checks read_character and write_character on every character it is shown: the record equals the
// controller, and a second controller restored from the record equals the record and saves the same
// bytes. It also notes which saved fields took more than one value. A field that never changes could
// be lost unseen, so J6 fails while one is missing.
class CharacterAudit {
public:
    uint32_t records = 0;
    bool ok = true;
    bool swap_seen = false; // control: distance and fraction swapped in a record

    void check(const std::vector<Ref<CharacterVirtual>> &chars, const PhysicsSystem &sys) {
        SpanCharacterSettings cvs;
        cvs.mID = CharacterID(0x7FFFFFFFu);
        cvs.mShape = new SphereShape(0.5f);
        Ref<CharacterVirtual> twin = new CharacterVirtual(&cvs, RVec3::sZero(), Quat::sIdentity(), 0, const_cast<PhysicsSystem *>(&sys));
        for (const auto &ch : chars) {
            CharImage image;
            StateRecorderImpl a, b;
            const bool read = read_character(*ch, rec, image) && record_matches_controller(image, *ch);
            if (!fits_span(*ch)) {
                if (ok) std::fprintf(stderr, "J6: a character may keep %u hits, more than the lane span allows\n", ch->GetMaxNumHits());
                ok = false;
            }
            const bool wrote = read && write_character(*twin, rec, image) && record_matches_controller(image, *twin);
            ch->SaveState(a);
            twin->SaveState(b);
            if (!wrote || a.GetData() != b.GetData()) {
                if (ok) std::fprintf(stderr, "J6: record %u: a character differs from %s\n", records, read ? "its restored twin" : "its record");
                ok = false;
            }
            ++records;
            for (uint32_t k = 0; k < image.state.contact_count; ++k) {
                CharImage swapped = image;
                std::swap(swapped.contacts[k].distance_f32, swapped.contacts[k].fraction_f32);
                swap_seen = swap_seen || !record_matches_controller(swapped, *ch);
            }
            note(image);
        }
    }

    // One bit per field that held the same value in every record: the state fields in the order of
    // CharVirtualState120, then the contact fields, then five flags. 0 means that all were exercised.
    uint32_t missing() const {
        uint32_t bits = 0;
        for (size_t f = 0; f < kFields; ++f) bits |= changed[f] ? 0u : 1u << f;
        return bits;
    }

private:
    // Fields that Jolt saves. "Had collision" is not here: Jolt saves only contacts that had one.
    static constexpr size_t kFields = 27;
    FlatMemoryStateRecorder rec{1u << 16};
    std::array<std::array<uint8_t, 24>, kFields> first{};
    std::array<bool, kFields> seen{}, changed{};

    void field(size_t f, const void *data, size_t n) {
        if (!seen[f]) std::memcpy(first[f].data(), data, n);
        changed[f] = changed[f] || (seen[f] && !same_bytes(first[f].data(), data, n));
        seen[f] = true;
    }
    void note(const CharImage &in) {
        const CharVirtualState120 &s = in.state;
        size_t f = 0;
        const auto add = [&](const auto &v) { field(f++, &v, sizeof(v)); };
        const auto bit = [&](bool v) { field(f++, &v, 1); };
        add(s.pos_f64), add(s.ground_pos_f64), add(s.rot_f32), add(s.vel_f32), add(s.ground_normal_f32), add(s.ground_vel_f32);
        add(s.last_dt_f32), add(s.ground_body_id), add(s.ground_sub_shape_id), add(s.ground_state);
        bit((s.flags & 1u) != 0);
        add(s.contact_count);
        const size_t contact_fields = f;
        for (uint32_t k = 0; k < s.contact_count; ++k) {
            const CharVirtualContact88 &c = in.contacts[k];
            f = contact_fields;
            add(c.pos_f64), add(c.linear_vel_f32), add(c.contact_normal_f32), add(c.surface_normal_f32), add(c.distance_f32), add(c.fraction_f32);
            add(c.body_b), add(c.character_id_b), add(c.sub_shape_b), add(c.motion_type_b);
            bit((c.flags & 1u) != 0);                             // sensor
            bit((c.flags & 4u) != 0);                             // discarded
            bit((c.flags & 8u) != 0);                             // can push
            bit(((c.flags & 1u) != 0) != ((c.flags & 4u) != 0)); // sensor and discarded are two bits
            bit(((c.flags & 4u) != 0) != ((c.flags & 8u) != 0)); // and so are discarded and can push
        }
    }
};

inline void extended_update(CharacterVirtual &ch, Vec3Arg velocity, const J6LayerTable &layers, TempAllocator &temp, float dt = 1.0f / 60.0f) {
    DefaultBroadPhaseLayerFilter bpf(layers, J6Layers::MOVING);
    DefaultObjectLayerFilter olf(layers, J6Layers::MOVING);
    CharacterVirtual::ExtendedUpdateSettings ext;
    ch.SetLinearVelocity(velocity);
    ch.ExtendedUpdate(dt, Vec3(0.0f, -9.81f, 0.0f), ext, bpf, olf, BodyFilter(), ShapeFilter(), temp);
}

} // namespace sapphire::jolt_v2
