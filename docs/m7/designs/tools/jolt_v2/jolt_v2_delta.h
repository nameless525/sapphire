// Sapphire Engine M7 — jolt_v2 codecs of DeltaSnapshotV2, format 3 (D7, D40 "Restore points").
// No Jolt type is used here. jolt_v2_points.h puts the parts together: restore image, delta and ring.
//
// Byte code of a buffer of n bytes, XORed with its other version, 8-byte words first:
//   0x00..0x7F  tag + 1 zero words
//   0x80 m      one word: bit b of m is set when byte b is nonzero; those bytes follow. m != 0
//   0x81..0xFF  reserved, an error
//   the last n % 8 bytes follow as they are
// Each difference has one code. A decoder refuses every other one: a zero byte under a set mask bit, and
// a zero run directly after a zero run of less than 128 words.
#pragma once

#include "jolt_v2_pure.h"

namespace sapphire::jolt_v2 {

// Memory that somebody else owns. The codecs and the recorder never allocate.
template <class T>
struct Span {
    T *data = nullptr;
    size_t size = 0;
    T &operator[](size_t i) const { return data[i]; }
};

enum class RecordStatus : uint32_t {
    Ok = 0,
    TooManyContactRows, // more than 16 on one character
    NotCanonical,       // a zero field is set, a value has no meaning, or a row past the count is not zero
};

// Writes at most cap bytes. Returns false when the code does not fit.
inline bool encode_xor_words(const uint8_t *cur, size_t cur_n, const uint8_t *old, size_t old_n,
                             uint8_t *dst, size_t cap, size_t &out_len) {
    const size_t n = std::max(cur_n, old_n); // the shorter side reads as zeros
    const auto word_at = [&](size_t at) -> uint64_t {
        uint64_t a = 0, b = 0;
        if (at + 8 <= cur_n) std::memcpy(&a, cur + at, 8);
        else if (at < cur_n) std::memcpy(&a, cur + at, cur_n - at);
        if (at + 8 <= old_n) std::memcpy(&b, old + at, 8);
        else if (at < old_n) std::memcpy(&b, old + at, old_n - at);
        return a ^ b;
    };
    const size_t words = n / 8;
    size_t pos = 0;
    for (size_t w = 0; w < words;) {
        const uint64_t x = word_at(w * 8);
        if (x == 0ULL) {
            size_t run = 1;
            while (w + run < words && run < 128 && word_at((w + run) * 8) == 0ULL) ++run;
            if (pos + 1 > cap) return false;
            dst[pos++] = static_cast<uint8_t>(run - 1);
            w += run;
            continue;
        }
        size_t need = 2; // tag and mask, then each nonzero byte
        for (uint32_t b = 0; b < 8; ++b) need += ((x >> (b * 8)) & 0xFFu) != 0 ? 1 : 0;
        if (need > cap - pos) return false;
        dst[pos] = 0x80u;
        uint8_t mask = 0;
        size_t at = pos + 2;
        for (uint32_t b = 0; b < 8; ++b) {
            const uint8_t byte = static_cast<uint8_t>(x >> (b * 8));
            if (byte == 0) continue;
            mask = static_cast<uint8_t>(mask | (1u << b));
            dst[at++] = byte;
        }
        dst[pos + 1] = mask;
        pos = at;
        ++w;
    }
    for (size_t i = words * 8; i < n; ++i) {
        if (pos >= cap) return false;
        dst[pos++] = static_cast<uint8_t>((i < cur_n ? cur[i] : 0u) ^ (i < old_n ? old[i] : 0u));
    }
    out_len = pos;
    return true;
}

// Writes base XOR code to dst. The shorter of the two reads as zeros, and every byte past dst_n must be
// zero after the XOR. The whole code must be used. dst may be base. On false dst may be half written.
inline bool decode_xor_words(const uint8_t *code, size_t code_n, const uint8_t *base, size_t base_n, uint8_t *dst, size_t dst_n) {
    const size_t n = std::max(base_n, dst_n), words = n / 8;
    size_t pos = 0;
    const auto emit = [&](size_t at, uint8_t x) {
        const uint8_t v = static_cast<uint8_t>((at < base_n ? base[at] : 0u) ^ x);
        if (at < dst_n) dst[at] = v;
        return at < dst_n || v == 0;
    };
    const auto copy = [&](size_t at, size_t len) { // no difference: the bytes of base, then zeros
        const size_t from_base = at < base_n ? std::min(len, base_n - at) : 0, kept = at < dst_n ? std::min(len, dst_n - at) : 0;
        const size_t both = std::min(from_base, kept);
        if (both != 0 && dst != base) std::memcpy(dst + at, base + at, both);
        if (kept > both) std::memset(dst + at + both, 0, kept - both);
        for (size_t i = both; i < from_base; ++i) {
            if (base[at + i] != 0) return false;
        }
        return true;
    };
    bool short_run = false; // a zero run of less than 128 words ends at w
    for (size_t w = 0; w < words;) {
        if (pos >= code_n) return false;
        const uint8_t tag = code[pos++];
        if (tag < 0x80u) {
            const size_t run = static_cast<size_t>(tag) + 1;
            if (short_run || run > words - w || !copy(w * 8, run * 8)) return false;
            short_run = run < 128;
            w += run;
            continue;
        }
        if (tag != 0x80u || pos >= code_n) return false;
        const uint8_t mask = code[pos++];
        if (mask == 0) return false;
        short_run = false;
        for (uint32_t b = 0; b < 8; ++b) {
            uint8_t x = 0;
            if ((mask & (1u << b)) != 0) {
                if (pos >= code_n || code[pos] == 0) return false;
                x = code[pos++];
            }
            if (!emit(w * 8 + b, x)) return false;
        }
        ++w;
    }
    if (code_n - pos != n % 8) return false;
    for (size_t i = words * 8; i < n; ++i) {
        if (!emit(i, code[pos++])) return false;
    }
    return true;
}
// In place, both versions of the same length.
inline bool apply_xor_words(const uint8_t *code, size_t code_n, uint8_t *data, size_t n) { return decode_xor_words(code, code_n, data, n, data, n); }

// One bit for each of the 4,096 body slots.
struct DirtySet4096 {
    std::array<uint64_t, 64> words{};
    void clear() { words.fill(0); }
    [[nodiscard]] bool set(uint32_t index) {
        if (index >= 4096u) return false;
        words[index >> 6] |= 1ULL << (index & 63u);
        return true;
    }
    bool test(uint32_t index) const { return index < 4096u && ((words[index >> 6] >> (index & 63u)) & 1ULL) != 0; }
    uint32_t count() const {
        uint32_t n = 0;
        for_each([&](uint32_t) { ++n; });
        return n;
    }
    template <class F>
    void for_each(F &&f) const {
        for (uint32_t w = 0; w < 64; ++w) {
            for (uint64_t bits = words[w]; bits != 0ULL; bits &= bits - 1ULL) f(w * 64u + ctz64(bits));
        }
    }
};

struct CharImage {
    static constexpr size_t kMaxContacts = 16;
    CharVirtualState120 state;
    std::array<CharVirtualContact88, kMaxContacts> contacts; // entries past state.contact_count are zero
};
static_assert(sizeof(CharImage) == 120 + 16 * 88, "CharImage must have no padding");
constexpr size_t kMaxSavedCharacters = 128;
inline size_t character_bytes(const CharImage &c) { return sizeof(c.state) + c.state.contact_count * sizeof(CharVirtualContact88); }

struct ByteWriter {
    uint8_t *dst;
    size_t cap;
    size_t pos = 0;
    bool failed = false;
    template <class T>
    void put(T v) {
        if (failed || cap - pos < sizeof(T)) {
            failed = true;
            return;
        }
        std::memcpy(dst + pos, &v, sizeof(T));
        pos += sizeof(T);
    }
};
struct ByteReader {
    const uint8_t *src;
    size_t n;
    size_t pos = 0;
    bool failed = false;
    template <class T>
    T get() {
        T v{};
        if (failed || n - pos < sizeof(T)) {
            failed = true;
            return v;
        }
        std::memcpy(&v, src + pos, sizeof(T));
        pos += sizeof(T);
        return v;
    }
    const uint8_t *take(size_t count) {
        if (failed || n - pos < count) {
            failed = true;
            return nullptr;
        }
        const uint8_t *p = src + pos;
        pos += count;
        return p;
    }
};

// mask u16, then the XOR of each 8-byte word that differs.
template <class Record>
inline void put_word_record(ByteWriter &w, const Record &cur, const Record &old) {
    constexpr size_t kWords = sizeof(Record) / 8;
    static_assert(sizeof(Record) % 8 == 0 && kWords <= 16, "a record must be 1 to 16 whole words");
    std::array<uint64_t, kWords> a, b;
    std::memcpy(a.data(), &cur, sizeof(Record));
    std::memcpy(b.data(), &old, sizeof(Record));
    uint16_t mask = 0;
    for (size_t k = 0; k < kWords; ++k) {
        if (a[k] != b[k]) mask = static_cast<uint16_t>(mask | (1u << k));
    }
    w.put(mask);
    for (size_t k = 0; k < kWords; ++k) {
        if (a[k] != b[k]) w.put(a[k] ^ b[k]);
    }
}
template <class Record>
inline bool apply_word_record(ByteReader &r, Record &io) {
    constexpr size_t kWords = sizeof(Record) / 8;
    std::array<uint64_t, kWords> a;
    std::memcpy(a.data(), &io, sizeof(Record));
    const uint16_t mask = r.get<uint16_t>();
    if (kWords < 16 && (static_cast<uint32_t>(mask) >> kWords) != 0) return false;
    for (size_t k = 0; k < kWords; ++k) {
        if ((mask & (1u << k)) == 0) continue;
        const uint64_t x = r.get<uint64_t>();
        if (x == 0) return false; // a set bit names a word that differs
        a[k] ^= x;
    }
    if (r.failed) return false;
    std::memcpy(&io, a.data(), sizeof(Record));
    return true;
}

// Every field of a record has a meaning, and what has none is zero (D40 part 5, "Values").
inline RecordStatus check_character(const CharImage &c) {
    if (c.state.contact_count > CharImage::kMaxContacts) return RecordStatus::TooManyContactRows;
    if (c.state.pad != 0 || c.state.ground_state > 3 || c.state.ground_source > 2 || c.state.flags > 3) return RecordStatus::NotCanonical;
    for (size_t k = 0; k < c.contacts.size(); ++k) {
        const CharVirtualContact88 &q = c.contacts[k];
        static constexpr CharVirtualContact88 kZero{};
        if (k >= c.state.contact_count) {
            if (std::memcmp(&q, &kZero, sizeof(q)) != 0) return RecordStatus::NotCanonical;
        } else if ((q.pad[0] | q.pad[1] | q.pad[2] | q.pad[3]) != 0 || q.motion_type_b > 2 || q.flags > 31) {
            return RecordStatus::NotCanonical;
        }
    }
    return RecordStatus::Ok;
}

// Where the bytes of one delta went. The five parts add up to its length.
struct DeltaParts {
    size_t head = 0; // dirty set
    size_t bodies = 0;
    size_t contacts = 0;
    size_t constraints = 0;
    size_t characters = 0; // with the slot mask
};

// Contacts, matched by pair key. An XOR at equal offsets would lose the whole rest of the stream when one
// pair appears or goes away. Both streams ascend in the key (one u64), and the decoder has the newer one.
//
// Stream of Jolt 5.7.0 (ContactConstraintManager.cpp, ManifoldCache::SaveState), after the 1-byte
// part tag: u32 pair count; per pair the key (2 x u32), 24 B of cached pose, u32 manifold count and
// per manifold a 16 B key, a u16 point count, 24 B and 28 B per point; then u32 CCD count and keys.
//
// Code: ops in key order. 0x00..0x7F: tag + 1 equal pairs. 0x80: the pair is in both and differs. 0x81: only
// in the newer stream. 0x82: only in the older one. 0xFF: end of the pairs; the CCD tail follows as one item.
// Tags 0x80, 0x82 and 0xFF are followed by code_len u16, old_len u16 and the byte code.
struct ContactPairs {
    static constexpr size_t kHead = 5; // tag and pair count
    const uint8_t *data;
    size_t size;
    size_t pos = kHead;
    uint32_t left = 0;
    bool bad = false;

    ContactPairs(const uint8_t *d, size_t n) : data(d), size(n) {
        if (n < kHead) bad = true;
        else std::memcpy(&left, d + 1, 4);
    }
    // Jolt sorts by the pair as one u64 (BodyPair::operator <), so body B leads on a little-endian CPU.
    uint64_t key() const {
        uint64_t k;
        std::memcpy(&k, data + pos, 8);
        return k;
    }
    uint32_t body_a() const { return static_cast<uint32_t>(key()); }
    uint32_t body_b() const { return static_cast<uint32_t>(key() >> 32); }
    // Bytes of the pair at pos, or 0 when the stream is cut or malformed.
    size_t length() const {
        size_t at = pos + 36;
        if (left == 0 || at > size) return 0;
        uint32_t manifolds;
        std::memcpy(&manifolds, data + pos + 32, 4);
        for (uint32_t m = 0; m < manifolds; ++m) {
            if (at + 42 > size) return 0;
            uint16_t points;
            std::memcpy(&points, data + at + 16, 2);
            at += 42 + static_cast<size_t>(points) * 28;
            if (at > size) return 0;
        }
        return at - pos;
    }
    void next(size_t len) {
        pos += len;
        --left;
    }
};

inline bool encode_contacts_by_key(Span<const uint8_t> cur, Span<const uint8_t> old, uint8_t *dst, size_t cap, size_t &out_len) {
    ContactPairs a(cur.data, cur.size), b(old.data, old.size);
    if (a.bad || b.bad || a.data[0] != b.data[0]) return false;
    ByteWriter w{dst, cap};
    const auto put_code = [&](const uint8_t *x, size_t xn, const uint8_t *y, size_t yn) {
        const size_t at = w.pos;
        w.put(static_cast<uint16_t>(0));
        w.put(static_cast<uint16_t>(yn));
        size_t code = 0;
        if (yn > 0xFFFFu || w.failed || !encode_xor_words(x, xn, y, yn, dst + w.pos, w.cap - w.pos, code) || code > 0xFFFFu) return false;
        w.pos += code;
        const uint16_t code16 = static_cast<uint16_t>(code);
        std::memcpy(dst + at, &code16, 2);
        return true;
    };
    uint8_t run = 0; // equal pairs not written yet
    const auto flush = [&] {
        if (run != 0) w.put(static_cast<uint8_t>(run - 1));
        run = 0;
    };
    while (a.left != 0 || b.left != 0) {
        const size_t an = a.left != 0 ? a.length() : 0, bn = b.left != 0 ? b.length() : 0;
        if ((a.left != 0 && an == 0) || (b.left != 0 && bn == 0)) return false;
        const bool take_a = b.left == 0 || (a.left != 0 && a.key() <= b.key());
        const bool take_b = a.left == 0 || (b.left != 0 && b.key() <= a.key());
        const uint8_t *ap = a.data + a.pos, *bp = b.data + b.pos;
        if (take_a && take_b && an == bn && std::memcmp(ap, bp, an) == 0) {
            if (++run == 128) flush();
        } else {
            flush();
            w.put(static_cast<uint8_t>(take_a && take_b ? 0x80u : take_a ? 0x81u : 0x82u));
            if (take_b && !put_code(ap, take_a ? an : 0, bp, bn)) return false;
        }
        if (take_a) a.next(an);
        if (take_b) b.next(bn);
    }
    flush();
    w.put(static_cast<uint8_t>(0xFFu));
    if (!put_code(a.data + a.pos, a.size - a.pos, b.data + b.pos, b.size - b.pos) || w.failed) return false;
    out_len = w.pos;
    return true;
}

// Turns the newer contact stream into the older one. `out` has exactly the length that the delta names.
inline bool apply_contacts_by_key(const uint8_t *src, size_t len, Span<const uint8_t> cur, Span<uint8_t> out) {
    ContactPairs a(cur.data, cur.size);
    if (a.bad || out.size < ContactPairs::kHead) return false;
    ByteReader r{src, len};
    out[0] = cur[0];
    size_t at = ContactPairs::kHead;
    uint32_t pairs = 0;
    uint64_t last = 0;  // key of the pair written last; no pair has the key 0
    bool short_run = false; // a run of less than 128 equal pairs just ended
    const auto ascending = [&](size_t from) { // the pair that was just written at `from`
        uint64_t key;
        if (at - from < 8) return false;
        std::memcpy(&key, out.data + from, 8);
        const bool ok = key > last;
        last = key;
        return ok;
    };
    const auto read_code = [&](const uint8_t *base, size_t base_n) {
        const size_t code_n = r.get<uint16_t>(), old_n = r.get<uint16_t>();
        const uint8_t *code = r.take(code_n);
        if (code == nullptr || old_n > out.size - at || !decode_xor_words(code, code_n, base, base_n, out.data + at, old_n)) return false;
        at += old_n;
        return true;
    };
    while (true) {
        const uint8_t tag = r.get<uint8_t>();
        if (r.failed) return false;
        if (tag == 0xFFu) break;
        if (tag < 0x80u) {
            if (short_run) return false;
            short_run = tag != 0x7Fu;
            for (uint32_t k = 0; k <= tag; ++k, ++pairs) {
                const size_t n = a.length(), from = at;
                if (n == 0 || n > out.size - at) return false;
                std::memcpy(out.data + at, a.data + a.pos, n);
                at += n;
                a.next(n);
                if (!ascending(from)) return false;
            }
            continue;
        }
        if (tag > 0x82u) return false;
        short_run = false;
        const size_t n = tag == 0x82u ? 0 : a.length(), from = at;
        if (tag != 0x82u && n == 0) return false;
        const uint8_t *base = a.data + a.pos;
        if (tag != 0x81u) {
            if (!read_code(base, n) || !ascending(from)) return false;
            ++pairs;
        } else {
            last = a.key(); // the next pair that is written comes after it
        }
        // A changed pair keeps its key and differs. A pair that only the older stream has is not the next one of the newer.
        if (tag == 0x80u && (std::memcmp(base, out.data + from, 8) != 0 || (at - from == n && std::memcmp(base, out.data + from, n) == 0))) return false;
        if (tag == 0x82u && a.left != 0 && a.length() != 0 && last >= a.key()) return false;
        if (tag != 0x82u) a.next(n);
    }
    if (a.left != 0 || !read_code(a.data + a.pos, a.size - a.pos) || r.pos != len || at != out.size) return false;
    std::memcpy(out.data + 1, &pairs, 4);
    return true;
}

} // namespace sapphire::jolt_v2
