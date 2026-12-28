// Functional probe of the two-tier DeltaRingV4 form: one first-in, first-out byte pool in two
// parts, 81,920 B inside NetRollbackRingV3 and an extension, with 64-bit cursors that never wrap.
// A tick has no fixed share of the pool. It needs 10,240 B free for its gameplay log, uses what it
// writes, and a physics delta of any length may follow the log. A record may cross the seam between
// the parts and the end of the pool.
// It checks record sizes, the stripe fallback and exact rollback. It has no timing, no SZV-512
// compression of the stripes, and the deltas are opaque bytes, so it does not accept NW2.
//
// A record is the old bytes, padded with zeros to 4 B, then its header. Little-endian.
//   UndoSpanHdr8    row u32, len_words u16, field_id u8, domain u8
//   UndoRangeHdr12  start_idx u32, byte_len u32, flags u16 (zero), array_id u8, domain u8
// The last byte of both is the domain. Its bit 7 is 0 for a span and 1 for a range, so a reverse
// reader knows the header size before it reads the header.
// Tier 2 is a range over one raw 512 B stripe in the reserved domain 127, with the stripe number
// in start_idx. When a record and one stripe for each place it touches would no longer fit, the
// stripes are saved once. Later writes to a saved stripe cost 0 B in that tick. This rule waits
// until the tick is almost full, so it saves one hot stripe. Two hot stripes still exhaust the
// tick and go to lockstep. The first 16 B of a log are kept free for the frame header.
#pragma once

#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <utility>
#include <vector>

namespace undo {

struct UndoSpanHdr8 { uint32_t row; uint16_t len_words; uint8_t field_id, domain; };
struct UndoRangeHdr12 { uint32_t start_idx, byte_len; uint16_t flags; uint8_t array_id, domain; };
static_assert(sizeof(UndoSpanHdr8) == 8 && offsetof(UndoSpanHdr8, len_words) == 4
              && offsetof(UndoSpanHdr8, field_id) == 6 && offsetof(UndoSpanHdr8, domain) == 7);
static_assert(sizeof(UndoRangeHdr12) == 12 && offsetof(UndoRangeHdr12, byte_len) == 4
              && offsetof(UndoRangeHdr12, flags) == 8 && offsetof(UndoRangeHdr12, array_id) == 10
              && offsetof(UndoRangeHdr12, domain) == 11);

class TwoTierUndoProbe {
public:
    using Byte = uint8_t;
    using U = uint32_t;
    static constexpr U ticks = 8, reserve = 10240, ringPart = 81920, ringOther = 16384, stripe = 512;
    static constexpr U mobileExtension = 262144, desktopExtension = 1490944;
    static constexpr U frameHeader = 16, maxWords = 128, domains = 127;
    static constexpr U stripeRecord = stripe + sizeof(UndoRangeHdr12);
    static constexpr U maxStripes = (reserve - frameHeader) / stripeRecord;
    // Row r of a field is `words` words at base + r * stride. Element i of an array is `stride` bytes.
    struct Field { U base, stride, rows; uint16_t words; };
    struct Array { U base, stride, count; };

    // The index in each table stands for (domain << 8 | id). Every extent is validated here once.
    TwoTierUndoProbe(Byte* image, U size, std::vector<Field> fields, std::vector<Array> arrays,
                     U extension = mobileExtension, uint64_t first = 0)  // first: where both cursors start
        : image(image), size(size), fields(std::move(fields)), arrays(std::move(arrays)),
          ring(ringPart + ringOther, 0xcd), more(extension), head(first), tail(first) {
        ready = image && size && size % stripe == 0
            && this->fields.size() <= domains * 256 && this->arrays.size() <= domains * 256;
        for (auto& f : this->fields)
            ready &= f.words && f.words <= maxWords && f.stride >= 4u * f.words && f.rows
                && fits(f.base, uint64_t(f.rows - 1) * f.stride + 4u * f.words);
        for (auto& a : this->arrays) ready &= a.stride && fits(a.base, uint64_t(a.stride) * a.count);
    }

    bool begin() {
        if (!ready || open || held == ticks || room() < reserve) return false;
        end = frameHeader;
        saved = 0;
        return open = true;
    }

    bool writeField(U id, U row, const Byte* src) {
        if (!open) return false;
        if (id >= fields.size() || row >= fields[id].rows) return fail();
        const Field& f = fields[id];
        const UndoSpanHdr8 h{row, f.words, uint8_t(id), uint8_t(id >> 8)};
        return write(f.base + row * f.stride, src, 4u * f.words, h);
    }

    bool writeRange(U id, U first, U n, const Byte* src) {
        if (!open) return false;
        if (id >= arrays.size()) return fail();
        const Array& a = arrays[id];
        if (!n || first > a.count || n > a.count - first) return fail();
        const UndoRangeHdr12 h{first, n * a.stride, 0, uint8_t(id), uint8_t(id >> 8 | rangeTag)};
        return write(a.base + first * a.stride, src, n * a.stride, h);
    }

    // Bytes of the closed log, with its 16 B frame header.
    U commit() {
        if (!open) return 0;
        entry[(oldest + held++) % ticks] = {head, end, 0};
        head += end;
        open = false;
        return end;
    }

    // The most bytes that a physics delta may take. The log of the next tick keeps its reservation.
    U deltaRoom() const { return room() > reserve ? room() - reserve : 0; }

    // The physics delta of the newest tick, after its log. Refused before a byte is written if it does not fit.
    bool storeDelta(const Byte* src, U n) {
        if (open || !held || !n || newestEntry().delta || n > deltaRoom()) return false;
        put(head, src, n);
        entry[(oldest + held - 1) % ticks].delta = n;
        head += n;
        return true;
    }

    // Undo the newest committed tick. A bad record leaves the image and the tick as they were.
    bool rollback() {
        if (open || !held) return false;
        const Entry e = newestEntry();
        if (!restore(e.begin, e.log)) return false;
        head = e.begin;
        --held;
        return true;
    }

    // Retire the oldest tick once its inputs are confirmed.
    bool confirm() {
        if (open || !held) return false;
        const Entry& e = entry[oldest];
        tail = e.begin + e.log + e.delta;
        oldest = (oldest + 1) % ticks;
        --held;
        return true;
    }

    U usedNow() const { return end; }
    U savedNow() const { return saved; }
    U poolSize() const { return U(ringPart + more.size()); }
    U room() const { return poolSize() - U(head - tail); }
    uint64_t cursor() const { return head; }
    bool otherUntouched() const { return std::all_of(ring.begin() + ringPart, ring.end(), [](Byte b) { return b == 0xcd; }); }
    // Byte `at` of the newest committed tick, log first and then delta. Tests read and damage it.
    Byte* newest(U at) {
        return open || !held || at >= newestEntry().log + newestEntry().delta ? nullptr : byte(newestEntry().begin + at);
    }
    std::pair<std::vector<Byte>, std::vector<Byte>> pool() const { return {ring, more}; }

private:
    static constexpr uint8_t rangeTag = 0x80, stripeDomain = 0xFF;
    struct Record { U start, n, whole; };  // whole: padded old bytes and header
    struct Entry { uint64_t begin; U log, delta; };
    Byte* image;
    U size;
    std::vector<Field> fields;
    std::vector<Array> arrays;
    std::vector<Byte> ring, more;  // NetRollbackRingV3, whose other bytes must never change, and the extension
    std::array<Entry, ticks> entry{};
    uint64_t head, tail;
    std::array<U, maxStripes> kept{};
    U oldest{}, held{}, end{}, saved{};
    bool ready{}, open{};

    static constexpr uint64_t padded(uint64_t n) { return (n + 3) & ~uint64_t(3); }
    bool fits(U start, uint64_t n) const { return start <= size && n <= size - start; }
    bool isKept(U s) const {
        for (U i = 0; i < saved; ++i) if (kept[i] == s) return true;
        return false;
    }

    const Entry& newestEntry() const { return entry[(oldest + held - 1) % ticks]; }
    Byte* byte(uint64_t cursor) {
        const U at = U(cursor % poolSize());
        return at < ringPart ? &ring[at] : &more[at - ringPart];
    }
    // f(bytes, count) for each connected piece of n bytes from the cursor.
    template<class F> void pieces(uint64_t cursor, U n, F&& f) {
        while (n) {
            const U at = U(cursor % poolSize());
            const U one = std::min(n, (at < ringPart ? ringPart : poolSize()) - at);
            f(byte(cursor), one);
            cursor += one, n -= one;
        }
    }
    void put(uint64_t cursor, const Byte* src, U n) {
        pieces(cursor, n, [&](Byte* p, U k) { std::memcpy(p, src, k); src += k; });
    }
    void get(uint64_t cursor, void* dst, U n) {
        auto* to = static_cast<Byte*>(dst);
        pieces(cursor, n, [&](Byte* p, U k) { std::memcpy(to, p, k); to += k; });
    }

    template<class H> void push(U start, U n, const H& h) {
        static constexpr Byte zero[4]{};
        Byte bytes[sizeof h];
        std::memcpy(bytes, &h, sizeof h);
        const U body = U(padded(n));
        put(head + end, image + start, n);
        put(head + end + n, zero, body - n);
        put(head + end + body, bytes, sizeof h);
        end += body + sizeof h;
    }

    template<class H> bool write(U start, const Byte* src, U n, const H& h) {
        const U first = start / stripe, last = (start + n - 1) / stripe;
        uint64_t missing = 0;
        for (U s = first; s <= last; ++s) missing += !isKept(s);
        if (missing) {
            if (end + padded(n) + sizeof h + missing * stripeRecord <= reserve) {
                push(start, n, h);
            } else {
                if (end + missing * stripeRecord > reserve) return fail();
                for (U s = first; s <= last; ++s) if (!isKept(s)) {
                    push(s * stripe, stripe, UndoRangeHdr12{s, stripe, 0, 0, stripeDomain});
                    kept[saved++] = s;
                }
            }
        }
        std::memcpy(image + start, src, n);
        return true;
    }

    // Decode the record that ends at p of the log. Reject an unknown domain, field, row, length or flag.
    bool decode(uint64_t from, U p, Record& r) {
        const U room = p - frameHeader;
        if (room < sizeof(UndoSpanHdr8)) return false;
        U header;
        if (!(*byte(from + p - 1) & rangeTag)) {
            UndoSpanHdr8 h;
            header = sizeof h;
            get(from + p - header, &h, header);
            const U id = U(h.domain) << 8 | h.field_id;
            if (id >= fields.size() || h.row >= fields[id].rows || h.len_words != fields[id].words) return false;
            r.start = fields[id].base + h.row * fields[id].stride;
            r.n = 4u * h.len_words;
        } else {
            UndoRangeHdr12 h;
            header = sizeof h;
            if (room < header) return false;
            get(from + p - header, &h, header);
            if (h.flags || !h.byte_len) return false;
            r.n = h.byte_len;
            if (h.domain == stripeDomain) {
                if (h.array_id || h.byte_len != stripe || h.start_idx >= size / stripe) return false;
                r.start = h.start_idx * stripe;
            } else {
                const U id = U(h.domain & ~rangeTag) << 8 | h.array_id;
                if (id >= arrays.size()) return false;
                const Array& a = arrays[id];
                if (h.byte_len % a.stride || h.start_idx > a.count
                    || h.byte_len / a.stride > a.count - h.start_idx) return false;
                r.start = a.base + h.start_idx * a.stride;
            }
        }
        const uint64_t whole = padded(r.n) + header;
        if (whole > room) return false;
        r.whole = U(whole);
        return true;
    }

    // Check every record of the log, then replay in reverse. No byte moves if one is bad.
    bool restore(uint64_t from, U stop) {
        Record r;
        for (U p = stop; p > frameHeader; p -= r.whole) if (!decode(from, p, r)) return false;
        for (U p = stop; p > frameHeader; p -= r.whole) {
            decode(from, p, r);
            get(from + p - r.whole, image + r.start, r.n);
        }
        return true;
    }

    // A tick that does not fit is undone whole. The caller then steps in lockstep.
    bool fail() {
        restore(head, end);
        open = false;
        end = 0;
        return false;
    }
};
}  // namespace undo
