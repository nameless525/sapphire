// Sapphire Engine M7 — jolt_v2: SapphirePhysicsDeltaRecorder (D40, DeltaSnapshotV2 format 3) over Jolt 5.7.0.
//
// The recorder takes restore points of a PhysicsSystem and its CharacterVirtual list, and goes back to one. It
// allocates nothing: the session leases the restore image, the two parts of the pool and the phase overlay when it
// opens. Jolt itself allocates short arrays inside SaveState and RestoreState; those requests go through
// JPH::Allocate and are the lane's business.
//
// Order of calls, on the thread that owns the world and only between two steps:
//   confirm(C)                       every tick up to C is final
//   rewind(b - 1)                    the first wrong input was in tick b; returns the point c, then run c + 1 .. again
//   per predicted tick:              rebase(E) when E = C, else try_point(E, limit); then admit()
//   begin_tick, the step, end_tick   the step writes gameplay words through UndoLog
// on_wake() is the one call from inside a step: Jolt makes it from any worker, under its activation lock.
//
// What the world must do (D40 "Restore points" and "Facts about saved Jolt state"):
//   - a new world restores a 17 B Global stream (previous step time and gravity), see prime_global_state;
//   - ResetSleepTimer for every body that fell asleep in a step and still exists;
//   - call on_wake for a sleeping body before gameplay moves it, or changes its allow_sleeping;
//   - run a tick that adds or removes a body or a constraint with E = C, and drop the image.
#pragma once

#include "jolt_v2_records.h"

#include <Jolt/Physics/Body/Body.h>
#include <Jolt/Physics/Body/BodyLockInterface.h>
#include <Jolt/Physics/Collision/Shape/Shape.h>
#include <Jolt/Physics/Constraints/Constraint.h>

namespace sapphire::jolt_v2 {

// What the recorder sees of a world. The owner keeps it up to date; nothing in it changes inside a window except the
// state behind the pointers.
struct RecordedWorld {
    PhysicsSystem *system = nullptr;
    Span<const BodyID> bodies;                  // by body index; an invalid ID where no body lives
    size_t movers = 0;                          // live bodies that are not static
    Span<const Ref<CharacterVirtual>> characters;
    Span<const Ref<Constraint>> constraints;    // PhysicsSystem::GetConstraints(), taken again when one is added or removed
    Span<uint32_t> game;                        // gameplay words that UndoLog writes
};

// A write into memory that only counts, to learn how many bytes a constraint saves.
class CountingStateRecorder final : public StateRecorder {
public:
    size_t size = 0;
    void WriteBytes(const void *, size_t n) override { size += n; }
    void ReadBytes(void *out, size_t n) override { std::memset(out, 0, n), failed = true; }
    bool IsEOF() const override { return failed; }
    bool IsFailed() const override { return failed; }

private:
    bool failed = false;
};

// A new world has a previous step time of 0, and its first step then drops the stored impulses. A rollback to its first
// tick must not see that, so every world starts with the constant part of the session.
inline bool prime_global_state(PhysicsSystem &sys, float tick_dt) {
    std::array<uint8_t, 32> memory;
    SpanStateRecorder rec({memory.data(), memory.size()});
    rec.Write(EStateRecorderState::Global);
    rec.Write(tick_dt);
    rec.Write(sys.GetGravity());
    rec.Rewind();
    return rec.size == 17 && sys.RestoreState(rec) && rec.all_read();
}

// Reads a world into a WorkImage and writes one back.
class WorldPort {
public:
    explicit WorldPort(const RecordedWorld &world) : w(world) {}

    const Body *body(BodyID id) const { return w.system->GetBodyLockInterfaceNoLock().TryGetBody(id); }
    // The live body in a slot that can move, or nullptr.
    const Body *mover(uint32_t slot) const {
        if (slot >= w.bodies.size || w.bodies[slot].IsInvalid()) return nullptr;
        const Body *b = body(w.bodies[slot]);
        return b != nullptr && !b->IsStatic() && b->IsInBroadPhase() ? b : nullptr;
    }
    // False when a force or torque is pending.
    bool read_row(const Body &b, uint8_t *out) const {
        std::array<uint8_t, kSavedBodyBytes> saved;
        SpanStateRecorder rec({saved.data(), saved.size()});
        w.system->SaveBodyState(b, rec);
        return !rec.failed && rec.size == kSavedBodyBytes && row_from_saved(saved.data(), out);
    }
    static void read_pose(const Body &b, uint8_t *out) {
        const RVec3 p = b.GetCenterOfMassPosition();
        const Quat q = b.GetRotation();
        const double d[3] = {p.GetX(), p.GetY(), p.GetZ()};
        const float f[4] = {q.GetX(), q.GetY(), q.GetZ(), q.GetW()};
        std::memcpy(out, d, 24);
        std::memcpy(out + 24, f, 16);
    }
    // The 144 B of a body that sleeps in the given pose: no velocity and a freshly reset sleep test.
    bool sleeping_row(uint16_t slot, const uint8_t *pose, bool allow_sleeping, uint8_t *out) const {
        const Body *b = mover(slot);
        if (b == nullptr) return false;
        std::memset(out, 0, kRowBytes);
        std::memcpy(out, pose, kPoseBytes);
        std::memcpy(out + 64, pose, 24);
        double p[3];
        float q[4];
        std::memcpy(p, pose, 24);
        std::memcpy(q, pose + 24, 16);
        const RVec3 pos(p[0], p[1], p[2]);
        const Mat44 rot = Mat44::sRotation(Quat(q[0], q[1], q[2], q[3]));
        const Vec3 e = b->GetShape()->GetLocalBounds().GetExtent();
        const int low = e.GetLowestComponentIndex();
        size_t at = 88 + 16;
        for (uint i = 0; i < 3; ++i) { // as Body::GetSleepTestPoints: the first sphere lies at the body itself
            if (static_cast<int>(i) == low) continue;
            const RVec3 point = pos + e[i] * rot.GetColumn3(i);
            Float3 f;
            Vec3(point - pos).StoreFloat3(&f);
            std::memcpy(out + at, &f, 12);
            at += 16;
        }
        out[140] = allow_sleeping ? 1 : 0;
        return true;
    }
    // Bytes of the constraint stream. It depends only on the list of constraints.
    size_t constraint_bytes() const {
        size_t n = 5;
        for (size_t i = 0; i < w.constraints.size; ++i) n += 4 + saved_bytes(*w.constraints[i]);
        return n;
    }
    // Both streams and the characters. The rows are in `img` already.
    bool read_streams(WorkImage &img) const {
        SpanStateRecorder contacts(img.contact_space());
        w.system->SaveState(contacts, EStateRecorderState::Contacts);
        if (contacts.failed) return false;
        img.keep_contacts(contacts.size);
        SpanStateRecorder constraints(img.constraints);
        w.system->SaveState(constraints, EStateRecorderState::Constraints);
        if (constraints.failed || w.characters.size > img.max_characters()) return false;
        img.constraints_n = constraints.size;
        img.char_count = w.characters.size;
        std::array<uint8_t, kCharacterStream> memory;
        SpanStateRecorder rec({memory.data(), memory.size()});
        for (size_t c = 0; c < w.characters.size; ++c) {
            if (!read_character(*w.characters[c], rec, img.character(c))) return false;
        }
        return true;
    }
    bool read_awake(WorkImage &img) const {
        img.clear_rows();
        const uint32_t n = w.system->GetNumActiveBodies(EBodyType::RigidBody);
        const BodyID *a = w.system->GetActiveBodiesUnsafe(EBodyType::RigidBody);
        for (uint32_t i = 0; i < n; ++i) {
            const Body *b = body(a[i]);
            uint8_t *r = img.add_row(a[i].GetIndex());
            if (r == nullptr || b == nullptr || !read_row(*b, r)) return false;
        }
        return read_streams(img);
    }
    // Jolt loops over the counts in these streams and trusts them, so walk both to their last byte first.
    // Contacts: ascending pairs of live bodies, 1 to 4 points in a manifold, then the keys of continuous collision.
    bool contacts_whole(Span<const uint8_t> c) const {
        ContactPairs p(c.data, c.size);
        if (p.bad || c[0] != static_cast<uint8_t>(EStateRecorderState::Contacts)) return false;
        for (uint64_t last = 0; p.left != 0;) {
            const size_t n = p.length();
            if (n == 0 || p.key() <= last || !lives(p.body_a()) || !lives(p.body_b())) return false;
            for (size_t at = p.pos + 36; at != p.pos + n;) {
                uint16_t points;
                std::memcpy(&points, p.data + at + 16, 2);
                if (points == 0 || points > 4) return false;
                at += 42 + static_cast<size_t>(points) * 28;
            }
            last = p.key();
            p.next(n);
        }
        uint32_t keys;
        if (p.size - p.pos < 4) return false;
        std::memcpy(&keys, p.data + p.pos, 4);
        return p.size - p.pos - 4 == static_cast<uint64_t>(keys) * 16;
    }
    // Constraints: every live one, in order, each with the length that it saves now.
    bool constraints_whole(Span<const uint8_t> c) const {
        const auto word = [&](size_t at) {
            uint32_t x;
            std::memcpy(&x, c.data + at, 4);
            return x;
        };
        if (c.size < 5 || c[0] != static_cast<uint8_t>(EStateRecorderState::Constraints) || word(1) != w.constraints.size) return false;
        size_t at = 5;
        for (size_t i = 0; i < w.constraints.size; ++i) {
            if (c.size - at < 4 || word(at) != i) return false;
            const size_t n = saved_bytes(*w.constraints[i]);
            if (c.size - at - 4 < n) return false;
            at += 4 + n;
        }
        return at == c.size;
    }
    // Everything that write() relies on. It touches nothing.
    bool can_write(const WorkImage &img) const {
        for (size_t i = 0; i < img.count; ++i) {
            if (mover(img.slot(i)) == nullptr) return false;
        }
        for (size_t c = 0; c < img.char_count; ++c) {
            if (check_character(img.character(c)) != RecordStatus::Ok) return false;
        }
        return img.char_count == w.characters.size && contacts_whole(img.contacts()) && constraints_whole({img.constraints.data, img.constraints_n});
    }
    // Writes the world once. After can_write() Jolt has no reason to refuse; false then means a damaged world.
    bool write(const WorkImage &img) const {
        ImageStream stream(w, img);
        stream.SetIsLastPart(true);
        if (!w.system->RestoreState(stream) || !stream.all_read()) return false;
        std::array<uint8_t, kCharacterStream> memory;
        SpanStateRecorder rec({memory.data(), memory.size()});
        for (size_t c = 0; c < w.characters.size; ++c) {
            if (!write_character(*w.characters[c], rec, img.character(c))) return false;
        }
        return true;
    }

private:
    const RecordedWorld &w;
    static constexpr size_t kCharacterStream = 4096; // Jolt's bytes of a character with 16 contacts fit twice

    static size_t saved_bytes(const Constraint &c) {
        CountingStateRecorder count;
        c.SaveState(count);
        return count.size;
    }
    bool lives(uint32_t id) const {
        const uint32_t slot = id & BodyID::cMaxBodyIndex;
        return slot < w.bodies.size && w.bodies[slot].GetIndexAndSequenceNumber() == id && body(w.bodies[slot]) != nullptr;
    }

    // An image as the one stream that PhysicsSystem::RestoreState reads: state byte, bodies, contacts, constraints. The
    // global part (previous step time and gravity) is constant while a session predicts, so it is left out.
    class ImageStream final : public StateRecorder {
    public:
        ImageStream(const RecordedWorld &world, const WorkImage &image) : w(world), img(image) {
            piece[0] = static_cast<uint8_t>(uint8(EStateRecorderState::Bodies) | uint8(EStateRecorderState::Contacts) | uint8(EStateRecorderState::Constraints));
            const uint32_t n = static_cast<uint32_t>(img.count);
            std::memcpy(piece.data() + 1, &n, 4);
            at = piece.data(), left = 5;
        }
        void WriteBytes(const void *, size_t) override { failed = true; }
        void ReadBytes(void *out, size_t n) override {
            uint8_t *dst = static_cast<uint8_t *>(out);
            while (n != 0) {
                if (left == 0 && !next()) {
                    failed = true;
                    std::memset(dst, 0, n);
                    return;
                }
                const size_t k = std::min(n, left);
                std::memcpy(dst, at, k);
                at += k, left -= k, dst += k, n -= k;
            }
        }
        bool IsEOF() const override { return failed; }
        bool IsFailed() const override { return failed; }
        bool all_read() {
            while (left == 0 && next()) {}
            return !failed && left == 0;
        }

    private:
        bool next() {
            if (index < img.count) {
                const uint32_t id = w.bodies[img.slot(index)].GetIndexAndSequenceNumber();
                std::memcpy(piece.data(), &id, 4);
                row_to_saved(img.row(index), piece.data() + 4);
                at = piece.data(), left = 4 + kSavedBodyBytes;
            } else if (index == img.count) { // the state byte of each part is not repeated
                at = img.contacts().data + 1, left = img.contacts().size - 1;
            } else if (index == img.count + 1) {
                at = img.constraints.data + 1, left = img.constraints_n - 1;
            } else {
                return false;
            }
            ++index;
            return true;
        }
        const RecordedWorld &w;
        const WorkImage &img;
        std::array<uint8_t, 4 + kSavedBodyBytes> piece{};
        const uint8_t *at = nullptr;
        size_t left = 0, index = 0;
        bool failed = false;
    };
    static_assert(sizeof(BodyID) == 4, "Jolt writes a BodyID as its u32");
};

// The gameplay undo log of one tick, at the head of the ring: UndoSpanHdr8 records of one word (12 B), the old value
// first and then the header, so that the end can be read first.
struct UndoLog {
    static constexpr size_t kRecord = 12;
    DeltaRingV4 *ring = nullptr; // nullptr: a confirmed tick, nothing is kept
    size_t bytes = 0;
    bool overflow = false; // a write that did not fit was not made; the tick must be undone

    void write(Span<uint32_t> words, uint32_t i, uint32_t value) {
        if (ring != nullptr) {
            if (overflow || bytes + kRecord > kGameReserve) {
                overflow = true;
                return;
            }
            const uint32_t record[3] = {words[i], i, 1u}; // len_words 1, field 0, domain 0
            ring->put(ring->head + bytes, record, kRecord);
            bytes += kRecord;
        }
        words[i] = value;
    }
};

// The memory that a session leases. All of it is aligned to 8 bytes.
struct RecorderMemory {
    Span<uint8_t> image, pool, extension, overlay;
};

class SapphirePhysicsDeltaRecorder {
    const RecordedWorld &w;
    bool restoring = false; // the wakes of a restore are not wakes of the simulation

    size_t sleepers() const { return w.movers - w.system->GetNumActiveBodies(EBodyType::RigidBody); }
    auto full() const {
        return [this](uint16_t slot, const uint8_t *pose, bool allow, uint8_t *out) { return port.sleeping_row(slot, pose, allow, out); };
    }

public:
    static constexpr uint64_t kNoPoint = ~0ULL;

    WorldPort port;
    RestoreImage image;
    WorkImage work;
    DeltaRingV4 ring;
    UndoLog log;
    DeltaParts parts;      // of the delta that was made last
    size_t delta_bytes = 0;

    SapphirePhysicsDeltaRecorder(const RecordedWorld &world, const RecorderMemory &m)
        : w(world), port(world), image(m.image, world.bodies.size), work(m.overlay), ring(m.pool, m.extension) {}

    // A body that sleeps and is about to wake, or that gameplay is about to move or to change without waking it.
    void on_wake(const Body &b) {
        if (restoring || !image.valid) return;
        uint8_t pose[kPoseBytes];
        WorldPort::read_pose(b, pose);
        image.keep_pose(b.GetID().GetIndex(), pose, b.GetAllowSleeping());
    }
    // Every executed tick is confirmed: a new base, no ring byte. False: this tick cannot be predicted.
    bool rebase(uint64_t tick) {
        drop();
        return work.plan(w.bodies.size, w.movers, w.characters.size, port.constraint_bytes()) && port.read_awake(work) && image.store(work, tick, sleepers());
    }
    // A confirmed tick ran without a record, or the set of bodies changed: the next predicted tick needs a new base.
    void drop() {
        ring.clear();
        image.valid = false;
    }
    void confirm(uint64_t tick) {
        if (image.valid) ring.confirm(tick, image.tick());
    }
    // The bytes that the delta of a point at `tick` may take now.
    size_t delta_limit(uint64_t tick) const { return ring.delta_limit(tick - image.tick()); }
    // Reads the bodies that changed since the image, both streams and the characters into `work`, and writes the delta
    // from there to the image, at most `limit` bytes, to work.code(0). Nothing else changes.
    bool encode(size_t limit) {
        work.clear_rows();
        DirtySet4096 dirty;
        bool ok = image.dirty(dirty);
        dirty.for_each([&](uint32_t s) {
            const Body *b = ok ? port.mover(s) : nullptr;
            uint8_t *r = b != nullptr ? work.add_row(s) : nullptr;
            ok = r != nullptr && port.read_row(*b, r);
        });
        if (!ok || !port.read_streams(work)) return false;
        // A restore decodes this delta beside both contact streams, so it may take no more than the overlay leaves then.
        const size_t cap = std::min(limit, work.code_room(image.header().contact_bytes));
        if (!encode_point(image, work, full(), work.code(0), cap, delta_bytes, parts)) return false;
        work.note_code(delta_bytes);
        return true;
    }
    // Tries to make `tick`, the newest executed one, a point. False: nothing changed, and the next tick tries again.
    bool try_point(uint64_t tick, size_t limit) {
        if (!image.valid || ring.count() == 0 || ring.back().tick != tick || ring.back().phys_len != 0) return false;
        if (!encode(std::min(limit, ring.delta_room()))) return false;
        const size_t asleep = sleepers();
        if (image.cost(work, asleep) > image.capacity() || !ring.store_delta(image.tick(), work.code(0), delta_bytes)) return false;
        return image.store(work, tick, asleep); // the size was checked
    }
    PointAdmit admit() const { return ring.admit(image); }
    void begin_tick() { log = UndoLog{&ring, 0, false}; }
    void end_tick(uint64_t tick) {
        ring.push(tick, log.bytes);
        log = UndoLog{};
    }
    // Goes back to the newest point c <= tick and returns it. kNoPoint: a check failed, nothing was written, and the
    // caller takes the full resync path.
    uint64_t rewind(uint64_t tick) {
        if (!image.intact() || !ring.intact(image.tick()) || tick < ring.oldest_point(image.tick())) return kNoPoint;
        // Decode and check everything first. The world is written once, after the last check.
        if (!image.load(work, full())) return kNoPoint;
        uint64_t c = image.tick();
        for (size_t i = ring.count(); i != 0 && c > tick; --i) {
            const TickEntry &t = ring.at(i - 1);
            if (t.phys_len == 0) continue;
            if (t.tick != c || t.phys_len > work.code_room(0)) return kNoPoint;
            ring.get(t.begin + t.game_len, work.code(t.phys_len), t.phys_len);
            const auto fetch = [&](uint32_t slot, uint8_t *out) {
                const Body *b = port.mover(slot);
                return b != nullptr && port.read_row(*b, out);
            };
            if (!apply_point(work.code(t.phys_len), t.phys_len, work, fetch)) return kNoPoint;
            c = t.from;
        }
        size_t asleep = w.movers;
        for (size_t i = 0; i < work.count; ++i) asleep -= work.row(i)[141];
        if (c > tick || !port.can_write(work) || !logs_whole(c) || image.cost(work, asleep) > image.capacity()) return kNoPoint;
        restoring = true;
        const bool ok = port.write(work);
        restoring = false;
        if (!ok) {
            drop();
            return kNoPoint;
        }
        while (ring.count() != 0 && ring.back().tick > c) {
            const TickEntry &t = ring.back();
            for (size_t at = t.game_len; at != 0;) { // from its end
                uint32_t record[3];
                at -= UndoLog::kRecord;
                ring.get(t.begin + at, record, UndoLog::kRecord);
                w.game[record[1]] = record[0];
            }
            ring.pop();
        }
        return image.store(work, c, asleep) ? c : kNoPoint; // the size was checked
    }

private:
    // Every gameplay record after point c: its header and its index are in range.
    bool logs_whole(uint64_t c) const {
        for (size_t i = ring.count(); i != 0 && ring.at(i - 1).tick > c; --i) {
            const TickEntry &t = ring.at(i - 1);
            if (t.game_len % UndoLog::kRecord != 0 || t.game_len > kGameReserve) return false;
            for (size_t at = 0; at != t.game_len; at += UndoLog::kRecord) {
                uint32_t record[3];
                ring.get(t.begin + at, record, UndoLog::kRecord);
                if (record[1] >= w.game.size || record[2] != 1u) return false;
            }
        }
        return true;
    }
};

} // namespace sapphire::jolt_v2
