// Sapphire Engine M7 — jolt_v2 restore points of DeltaSnapshotV2, format 3 (D40, DeltaRingV4 and RestoreImage).
// No Jolt type is used here: jolt_v2_recorder.h fills a WorkImage from a world and writes one back.
// Nothing here allocates. The session leases three blocks: the restore image, the pool and the phase overlay.
//
//   point     an executed tick whose physics state can be restored without running a step
//   P         the newest point. RestoreImage holds its physics state, uncompressed
//   A         the oldest point that is kept, never newer than the last confirmed tick C
//   E         the newest executed tick, E - A <= 8
//   pool      one byte ring, first in, first out. Per executed tick: the gameplay undo log, then,
//             when the tick is a point, the reverse delta that turns the image of this point into the
//             image of the point before it
//
// Going back to tick r: take the newest point c <= r, undo everything after c, run c+1..r again.
// A point is made just before the next predicted tick, not after a tick, because by then the newest
// confirmation has freed the oldest bytes. A point that does not fit costs nothing: the next tick
// tries again, and a later correction only runs a few more steps.
//
// Body row, 144 B = 18 words, from Jolt's SaveBodyState without force and torque (both must be zero):
//   0 position f64x3 | 24 rotation f32x4 | 40 linear f32x3 | 52 angular f32x3 | 64 sleep offset f64x3
//   88 three sleep spheres f32x4 | 136 sleep timer f32 | 140 allow_sleeping u8 | 141 active u8 | 142 zero u16
//
// Delta, little-endian, no padding between the parts:
//   dirty set      summary u64, then each nonzero u64 word of the slot mask, ascending
//   bodies         per dirty slot, ascending: code_len u8, byte code of 144 B (sleep offset XOR position)
//   contacts       code_len u32, old_len u32, code by pair key (encode_contacts_by_key)
//   constraints    code_len u32, old_len u32, byte code
//   characters     slot mask [u64;2]; per changed slot a CharVirtualState120 record, then
//                  max(old, new) CharVirtualContact88 records; a record is mask u16 + 8 B per set bit
#pragma once

#include "jolt_v2_delta.h"

#include <cstddef>
#include <new>

#if defined(__ARM_FEATURE_CRC32)
#include <arm_acle.h>
#elif defined(__SSE4_2__)
#include <nmmintrin.h>
#endif

namespace sapphire::jolt_v2 {

constexpr size_t kRowBytes = 144, kPoseBytes = 40, kSavedBodyBytes = 166;
constexpr size_t kMaxSlots = 4096;     // bits of the slot mask
constexpr size_t kGameReserve = 10240; // raw gameplay undo that one tick may write
constexpr uint32_t kPointWindow = 8;   // ticks that may be open: MAX_EXEC_TICKS_PER_FRAME
constexpr uint32_t kDeltaFormatPoint = 3;

// Pool and image of each tier (D40 "Memory, admission and measured fit"), and the phase overlay of SimScratch.
constexpr size_t kPoolInRing = 81920; // the part inside NetRollbackRingV3; the rest is an extension beside it
struct TierBudget {
    size_t pool, image, overlay, bodies, contacts; // contacts: C = P
};
constexpr TierBudget kTierML{344064, 344064, 786432, 512, 1024};
constexpr TierBudget kTierMH{344064, 425984, 786432, 768, 1024};
constexpr TierBudget kTierDesktop{1572864, 1703936, 6291456, 4096, 4096};
static_assert(kTierML.pool - kPoolInRing == 262144 && kTierDesktop.pool - kPoolInRing == 1490944, "pool extensions of D40");

// CRC-32C, chained: crc32c(crc32c(0, a), b) covers a then b.
inline uint32_t crc32c(uint32_t crc, const void *data, size_t n) {
    const uint8_t *p = static_cast<const uint8_t *>(data);
    crc = ~crc;
#if defined(__ARM_FEATURE_CRC32) || defined(__SSE4_2__)
    for (; n >= 8; n -= 8, p += 8) {
        uint64_t x;
        std::memcpy(&x, p, 8);
#if defined(__ARM_FEATURE_CRC32)
        crc = __crc32cd(crc, x);
#else
        crc = static_cast<uint32_t>(_mm_crc32_u64(crc, x));
#endif
    }
#endif
    for (; n != 0; --n, ++p) {
        crc ^= *p;
        for (int k = 0; k < 8; ++k) crc = (crc >> 1) ^ (0x82F63B78u & (0u - (crc & 1u)));
    }
    return ~crc;
}

// SaveBodyState bytes to a row. False when a force or torque is pending.
inline bool row_from_saved(const uint8_t *s, uint8_t *r) {
    for (size_t i = 65; i < 89; ++i) {
        if (s[i] != 0) return false; // -0.0 also
    }
    std::memcpy(r, s + 1, 64);
    std::memcpy(r + 64, s + 89, 76);
    r[140] = s[165];
    r[141] = s[0];
    r[142] = r[143] = 0;
    return true;
}
inline void row_to_saved(const uint8_t *r, uint8_t *s) {
    s[0] = r[141];
    std::memcpy(s + 1, r, 64);
    std::memset(s + 65, 0, 24);
    std::memcpy(s + 89, r + 64, 76);
    s[165] = r[140];
}
// The sleep offset is the position of the last reset, so for a moving body it mostly equals the position.
inline void row_fold(uint8_t *r) {
    std::array<uint64_t, 3> p, o;
    std::memcpy(p.data(), r, 24);
    std::memcpy(o.data(), r + 64, 24);
    for (size_t i = 0; i < 3; ++i) o[i] ^= p[i];
    std::memcpy(r + 64, o.data(), 24);
}

constexpr size_t align8(size_t n) { return (n + 7) & ~static_cast<size_t>(7); }

// A state while it is read, encoded or decoded. It lives in the phase overlay between two ticks and never longer.
// The front of the overlay has a fixed plan for the window: characters, rows, their slots, two maps of one u16
// per body slot, the constraint stream. The rest holds the contact stream and, beside it, the code and the other
// contact stream of one delta. Two contact streams alternate between the low and the high end of that rest.
class WorkImage {
public:
    static constexpr uint16_t kNone = 0xFFFFu;
    size_t count = 0;      // rows
    size_t char_count = 0;
    size_t constraints_n = 0;
    size_t high = 0;       // most bytes of the overlay that one operation used

    explicit WorkImage(Span<uint8_t> memory) : overlay(memory) {}

    // A new plan. False when the overlay is too small for it. The rows and all streams are then empty.
    bool plan(size_t bodies, size_t movers, size_t characters, size_t constraint_bytes) {
        planned = false;
        count = char_count = constraints_n = contacts_n = 0;
        if (bodies > kMaxSlots || movers > bodies || characters > kMaxSavedCharacters) return false;
        const size_t rows_at = characters * sizeof(CharImage), slots_at = rows_at + movers * kRowBytes, map_at = slots_at + movers * 2,
                     old_at = map_at + bodies * 2, constraints_at = align8(old_at + bodies * 2), end = constraints_at + align8(constraint_bytes);
        if (end > overlay.size) return false;
        chars = reinterpret_cast<CharImage *>(overlay.data);
        rows = overlay.data + rows_at;
        slots = reinterpret_cast<uint16_t *>(overlay.data + slots_at);
        row_map = {reinterpret_cast<uint16_t *>(overlay.data + map_at), bodies};
        old_map = {reinterpret_cast<uint16_t *>(overlay.data + old_at), bodies};
        constraints = {overlay.data + constraints_at, constraint_bytes};
        std::memset(overlay.data + map_at, 0xFF, bodies * 2);
        row_cap = movers, char_cap = characters, rest = end;
        contacts_at = rest;
        planned = true;
        note(0);
        return true;
    }
    bool ready() const { return planned; }
    size_t max_characters() const { return char_cap; }
    CharImage &character(size_t i) const { return chars[i]; }
    uint8_t *row(size_t i) const { return rows + i * kRowBytes; }
    uint16_t slot(size_t i) const { return slots[i]; }
    uint16_t row_of(uint32_t s) const { return s < row_map.size ? row_map[s] : kNone; }
    Span<uint16_t> old_rows() const { return old_map; }
    void clear_rows() {
        for (size_t i = 0; i < count; ++i) row_map[slots[i]] = kNone;
        count = 0;
    }
    uint8_t *add_row(uint32_t s) { // nullptr: no such slot, a slot used twice, or more rows than bodies that can move
        if (s >= row_map.size || row_map[s] != kNone || count == row_cap) return nullptr;
        row_map[s] = static_cast<uint16_t>(count);
        slots[count] = static_cast<uint16_t>(s);
        return row(count++);
    }
    Span<const uint8_t> contacts() const { return {overlay.data + contacts_at, contacts_n}; }
    // Where a contact stream may be written, at the low end; keep_contacts(n) then takes the first n bytes.
    Span<uint8_t> contact_space() const { return {overlay.data + rest, overlay.size - rest}; }
    void keep_contacts(size_t n) {
        contacts_at = rest, contacts_n = n;
        note(n);
    }
    // Room for a delta beside the contact stream and a second stream of `other` bytes.
    size_t code_room(size_t other) const {
        const size_t free = overlay.size - rest - contacts_n;
        return free > other ? free - other : 0;
    }
    // Where a delta of n bytes lies: beside the contact stream, so that the other end stays free. After a read the
    // stream is at the low end, and the place does not depend on n.
    uint8_t *code(size_t n) const { return overlay.data + (contacts_at == rest ? rest + contacts_n : contacts_at - n); }
    // The older stream of a delta whose code has code_n bytes: at the other end of the rest. Empty when there is no room.
    Span<uint8_t> other_contacts(size_t n, size_t code_n) {
        if (overlay.size - rest - contacts_n < code_n || overlay.size - rest - contacts_n - code_n < n) return {};
        note(contacts_n + code_n + n);
        return {overlay.data + (contacts_at == rest ? overlay.size - n : rest), n};
    }
    // The older stream becomes the current one. Nothing moves.
    void take_other(Span<uint8_t> s) { contacts_at = static_cast<size_t>(s.data - overlay.data), contacts_n = s.size; }
    void note_code(size_t n) { note(contacts_n + n); }
    size_t char_bytes() const {
        size_t n = 0;
        for (size_t c = 0; c < char_count; ++c) n += character_bytes(chars[c]);
        return n;
    }
    Span<uint8_t> constraints; // capacity; constraints_n bytes are in use

private:
    Span<uint8_t> overlay;
    CharImage *chars = nullptr;
    uint8_t *rows = nullptr;
    uint16_t *slots = nullptr;
    Span<uint16_t> row_map, old_map;
    size_t row_cap = 0, char_cap = 0, rest = 0, contacts_at = 0, contacts_n = 0;
    bool planned = false;
    void note(size_t in_rest) { high = std::max(high, rest + in_rest); }
};

// The first 64 B of the image.
struct ImageHeader {
    uint64_t tick;
    uint32_t row_count, pose_count;
    uint32_t contact_bytes, constraint_bytes;
    uint32_t char_count, front; // front: end of the part that store() writes
    uint32_t front_check, pose_check;
    uint64_t zero[3];
};
static_assert(sizeof(ImageHeader) == 64 && offsetof(ImageHeader, front_check) == 32 && offsetof(ImageHeader, zero) == 40, "ImageHeader layout");

// The state at point P in one block, for the whole session:
//   64 B header | slot mask, 1 bit per body | rows 144 B, u16 slots | contacts | constraints | characters
//   ... free ... | 42 B records of bodies that slept at P and woke (or were moved) since, from the end down
// 42 B stay reserved for every body that sleeps at P, so a wake can never fail.
// Pose record: position f64x3, rotation f32x4, u16 = slot in bits 0..11, zero, allow_sleeping in bit 15.
// Two checksums cover the block. The front one, set by store(), is a CRC over the header without the pose count and
// the checksums, then every byte from the rows to the end of the front part. The pose one is the XOR of a CRC per
// record, so the order in which workers wake bodies does not matter. The mask must name the rows and records exactly.
class RestoreImage {
public:
    static constexpr size_t kPoseRecord = kPoseBytes + 2;
    bool valid = false;
    size_t high = 0; // most bytes used or reserved
    size_t contacts_high = 0, constraints_high = 0;

    // A block of this size holds every state within the limits of the simulation, so it can never be too small.
    // `contacts` is the largest contact stream: 204 B for each of C = P slots, and 16 B.
    static constexpr size_t bound(size_t bodies, size_t contacts, size_t characters, size_t constraint_bytes) {
        return sizeof(ImageHeader) + align8((bodies + 7) / 8) + bodies * kRowBytes + align8(bodies * 2) + align8(contacts) + align8(constraint_bytes) +
               characters * sizeof(CharImage);
    }
    static constexpr size_t contact_bound(size_t contacts) { return 204 * contacts + 16; }

    // `memory` is aligned to 8 bytes and holds at least the header and the mask.
    RestoreImage(Span<uint8_t> memory, size_t max_bodies) : block(memory), mask_bytes(align8((max_bodies + 7) / 8)), head(new (memory.data) ImageHeader{}) {
        std::memset(block.data + sizeof(ImageHeader), 0, mask_bytes);
    }
    const ImageHeader &header() const { return *head; }
    uint64_t tick() const { return head->tick; }
    size_t capacity() const { return block.size; }
    size_t rows_at() const { return sizeof(ImageHeader) + mask_bytes; }
    size_t slots_at() const { return rows_at() + head->row_count * kRowBytes; }
    size_t contacts_at() const { return slots_at() + align8(head->row_count * static_cast<size_t>(2)); }
    size_t constraints_at() const { return contacts_at() + align8(head->contact_bytes); }
    size_t chars_at() const { return constraints_at() + align8(head->constraint_bytes); }
    const uint8_t *row(size_t i) const { return block.data + rows_at() + i * kRowBytes; }
    Span<const uint8_t> contacts() const { return {block.data + contacts_at(), head->contact_bytes}; }
    Span<const uint8_t> constraints() const { return {block.data + constraints_at(), head->constraint_bytes}; }
    size_t cost(size_t rows, size_t contacts, size_t constraints, size_t chars, size_t sleepers) const {
        return rows_at() + rows * kRowBytes + align8(rows * 2) + align8(contacts) + align8(constraints) + chars + sleepers * kPoseRecord;
    }
    size_t cost(const WorkImage &w, size_t sleepers) const {
        size_t awake = 0;
        for (size_t i = 0; i < w.count; ++i) awake += w.row(i)[141] != 0 ? 1 : 0;
        return cost(awake, w.contacts().size, w.constraints_n, w.char_bytes(), sleepers);
    }
    // Only awake bodies get a row. `sleepers` is the number of bodies that sleep and could wake.
    // On false the block keeps the state it had.
    bool store(const WorkImage &w, uint64_t at_tick, size_t sleepers) {
        const size_t need = cost(w, sleepers);
        const Span<const uint8_t> c = w.contacts();
        high = std::max(high, need), contacts_high = std::max(contacts_high, c.size), constraints_high = std::max(constraints_high, w.constraints_n);
        if (need > block.size) return false;
        ImageHeader h{};
        h.tick = at_tick;
        h.contact_bytes = static_cast<uint32_t>(c.size), h.constraint_bytes = static_cast<uint32_t>(w.constraints_n);
        h.char_count = static_cast<uint32_t>(w.char_count);
        for (size_t i = 0; i < w.count; ++i) h.row_count += w.row(i)[141] != 0 ? 1u : 0u;
        *head = h;
        std::memset(block.data + sizeof(ImageHeader), 0, mask_bytes);
        std::memset(block.data + contacts_at() - 8, 0, h.row_count != 0 ? 8 : 0); // the bytes that fill a part up to 8
        size_t k = 0;
        for (size_t i = 0; i < w.count; ++i) {
            if (w.row(i)[141] == 0) continue;
            const uint16_t s = w.slot(i);
            std::memcpy(block.data + rows_at() + k * kRowBytes, w.row(i), kRowBytes);
            std::memcpy(block.data + slots_at() + k * 2, &s, 2);
            mark(s);
            ++k;
        }
        const auto put = [&](size_t at, const uint8_t *src, size_t n) {
            if (n != 0) std::memcpy(block.data + at, src, n);
            std::memset(block.data + at + n, 0, align8(n) - n);
        };
        put(contacts_at(), c.data, c.size);
        put(constraints_at(), w.constraints.data, w.constraints_n);
        size_t front = chars_at();
        for (size_t i = 0; i < w.char_count; ++i) {
            const size_t n = character_bytes(w.character(i));
            std::memcpy(block.data + front, &w.character(i), n);
            front += n;
        }
        head->front = static_cast<uint32_t>(front);
        head->front_check = check_front();
        valid = true;
        return true;
    }
    uint32_t check_front() const {
        ImageHeader h = *head;
        h.pose_count = h.front_check = h.pose_check = 0;
        return crc32c(crc32c(0, &h, sizeof(h)), block.data + rows_at(), head->front - rows_at());
    }
    // The counts fit the block and each other. Every other reader relies on it.
    bool shaped() const {
        const ImageHeader &h = *head;
        const uint64_t limit = block.size;
        if (!valid || h.row_count > mask_bytes * 8 || h.pose_count > mask_bytes * 8 || h.char_count > kMaxSavedCharacters) return false;
        if (h.contact_bytes > limit || h.constraint_bytes > limit || h.front > limit || chars_at() > h.front) return false;
        if (h.pose_count * static_cast<uint64_t>(kPoseRecord) > limit - h.front) return false;
        uint64_t at = chars_at();
        for (uint32_t c = 0; c < h.char_count; ++c) {
            if (h.front - at < sizeof(CharVirtualState120)) return false;
            CharVirtualState120 s;
            std::memcpy(&s, block.data + at, sizeof(s));
            at += sizeof(s) + s.contact_count * sizeof(CharVirtualContact88);
            if (s.contact_count > CharImage::kMaxContacts || at > h.front) return false;
        }
        return at == h.front;
    }
    // Nothing of a damaged block may be used. Called before the first read of a restore.
    bool intact() const {
        if (!shaped() || (head->zero[0] | head->zero[1] | head->zero[2]) != 0 || check_front() != head->front_check) return false;
        uint32_t x = 0;
        for (size_t i = 0; i < head->pose_count; ++i) x ^= crc32c(0, block.data + block.size - (i + 1) * kPoseRecord, kPoseRecord);
        if (x != head->pose_check) return false;
        size_t bits = 0;
        for (size_t i = 0; i < mask_bytes * 8; ++i) bits += has(static_cast<uint32_t>(i)) ? 1 : 0;
        DirtySet4096 d;
        return dirty(d) && bits == static_cast<size_t>(head->row_count) + head->pose_count && d.count() == bits && names(d);
    }
    bool has(uint32_t slot) const { return (block[sizeof(ImageHeader) + (slot >> 3)] & (1u << (slot & 7u))) != 0; }
    // The pose of a body that slept at P, before it wakes or is moved. The caller serializes the calls.
    void keep_pose(uint32_t slot, const uint8_t *pose, bool allow_sleeping) {
        if (!valid || slot >= mask_bytes * 8 || has(slot)) return;
        const size_t end = (head->pose_count + static_cast<size_t>(1)) * kPoseRecord;
        if (end > block.size - head->front) { // cannot happen while the reservation of store() holds
            valid = false;
            return;
        }
        uint8_t *at = block.data + block.size - end;
        const uint16_t s = static_cast<uint16_t>(slot | (allow_sleeping ? 0x8000u : 0u));
        std::memcpy(at, pose, kPoseBytes);
        std::memcpy(at + kPoseBytes, &s, 2);
        head->pose_check ^= crc32c(0, at, kPoseRecord);
        mark(slot);
        ++head->pose_count;
    }
    uint16_t slot_of_row(size_t i) const {
        uint16_t s;
        std::memcpy(&s, block.data + slots_at() + i * 2, 2);
        return s;
    }
    const uint8_t *pose(size_t i, uint16_t &slot, bool &allow_sleeping) const {
        const uint8_t *p = block.data + block.size - (i + 1) * kPoseRecord;
        std::memcpy(&slot, p + kPoseBytes, 2);
        allow_sleeping = (slot & 0x8000u) != 0;
        slot &= 0x7FFFu; // bits 12..14 must be zero: a slot of 4,096 or more is refused
        return p;
    }
    // Every slot with a row or a pose record. False when one is out of range or named twice.
    bool dirty(DirtySet4096 &d) const {
        d.clear();
        bool ok = true;
        const auto add = [&](uint16_t s) { ok = ok && !d.test(s) && d.set(s); };
        for (size_t i = 0; i < head->row_count; ++i) add(slot_of_row(i));
        for (size_t i = 0; i < head->pose_count; ++i) {
            uint16_t s;
            bool allow;
            pose(i, s, allow);
            add(s);
        }
        return ok;
    }
    // Every row, contact, constraint and character of P. `full(slot, pose, allow, out)` gives the 144 B of a
    // body that sleeps in the given pose, false when the slot has no live body that can move.
    template <class Full>
    bool load(WorkImage &w, Full &&full) const {
        w.clear_rows();
        if (!shaped() || !w.ready() || head->char_count > w.max_characters() || head->constraint_bytes > w.constraints.size || head->contact_bytes > w.contact_space().size) return false;
        for (size_t i = 0; i < head->row_count; ++i) {
            uint8_t *r = w.add_row(slot_of_row(i));
            if (r == nullptr) return false;
            std::memcpy(r, row(i), kRowBytes);
        }
        for (size_t i = 0; i < head->pose_count; ++i) {
            uint16_t s;
            bool allow;
            const uint8_t *p = pose(i, s, allow);
            uint8_t *r = w.add_row(s);
            if (r == nullptr || !full(s, p, allow, r)) return false;
        }
        if (head->contact_bytes != 0) std::memcpy(w.contact_space().data, contacts().data, head->contact_bytes);
        w.keep_contacts(head->contact_bytes);
        if (head->constraint_bytes != 0) std::memcpy(w.constraints.data, constraints().data, head->constraint_bytes);
        w.constraints_n = head->constraint_bytes;
        size_t at = chars_at();
        for (size_t c = 0; c < head->char_count; ++c) at += character(at, w.character(c));
        w.char_count = head->char_count;
        return true;
    }
    size_t character(size_t at, CharImage &out) const {
        std::memset(&out, 0, sizeof(out));
        std::memcpy(&out.state, block.data + at, sizeof(out.state));
        std::memcpy(out.contacts.data(), block.data + at + sizeof(out.state), out.state.contact_count * sizeof(CharVirtualContact88));
        return character_bytes(out);
    }
    Span<uint8_t> memory() const { return block; } // for tests that damage it

private:
    Span<uint8_t> block;
    size_t mask_bytes;
    ImageHeader *head;
    void mark(uint32_t slot) { block[sizeof(ImageHeader) + (slot >> 3)] = static_cast<uint8_t>(block[sizeof(ImageHeader) + (slot >> 3)] | (1u << (slot & 7u))); }
    bool names(const DirtySet4096 &d) const {
        bool ok = true;
        d.for_each([&](uint32_t s) { ok = ok && s < mask_bytes * 8 && has(s); });
        return ok;
    }
};
static_assert(RestoreImage::bound(512, RestoreImage::contact_bound(1024), 24, 0) == 320464 && 320464 <= kTierML.image, "ML image");
static_assert(RestoreImage::bound(768, RestoreImage::contact_bound(1024), 64, 0) == 418992 && 418992 <= kTierMH.image, "MH image");
static_assert(RestoreImage::bound(1024, RestoreImage::contact_bound(1024), 64, 0) > kTierMH.image, "why MH has 768 bodies");
static_assert(RestoreImage::bound(4096, RestoreImage::contact_bound(4096), 128, 0) == 1629776 && 1629776 <= kTierDesktop.image, "desktop image");

// Reverse delta: `neu` and the result give `old`. The code goes to dst, at most cap bytes. False costs nothing.
template <class Full>
inline bool encode_point(const RestoreImage &old, const WorkImage &neu, Full &&full, uint8_t *dst, size_t cap, size_t &len, DeltaParts &parts) {
    DirtySet4096 dirty;
    const ImageHeader &h = old.header();
    if (!old.dirty(dirty) || h.char_count != neu.char_count) return false;
    const Span<uint16_t> rows_of_old = neu.old_rows();
    const auto note = [&](uint16_t s, uint32_t v) {
        if (s >= rows_of_old.size) return false;
        rows_of_old[s] = static_cast<uint16_t>(v);
        return true;
    };
    for (uint32_t i = 0; i < h.row_count; ++i) {
        if (!note(old.slot_of_row(i), i)) return false;
    }
    for (uint32_t i = 0; i < h.pose_count; ++i) {
        uint16_t s;
        bool allow;
        old.pose(i, s, allow);
        if (!note(s, 0x8000u | i)) return false;
    }
    ByteWriter w{dst, cap};
    uint64_t summary = 0;
    for (uint32_t i = 0; i < 64; ++i) summary |= dirty.words[i] != 0 ? 1ULL << i : 0ULL;
    w.put(summary);
    for (uint64_t word : dirty.words) {
        if (word != 0) w.put(word);
    }
    parts = {};
    parts.head = w.pos;
    bool ok = !w.failed;
    dirty.for_each([&](uint32_t s) {
        if (!ok) return;
        const uint16_t at_new = neu.row_of(s), at_old = rows_of_old[s];
        if (at_new == WorkImage::kNone) {
            ok = false;
            return;
        }
        alignas(8) std::array<uint8_t, kRowBytes> x, y;
        std::memcpy(x.data(), neu.row(at_new), kRowBytes);
        if ((at_old & 0x8000u) != 0) {
            uint16_t same;
            bool allow;
            const uint8_t *p = old.pose(at_old & 0x7FFFu, same, allow);
            if (!full(static_cast<uint16_t>(s), p, allow, y.data())) {
                ok = false;
                return;
            }
        } else {
            std::memcpy(y.data(), old.row(at_old), kRowBytes);
        }
        row_fold(x.data()), row_fold(y.data());
        const size_t at = w.pos;
        w.put(static_cast<uint8_t>(0));
        size_t n = 0;
        if (w.failed || !encode_xor_words(x.data(), kRowBytes, y.data(), kRowBytes, dst + w.pos, w.cap - w.pos, n)) {
            ok = false;
            return;
        }
        w.pos += n;
        dst[at] = static_cast<uint8_t>(n); // at most 18 words x 10 B
    });
    if (!ok) return false;
    parts.bodies = w.pos - parts.head;
    const auto stream = [&](bool keyed, Span<const uint8_t> c, Span<const uint8_t> o) {
        const size_t at = w.pos;
        w.put(static_cast<uint32_t>(0));
        w.put(static_cast<uint32_t>(o.size));
        size_t n = 0;
        if (w.failed || !(keyed ? encode_contacts_by_key(c, o, dst + w.pos, w.cap - w.pos, n)
                                : encode_xor_words(c.data, c.size, o.data, o.size, dst + w.pos, w.cap - w.pos, n))) {
            return false;
        }
        w.pos += n;
        const uint32_t n32 = static_cast<uint32_t>(n);
        std::memcpy(dst + at, &n32, 4);
        return true;
    };
    if (!stream(true, neu.contacts(), old.contacts())) return false;
    parts.contacts = w.pos - parts.head - parts.bodies;
    if (!stream(false, {neu.constraints.data, neu.constraints_n}, old.constraints())) return false;
    parts.constraints = w.pos - parts.head - parts.bodies - parts.contacts;
    const size_t before = w.pos;
    std::array<uint64_t, 2> slots{};
    w.put(slots[0]);
    w.put(slots[1]);
    size_t at = old.chars_at();
    for (size_t c = 0; c < neu.char_count && !w.failed; ++c) {
        CharImage b;
        at += old.character(at, b);
        const CharImage &a = neu.character(c);
        if (check_character(a) != RecordStatus::Ok || check_character(b) != RecordStatus::Ok) return false;
        if (std::memcmp(&a, &b, sizeof(CharImage)) == 0) continue;
        slots[c >> 6] |= 1ULL << (c & 63u);
        put_word_record(w, a.state, b.state);
        for (size_t k = 0; k < std::max(a.state.contact_count, b.state.contact_count); ++k) put_word_record(w, a.contacts[k], b.contacts[k]);
    }
    if (w.failed) return false;
    std::memcpy(dst + before, slots.data(), 16);
    parts.characters = w.pos - before;
    len = w.pos;
    return true;
}

// Turns `io`, the state of a point, into the state of the point before it. `fetch(slot, out)` gives the
// 144 B of a body without a row: it slept at the newer point and since, so the live body still has them.
// It returns false when the slot has no live body that can move, so a damaged slot is never followed.
// `src` lies at io.code(len). On false the caller drops `io`, which may be half written.
template <class Fetch>
inline bool apply_point(const uint8_t *src, size_t len, WorkImage &io, Fetch &&fetch) {
    ByteReader r{src, len};
    DirtySet4096 dirty;
    const uint64_t summary = r.get<uint64_t>();
    for (uint32_t i = 0; i < 64; ++i) {
        if (((summary >> i) & 1ULL) == 0) continue;
        dirty.words[i] = r.get<uint64_t>();
        if (dirty.words[i] == 0) return false;
    }
    bool ok = !r.failed;
    dirty.for_each([&](uint32_t s) {
        if (!ok) return;
        const size_t n = r.get<uint8_t>();
        const uint8_t *code = r.take(n);
        if (code == nullptr) {
            ok = false;
            return;
        }
        uint8_t *row = nullptr;
        if (io.row_of(s) != WorkImage::kNone) row = io.row(io.row_of(s));
        else ok = (row = io.add_row(s)) != nullptr && fetch(s, row);
        if (!ok) return;
        row_fold(row);
        ok = apply_xor_words(code, n, row, kRowBytes);
        row_fold(row);
        ok = ok && row[140] <= 1 && row[141] <= 1 && row[142] == 0 && row[143] == 0;
    });
    if (!ok) return false;
    size_t n = r.get<uint32_t>(), old_n = r.get<uint32_t>();
    const uint8_t *code = r.take(n);
    if (code == nullptr) return false;
    const Span<uint8_t> older = io.other_contacts(old_n, len);
    if (older.data == nullptr || !apply_contacts_by_key(code, n, io.contacts(), older)) return false;
    n = r.get<uint32_t>(), old_n = r.get<uint32_t>();
    code = r.take(n);
    const Span<uint8_t> c = io.constraints;
    if (code == nullptr || old_n > c.size || !decode_xor_words(code, n, c.data, io.constraints_n, c.data, old_n)) return false;
    io.constraints_n = old_n;
    const std::array<uint64_t, 2> slots{r.get<uint64_t>(), r.get<uint64_t>()};
    for (size_t k = 0; k < kMaxSavedCharacters; ++k) {
        if (((slots[k >> 6] >> (k & 63u)) & 1ULL) == 0) continue;
        if (k >= io.char_count) return false;
        CharImage &q = io.character(k);
        const size_t before = q.state.contact_count, at = r.pos;
        if (!apply_word_record(r, q.state) || q.state.contact_count > CharImage::kMaxContacts) return false;
        const size_t rows = std::max<size_t>(before, q.state.contact_count);
        for (size_t j = 0; j < rows; ++j) {
            if (!apply_word_record(r, q.contacts[j])) return false;
        }
        if (r.pos - at == 2 * (1 + rows)) return false; // only empty masks: a character without a difference has no record
        if (check_character(q) != RecordStatus::Ok) return false;
    }
    if (r.failed || r.pos != len) return false;
    io.take_other(older);
    return true;
}

// One executed tick in the ring header table (40 of its 128 B).
struct TickEntry {
    uint64_t tick = 0;
    uint64_t from = 0;     // the point before this one; valid when phys_len != 0
    uint64_t begin = 0;    // byte cursor, never wraps
    uint32_t game_len = 0; // gameplay undo log, first
    uint32_t phys_len = 0; // delta of format 3, after it; 0: this tick is not a point with a delta
    uint32_t format = kDeltaFormatPoint;
    uint32_t check = 0;    // CRC-32C of the log, the delta and the 36 B above, in this order
};
static_assert(sizeof(TickEntry) == 40 && offsetof(TickEntry, check) == 36, "TickEntry layout");

enum class PointAdmit : uint32_t { Ok = 0, NoImage, WindowFull, PoolFull };

// The byte pool and its rules. It has two parts with one cursor: 81,920 B inside NetRollbackRingV3, then the
// extension (262,144 B on mobile, 1,490,944 B on desktop). A record may cross the seam and the end.
struct DeltaRingV4 {
    Span<uint8_t> ring, extension;
    std::array<TickEntry, kPointWindow> entry{};
    uint64_t first = 0, last = 0; // entries first..last-1, index modulo 8
    uint64_t head = 0, tail = 0;  // byte cursors; used = head - tail
    size_t high = 0;

    DeltaRingV4(Span<uint8_t> in_ring, Span<uint8_t> beside) : ring(in_ring), extension(beside) {}
    size_t size() const { return ring.size + extension.size; }
    uint8_t *byte(uint64_t cursor) const {
        const size_t a = static_cast<size_t>(cursor % size());
        return a < ring.size ? ring.data + a : extension.data + (a - ring.size);
    }
    // f(offset, bytes, count) for each connected piece of n bytes from the cursor: at most three.
    template <class F>
    void pieces(uint64_t cursor, size_t n, F &&f) const {
        for (size_t done = 0; done < n;) {
            const size_t a = static_cast<size_t>((cursor + done) % size());
            const size_t one = std::min(n - done, a < ring.size ? ring.size - a : size() - a);
            f(done, byte(a), one);
            done += one;
        }
    }
    size_t count() const { return static_cast<size_t>(last - first); }
    TickEntry &at(size_t i) { return entry[static_cast<size_t>((first + i) % kPointWindow)]; }
    const TickEntry &at(size_t i) const { return entry[static_cast<size_t>((first + i) % kPointWindow)]; }
    TickEntry &back() { return at(count() - 1); }
    size_t used() const { return static_cast<size_t>(head - tail); }
    size_t room() const { return size() - used(); }
    void put(uint64_t cursor, const void *src, size_t n) {
        pieces(cursor, n, [&](size_t at, uint8_t *p, size_t k) { std::memcpy(p, static_cast<const uint8_t *>(src) + at, k); });
    }
    void get(uint64_t cursor, void *dst, size_t n) const {
        pieces(cursor, n, [&](size_t at, const uint8_t *p, size_t k) { std::memcpy(static_cast<uint8_t *>(dst) + at, p, k); });
    }
    uint32_t check(const TickEntry &e) const {
        uint32_t crc = 0;
        pieces(e.begin, static_cast<size_t>(e.game_len) + e.phys_len, [&](size_t, const uint8_t *p, size_t k) { crc = crc32c(crc, p, k); });
        return crc32c(crc, &e, offsetof(TickEntry, check));
    }
    // The whole chain that a restore may read: the entries are the ticks A + 1, A + 2 ... without a gap, each
    // delta names the point before it, the last one is P, and each checksum holds. Called before the first
    // read of a restore.
    bool intact(uint64_t newest_point) const {
        if (count() > kPointWindow || used() > size()) return false;
        uint64_t cursor = tail, link = count() != 0 ? at(0).tick - 1 : newest_point;
        for (size_t i = 0; i < count(); ++i) {
            const TickEntry &e = at(i);
            if (e.format != kDeltaFormatPoint || e.begin != cursor || static_cast<uint64_t>(e.game_len) + e.phys_len > head - cursor) return false;
            if (i != 0 && e.tick != at(i - 1).tick + 1) return false;
            if (e.phys_len != 0) {
                if (e.from != link || e.from >= e.tick) return false;
                link = e.tick;
            }
            if (check(e) != e.check) return false;
            cursor += static_cast<uint64_t>(e.game_len) + e.phys_len;
        }
        return cursor == head && link == newest_point;
    }
    void clear() { first = last, tail = head; }
    // The gameplay log of `tick` lies at the head already.
    void push(uint64_t tick, size_t game_len) {
        TickEntry &e = entry[static_cast<size_t>(last++ % kPointWindow)];
        e = TickEntry{tick, 0, head, static_cast<uint32_t>(game_len), 0};
        e.check = check(e);
        head += game_len;
        high = std::max(high, used());
    }
    // Drops the newest entry and its bytes.
    void pop() {
        head = back().begin;
        --last;
    }
    // What a delta may take now: the gameplay reservation of the next tick always stays free.
    size_t delta_room() const { return room() > kGameReserve ? room() - kGameReserve : 0; }
    // For the newest entry. Refuses, and writes nothing, when the delta does not fit.
    bool store_delta(uint64_t from, const uint8_t *code, size_t n) {
        if (count() == 0 || back().phys_len != 0 || n == 0 || n > delta_room()) return false;
        put(head, code, n);
        back().from = from;
        back().phys_len = static_cast<uint32_t>(n);
        back().check = check(back());
        head += n;
        high = std::max(high, used());
        return true;
    }
    uint64_t oldest_point(uint64_t newest_point) const {
        for (size_t i = 0; i < count(); ++i) {
            if (at(i).phys_len != 0) return at(i).from;
        }
        return newest_point;
    }
    // Every tick up to `confirmed` is final: only the newest point at or before it is still needed.
    void confirm(uint64_t confirmed, uint64_t newest_point) {
        uint64_t keep = oldest_point(newest_point);
        for (size_t i = 0; i < count(); ++i) {
            if (at(i).phys_len != 0 && at(i).tick <= confirmed) keep = at(i).tick;
        }
        if (newest_point <= confirmed) keep = newest_point;
        while (count() != 0 && at(0).tick <= keep) {
            tail = at(0).begin + at(0).game_len + at(0).phys_len;
            ++first;
        }
    }
    // The most bytes that a delta over `age` ticks may take. Deltas of this size, `age` ticks apart,
    // then keep the window open; the gameplay reservation of the next tick always stays free.
    size_t delta_limit(uint64_t age) const {
        size_t game = 0;
        for (size_t i = 0; i < count(); ++i) game = std::max<size_t>(game, at(i).game_len);
        const size_t hold = kGameReserve + (kPointWindow - 1) * game;
        const size_t share = std::max<size_t>(1, static_cast<size_t>((kPointWindow - 1) / std::max<uint64_t>(1, age)));
        const size_t paced = size() > hold ? (size() - hold) / share : 0;
        return std::min(paced, delta_room());
    }
    PointAdmit admit(const RestoreImage &image) const {
        if (!image.valid) return PointAdmit::NoImage;
        if (count() >= kPointWindow) return PointAdmit::WindowFull;
        return room() >= kGameReserve ? PointAdmit::Ok : PointAdmit::PoolFull;
    }
};

} // namespace sapphire::jolt_v2
