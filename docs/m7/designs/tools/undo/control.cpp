#include "two_tier.hpp"
#include "writer.hpp"
#include <array>
#include <chrono>
#include <cstdlib>
#include <iostream>
#include <vector>

using namespace undo;
using Bytes = std::vector<Byte>;
using Clock = std::chrono::steady_clock;

static_assert(Writer<0>::peak == 9286 && Writer<0>::cap == 9);
static_assert(Writer<512>::peak == 9852 && Writer<512>::cap == 18);
static_assert(Writer<64>::peak == 9922 && Writer<64>::cap == 19);

#define CHECK(c) do { if (!(c)) { std::cerr << "Failed at line " << __LINE__ << ": " #c "\n"; std::abort(); } } while (0)

U number() {
    U v;
    CHECK(std::cin.read(reinterpret_cast<char*>(&v),sizeof v));
    return v;
}

Bytes blob() {
    Bytes bytes(number());
    if (!bytes.empty()) CHECK(std::cin.read(reinterpret_cast<char*>(bytes.data()),bytes.size()));
    return bytes;
}

// Trusted test data from control.py. Harness allocations are outside the writer.
struct Store { U start; Bytes data; };
struct Trace {
    U start = number(), touched = number(), swaps = number();
    Bytes before = blob(), after = before, expected = blob();
    std::vector<Store> stores;
    Bytes image = before;
    Bytes memory = Bytes(ringSize, 0xcd);

    Trace() {
        for (U i = number(); i; --i) {
            stores.push_back({number(),blob()});
            auto& s = stores.back();
            if (s.start <= after.size() && s.data.size() <= after.size() - s.start)
                std::copy(s.data.begin(),s.data.end(),after.begin()+s.start);
        }
    }

    template<class W> bool apply(W& w) {
        CHECK(w.begin({memory.data(),start},reserve,image.data(),image.size()));
        for (auto& s : stores)
            if (!w.store(s.start,s.data.data(),s.data.size())) return false;
        return true;
    }
    void verify(U used) {
        CHECK(used == expected.size() && image == after);
        for (U j = 0; j < used; ++j) CHECK(memory[(start+j)%ringSize] == expected[j]);
    }
    template<class W> void test() {
        W w;
        for (U free : {reserve-1, ringSize-65862, ringSize+1})
            CHECK(!w.begin({memory.data(),start},free,image.data(),image.size()));
        CHECK(!w.begin({memory.data(),start},reserve,image.data(),UINT32_MAX / slot * stripe+1));
        bool accepted = apply(w);
        CHECK(accepted == (!expected.empty() && touched <= W::cap));
        if (accepted) {
            U used = w.seal();
            verify(used);
            CHECK(!w.store(0,nullptr,0) && !w.seal());
            for (U j = used; j < W::peak; ++j) memory[(start+j)%ringSize] = 0xed;
            CHECK(w.restore() && image == before);
            CHECK(apply(w) && w.restore() && image == before);
            for (U cut = 0; cut <= touched; ++cut) {
                CHECK(apply(w) && !w.seal(cut) && image == before);
            }
            for (U cut = 1; cut <= swaps; ++cut)
                CHECK(apply(w) && !w.seal(UINT32_MAX,cut) && image == before);
        }
        CHECK(!w.restore() && image == before);
        for (U j = W::peak; j < ringSize; ++j) CHECK(memory[(start+j)%ringSize] == 0xcd);
        std::fill(memory.begin(),memory.end(),0xcd);
    }

    void testFieldLog() {
        FieldDeltaLogProbe w;
        for (U free : {reserve-1, ringSize-65862, ringSize+1})
            CHECK(!w.begin({memory.data(),start},free,image.data(),image.size()));
        CHECK(!w.begin({memory.data(),start},reserve,image.data(),UINT32_MAX / slot * stripe+1));
        U needed = header;
        bool validRange = true;
        for (auto& s : stores) {
            if (s.start > before.size() || s.data.size() > before.size() - s.start) {
                validRange = false;
                break;
            }
            if (!s.data.empty()) {
                U meta = (s.data.size() <= 255 && s.start < (1u << 24)) ? 4u : 12u;
                needed += U(s.data.size()) + meta;
            }
        }
        bool accepted = apply(w);
        CHECK(accepted == (validRange && needed <= reserve));
        if (accepted) {
            U used = w.seal();
            CHECK(used == needed && image == after);
            CHECK(!w.store(0,nullptr,0) && !w.seal());
            for (U j = used; j < FieldDeltaLogProbe::peak; ++j) memory[(start+j)%ringSize] = 0xed;
            CHECK(w.restore() && image == before);
            CHECK(apply(w) && w.restore() && image == before);
        }
        CHECK(!w.restore() && image == before);
        for (U j = FieldDeltaLogProbe::peak; j < ringSize; ++j) CHECK(memory[(start+j)%ringSize] == 0xcd);
        std::fill(memory.begin(),memory.end(),0xcd);
    }
};

void testFieldLogStripes() {
    // Verify FieldDeltaLogProbe eliminates the 19-stripe cliff across 64 and 222 distinct stripes,
    // including physical ring wrap and overlapping updates, with 100% exact restore parity.
    for (U stripes : {64u, 222u}) {
        const U imgSize = stripes * stripe;
        Bytes before(imgSize);
        for (U i = 0; i < imgSize; ++i) before[i] = Byte((i * 131u + 17u) & 0xFFu);
        Bytes image = before;
        Bytes memory(ringSize, 0xcd);
        U start = ringSize - 37; // force wrap immediately inside header/payload
        FieldDeltaLogProbe w;
        CHECK(w.begin({memory.data(), start}, reserve, image.data(), imgSize));
        for (U s = 0; s < stripes; ++s) {
            Byte val[4] = {Byte(s), Byte(s ^ 0x5au), Byte(s + 3u), Byte(~s)};
            CHECK(w.store(s * stripe + (s & 63u), val, 4));
        }
        U used = w.seal();
        CHECK(used == header + stripes * 8u && used <= reserve);
        CHECK(image != before);
        CHECK(w.restore() && image == before);
        for (U j = FieldDeltaLogProbe::peak; j < ringSize; ++j)
            CHECK(memory[(start + j) % ringSize] == 0xcd);
    }
}

void testRepeatedField() {
    // 1,400 four-byte writes to one field in one tick. The field log keeps every preimage and
    // runs out. The stripe writer and the two-tier probe save the stripe once.
    constexpr U writes = 1400, size = 1024;
    Bytes before(size);
    for (U i = 0; i < size; ++i) before[i] = Byte(i * 37u + 5u);
    Bytes image = before, memory(ringSize);
    auto accepted = [&](auto& w) {
        CHECK(w.begin({memory.data(), 0}, reserve, image.data(), size));
        for (U i = 0; i < writes; ++i) if (!w.store(516, reinterpret_cast<const Byte*>(&i), 4)) return i;
        return writes;
    };
    FieldDeltaLogProbe log;
    CHECK(accepted(log) == 1278 && image == before);
    Writer<64> stripes;
    CHECK(accepted(stripes) == writes && stripes.seal() && stripes.restore() && image == before);

    TwoTierUndoProbe two(image.data(), size, {{516, 4, 1, 1}, {0, 4, 1, 1}}, {});
    CHECK(two.begin());
    for (U i = 0; i < writes; ++i) {
        CHECK(two.writeField(0, 0, reinterpret_cast<const Byte*>(&i)));
        // 808 records of 12 B leave room for the stripe. The next write saves it and later ones are free.
        CHECK(two.usedNow() == (i < 808 ? 16 + 12 * (i + 1) : 10236u) && two.savedNow() == U(i >= 808));
    }
    CHECK(two.commit() == 10236 && two.rollback() && image == before);
    // The full tick has no room for another stripe. It is undone whole, before the write.
    CHECK(two.begin());
    for (U i = 0; i < writes; ++i) CHECK(two.writeField(0, 0, reinterpret_cast<const Byte*>(&i)));
    CHECK(!two.writeField(1, 0, before.data()) && image == before && !two.commit());
    // So two hot fields in different stripes still fill a tick: 808 records, one stripe, then a refusal.
    CHECK(two.begin());
    U pairs = 0;
    while (two.writeField(pairs & 1, 0, before.data())) ++pairs;
    CHECK(pairs == 809 && image == before);
}

void testUndoHeaders() {
    // One field and one array of 100,000 rows, more than a u16 can name. Word 0 of each 16 B row is
    // field (0, 0) and word 1 is field (1, 2), which has the table index 258.
    constexpr U rows = 100000, size = rows * 16;
    using P = TwoTierUndoProbe;
    std::vector<P::Field> fields(259, {0, 16, rows, 1});
    fields[258] = {4, 16, rows, 1};
    Bytes image(size), data(64, 0xa7);
    for (U i = 0; i < size; ++i) image[i] = Byte(i * 29u + (i >> 9));
    const Bytes before = image;
    P probe(image.data(), size, fields, {{0, 16, rows}, {1, 3, 1000}});
    auto same = [&](U at, std::vector<Byte> want) {
        for (Byte b : want) if (*probe.newest(at++) != b) return false;
        return true;
    };

    // Row 99,999 restores. 99,999 = 0x0001869f.
    CHECK(probe.begin() && probe.writeField(0, rows - 1, data.data()));
    CHECK(!std::memcmp(&image[size - 16], data.data(), 4) && probe.commit() == 16 + 12);
    CHECK(same(16, Bytes(before.end() - 16, before.end() - 12)));
    CHECK(same(20, {0x9f, 0x86, 1, 0, 1, 0, 0, 0}));
    CHECK(probe.rollback() && image == before);

    // A span after a range after a span unwinds in order. All three overlap at the last rows.
    CHECK(probe.begin() && probe.writeField(258, rows - 1, data.data()));
    std::fill(data.begin(), data.end(), Byte(0x31));
    CHECK(probe.writeRange(0, rows - 3, 3, data.data()));
    std::fill(data.begin(), data.end(), Byte(0x52));
    CHECK(probe.writeField(258, rows - 1, data.data()));
    CHECK(probe.commit() == 16 + 12 + (48 + 12) + 12);
    CHECK(same(20, {0x9f, 0x86, 1, 0, 1, 0, 2, 1}));
    CHECK(same(28 + 48, {0x9d, 0x86, 1, 0, 48, 0, 0, 0, 0, 0, 0, 0x80}));
    CHECK(same(88, {0x31, 0x31, 0x31, 0x31}));
    CHECK(probe.rollback() && image == before);

    // A range of 9 B is padded with zeros to 12 B.
    CHECK(probe.begin() && probe.writeRange(1, 999, 1, data.data()) && probe.writeRange(1, 5, 3, data.data()));
    CHECK(probe.commit() == 16 + (4 + 12) + (12 + 12));
    CHECK(same(32 + 9, {0, 0, 0, 5, 0, 0, 0, 9, 0, 0, 0, 0, 0, 1, 0x80}));
    CHECK(probe.rollback() && image == before);

    // An unknown domain, field, row, length or flag faults before any write, also behind a good record.
    CHECK(probe.begin() && probe.writeField(258, 7, data.data()) && probe.writeRange(0, 9, 2, data.data())
          && probe.writeField(0, rows - 1, data.data()));
    CHECK(probe.commit() == 16 + 12 + (32 + 12) + 12);
    const Bytes after = image;
    struct Damage { U at; Byte value; };
    for (Damage d : {
             Damage{83, 2}, {83, 0x7f}, {83, 0x80}, {83, 0xff},           // span: domain, tag
             {80, 0}, {80, 2}, {81, 1}, {78, 2},                          // span: length, row
             {71, 0x81}, {71, 0xff}, {71, 0}, {70, 2}, {68, 1}, {69, 1},  // range: domain, tag, array, flags
             {64, 0}, {64, 33}, {64, 48}, {67, 1}, {62, 2},               // range: length, start
             {27, 2}, {26, 3}, {24, 2}}) {                                // first record, checked last: domain, field, length
        Byte& at = *probe.newest(d.at);
        const Byte good = at;
        CHECK(good != d.value);
        at = d.value;
        CHECK(!probe.rollback() && image == after);
        at = good;
    }
    CHECK(probe.rollback() && image == before);

    // Requests outside the tables are refused before a write, and the tick is undone.
    for (U bad = 0; bad < 3; ++bad) {
        CHECK(probe.begin() && probe.writeField(0, 1, data.data()));
        CHECK(!(bad == 0 ? probe.writeField(0, rows, data.data())
                : bad == 1 ? probe.writeField(259, 0, data.data())
                           : probe.writeRange(0, rows - 1, 2, data.data())));
        CHECK(image == before);
    }
    P narrow(image.data(), size, {{0, 4, 1, 2}}, {}), past(image.data(), size, {{8, 16, rows, 3}}, {}),
        longSpan(image.data(), size, {{0, 516, 1, 129}}, {});
    CHECK(!narrow.begin() && !past.begin() && !longSpan.begin());
}

void testUndoPool() {
    // One byte pool in two parts with one cursor: exact fit, refusals that write nothing, and a tick
    // at every place around the seam and the end.
    using P = TwoTierUndoProbe;
    constexpr U size = 8 * stripe;
    const Bytes data(size, 0x5a), delta(P::ringPart + P::desktopExtension, 0xa5);
    for (U extension : {0u, P::mobileExtension, P::desktopExtension}) {
        Bytes image(size);
        for (U i = 0; i < size; ++i) image[i] = Byte(i * 31u + 7u);
        const Bytes before = image;
        P probe(image.data(), size, {{0, 8, 512, 1}}, {{3, 9, 400}}, extension);
        const U pool = P::ringPart + extension;
        CHECK(probe.poolSize() == pool && pool == (extension ? extension == P::mobileExtension ? 344064u : 1572864u : 81920u));
        auto tick = [&](U d) { return probe.begin() && probe.commit() == P::frameHeader && (!d || probe.storeDelta(delta.data(), d)); };
        CHECK(!probe.storeDelta(delta.data(), 1));  // no tick
        CHECK(probe.begin() && !probe.storeDelta(delta.data(), 1));  // the tick is still open
        CHECK(probe.writeField(0, 1, data.data()) && probe.commit() == 28 && !probe.storeDelta(delta.data(), 0));
        const U most = probe.deltaRoom();
        const auto bytes = probe.pool();
        CHECK(most == pool - 28 - P::reserve);
        CHECK(!probe.storeDelta(delta.data(), most + 1) && probe.pool() == bytes && probe.room() == pool - 28);
        CHECK(probe.storeDelta(delta.data(), most) && !probe.storeDelta(delta.data(), 1));
        CHECK(probe.room() == P::reserve && !probe.deltaRoom());
        // The reservation is just enough for one more tick. After it, one byte is missing for the next.
        CHECK(tick(0) && probe.room() == P::reserve - P::frameHeader && !probe.deltaRoom());
        CHECK(!probe.begin() && !probe.storeDelta(delta.data(), 1));
        CHECK(probe.confirm() && probe.begin() && probe.commit() && probe.rollback() && probe.rollback());
        CHECK(probe.room() == pool && !probe.rollback() && image != before);
        image = before;
        // Eight ticks may be open, however much room is left.
        for (U i = 0; i < P::ticks; ++i) CHECK(tick(0));
        CHECK(probe.room() >= P::reserve && !probe.begin());
        for (U i = 0; i < P::ticks; ++i) CHECK(probe.rollback());
        CHECK(probe.room() == pool && !probe.rollback());

        // Put the start of a 100 B log `back` bytes before the seam and before the end. Every record,
        // header and delta is split at some place.
        for (U edge : {P::ringPart, pool}) for (U back = 0; back <= 140; ++back) {
            for (;;) {
                U gap = (edge + pool - back - U(probe.cursor() % pool)) % pool;
                if (!gap) break;
                if (gap < P::frameHeader) gap += pool;  // once more round
                CHECK(tick(std::min(gap - P::frameHeader, probe.deltaRoom() - P::frameHeader)) && probe.confirm());
            }
            CHECK(probe.begin() && probe.writeField(0, 5, data.data()) && probe.writeRange(0, 2, 5, data.data())
                  && probe.writeField(0, 6, data.data()) && probe.commit() == 16 + 12 + (48 + 12) + 12);
            for (U i = 0; i < 40; ++i) CHECK(probe.storeDelta(data.data(), 40) == !i);
            const Bytes after = image;
            const Bytes flags{0, 0, 0, 0x80};
            for (U i = 0; i < 4; ++i) CHECK(*probe.newest(84 + i) == flags[i]);
            for (U i = 0; i < 40; ++i) CHECK(*probe.newest(100 + i) == 0x5a);
            CHECK(!probe.newest(140));
            *probe.newest(87) = 0x81;  // an array that does not exist, behind a good record
            CHECK(!probe.rollback() && image == after);
            *probe.newest(87) = 0x80;
            CHECK(probe.rollback() && image == before && probe.otherUntouched());
        }

        // 2^32 is no multiple of a pool size. A cursor that is cut to 32 bits jumps to another place there, in the log
        // or in the delta of this tick.
        for (U back : {U(P::frameHeader), 20u, 60u, 100u, 5000u}) {
            const uint64_t start = (uint64_t(1) << 32) - back;
            P far(image.data(), size, {{0, 8, 512, 1}}, {{3, 9, 400}}, extension, start);
            Bytes ramp(pool);
            for (U i = 0; i < pool; ++i) ramp[i] = Byte(i % 251u);
            CHECK(far.begin() && far.writeField(0, 5, data.data()) && far.writeRange(0, 2, 5, data.data())
                  && far.writeField(0, 6, data.data()) && far.commit() == 100 && far.storeDelta(ramp.data(), 10000));
            CHECK(far.cursor() == start + 10100 && far.room() == pool - 10100);
            for (U i = 0; i < 4; ++i) CHECK(*far.newest(16 + i) == before[40 + i] && *far.newest(88 + i) == 0x5a);
            for (U i = 0; i < 45; ++i) CHECK(*far.newest(28 + i) == (i >= 19 && i < 23 ? 0x5a : before[21 + i]));
            for (U i = 0; i < 10000; ++i) CHECK(*far.newest(100 + i) == ramp[i]);
            // The next delta starts past 2^32 and takes all that is left, over the end of the pool.
            const U rest = far.deltaRoom() - P::frameHeader;
            CHECK(far.begin() && far.commit() == P::frameHeader && far.storeDelta(ramp.data(), rest) && far.room() == P::reserve);
            for (U i = 0; i < rest; ++i) CHECK(*far.newest(P::frameHeader + i) == ramp[i]);
            CHECK(far.rollback());
            for (U i = 0; i < 10000; ++i) CHECK(*far.newest(100 + i) == ramp[i]);
            CHECK(far.rollback() && image == before && far.cursor() == start && far.otherUntouched());
        }
    }
}

void testTwoTier() {
    // Random fields, ranges and overlaps against a full copy of the image for each open tick. A physics
    // delta of random length follows each log, and must come back unchanged.
    constexpr U size = 32 * stripe;
    using P = TwoTierUndoProbe;
    static_assert(P::reserve == reserve && P::frameHeader == header && P::maxStripes == 19);
    U seed = 0xd25;
    auto rnd = [&](U n) { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; return seed % n; };
    std::vector<P::Field> fields;
    for (U i = 0; i < 300; ++i) {
        const uint16_t words = uint16_t(1 + rnd(8));
        const U stride = 4 * (words + rnd(24)), base = 4 * rnd(size / 8);
        fields.push_back({base, stride, 1 + rnd((size - base - 4u * words) / stride + 1), words});
    }
    const std::vector<P::Array> arrays{{0, 48, 341}, {100, 6, 2000}, {7, 3, 5000}};
    Bytes image(size), data(4096);
    for (auto& b : image) b = Byte(rnd(256));
    P probe(image.data(), size, fields, arrays);
    struct Tick { Bytes start, delta; U log; };
    std::vector<Tick> history;
    auto back = [&] {
        const Tick& t = history.back();
        for (U i = 0; i < t.delta.size(); ++i) if (*probe.newest(t.log + i) != t.delta[i]) return false;
        if (probe.newest(t.log + U(t.delta.size())) || !probe.rollback() || image != t.start) return false;
        history.pop_back();
        return true;
    };
    U refused = 0, spilled = 0, full = 0, split = 0, window = 0;
    for (U round = 0; round < 1500; ++round) {
        // A tick needs one of eight entries and 10,240 B, whichever ends first.
        const bool tight = history.size() < P::ticks && probe.room() < P::reserve;
        full += tight;
        window += history.size() == P::ticks && probe.room() >= P::reserve;
        if (tight || history.size() == P::ticks) {
            CHECK(!probe.begin());
            if (rnd(2)) { CHECK(probe.confirm()); history.erase(history.begin()); }
        }
        for (U n = rnd(3) ? 0 : rnd(9); n && !history.empty(); --n) CHECK(back());
        if (history.size() == P::ticks || probe.room() < P::reserve) continue;
        const Bytes start = image;
        Bytes expected = image;
        CHECK(probe.begin() && !probe.rollback() && !probe.confirm() && !probe.newest(0) && !probe.storeDelta(data.data(), 1));
        bool ok = true;
        const bool hot = rnd(2);  // half the ticks repeat one row of one field
        const U hotRow = rnd(fields[0].rows);
        for (U n = rnd(2500); ok && n; --n) {
            for (U i = 0; i < 64; ++i) data[i] = Byte(rnd(256));
            U at, len;
            if (hot || rnd(8)) {
                const U id = hot ? 0 : rnd(U(fields.size()));
                const U row = hot ? hotRow : rnd(fields[id].rows);
                at = fields[id].base + row * fields[id].stride, len = 4u * fields[id].words;
                ok = probe.writeField(id, row, data.data());
            } else {
                const U id = rnd(3), first = rnd(arrays[id].count - 8), count = 1 + rnd(8);
                at = arrays[id].base + first * arrays[id].stride, len = count * arrays[id].stride;
                ok = probe.writeRange(id, first, count, data.data());
            }
            if (!ok) break;
            std::copy_n(data.begin(), len, expected.begin() + at);
            CHECK(probe.usedNow() <= P::reserve);
        }
        if (!ok) { ++refused; CHECK(image == start); continue; }
        CHECK(image == expected);
        spilled += probe.savedNow() != 0;
        const U from = U(probe.cursor() % probe.poolSize()), log = probe.commit();
        CHECK(log && log <= P::reserve);
        split += (from < P::ringPart && from + log > P::ringPart) || from + log > probe.poolSize();
        const U most = probe.deltaRoom(), kind = rnd(8);
        Bytes delta(kind < 2 ? 0 : kind == 2 ? most : rnd(120000));  // none, all that is left, or any length
        for (auto& b : delta) b = Byte(rnd(256));
        const bool fits = !delta.empty() && delta.size() <= most;
        CHECK(probe.storeDelta(delta.data(), U(delta.size())) == fits);
        if (!fits) delta.clear();
        if (fits) CHECK(probe.room() >= P::reserve);
        history.push_back({start, delta, log});
    }
    CHECK(refused > 100 && spilled > 100 && full > 10 && split > 10 && window > 10);
    while (!history.empty()) CHECK(back());
    CHECK(probe.otherUntouched());
    CHECK(!probe.rollback() && !probe.confirm());
    // Bad indices, ranges and extents.
    const Bytes start = image;
    for (U bad = 0; bad < 4; ++bad) {
        CHECK(probe.begin() && probe.writeField(3, 0, data.data()));
        CHECK(!(bad == 0 ? probe.writeField(300, 0, data.data())
                : bad == 1 ? probe.writeRange(3, 0, 1, data.data())
                : bad == 2 ? probe.writeRange(0, 341, 1, data.data())
                           : probe.writeRange(0, 0, 0, data.data())));
        CHECK(image == start && !probe.writeField(3, 0, data.data()));
    }
    P wide(image.data(), size, {{size - 4, 8, 1, 2}}, {}), odd(image.data(), size - 1, {}, {});
    CHECK(!wide.begin() && !odd.begin());
}

void sampleFieldLog(std::vector<Trace>& traces, U group, U round, U order) {
    std::vector<FieldDeltaLogProbe> owners(traces.size());
    std::vector<U> sizes(traces.size());
    auto t0 = Clock::now();
    for (U i = 0; i < traces.size(); ++i) {
        CHECK(traces[i].apply(owners[i]));
        sizes[i] = owners[i].seal();
    }
    auto t1 = Clock::now();
    for (U i = 0; i < traces.size(); ++i) CHECK(sizes[i] >= header && traces[i].image == traces[i].after);
    auto t2 = Clock::now();
    for (auto& w : owners) CHECK(w.restore());
    auto t3 = Clock::now();
    for (auto& t : traces) CHECK(t.image == t.before);
    if (round >= 10) {
        auto ns = [](auto duration) { return std::chrono::duration_cast<std::chrono::nanoseconds>(duration).count(); };
        std::cout << group << ',' << round-10 << ',' << order << ",4,"
                  << ns(t1-t0) << ',' << ns(t3-t2) << '\n';
    }
}

template<U scratch, bool fast = true> void sample(std::vector<Trace>& traces, U group, U round, U order) {
    std::vector<Writer<scratch,fast>> owners(traces.size());
    std::vector<U> sizes(traces.size());
    auto t0 = Clock::now();
    for (U i = 0; i < traces.size(); ++i) {
        CHECK(traces[i].apply(owners[i]));
        sizes[i] = owners[i].seal();
    }
    auto t1 = Clock::now();
    for (U i = 0; i < traces.size(); ++i) traces[i].verify(sizes[i]);
    auto t2 = Clock::now();
    for (auto& w : owners) CHECK(w.restore());
    auto t3 = Clock::now();
    for (auto& t : traces) CHECK(t.image == t.before);
    if (round >= 10) {
        auto ns = [](auto duration) { return std::chrono::duration_cast<std::chrono::nanoseconds>(duration).count(); };
        std::cout << group << ',' << round-10 << ',' << order << ',' << (fast ? int(scratch) : -64) << ','
                  << ns(t1-t0) << ',' << ns(t3-t2) << '\n';
    }
}

int main() {
    std::ios::sync_with_stdio(false);
    static_assert(sizeof(Writer<0>) == sizeof(Writer<64>) && sizeof(Writer<64>) == sizeof(Writer<512>));
    U tests = number();
    for (U i = 0; i < tests; ++i) {
        Trace t;
        t.test<Writer<0>>();
        t.test<Writer<512>>();
        t.test<Writer<64>>();
        t.test<Writer<64,false>>();
        t.testFieldLog();
    }
    testFieldLogStripes();
    testRepeatedField();
    testUndoHeaders();
    testUndoPool();
    testTwoTier();
    std::cerr << tests << " differential traces, 3 layouts + compact control, owner " << sizeof(Writer<64>) << " B\n";
    U groups = number();
    for (U g = 0; g < groups; ++g) {
        std::vector<Trace> batch(number());
        using Fn = void(*)(std::vector<Trace>&,U,U,U);
        std::array<Fn,5> paths{sample<0>,sample<512>,sample<64>,sample<64,false>,sampleFieldLog};
        // Every path occupies every position twice per ten-round block.
        for (U round = 0; round < 50; ++round)
            for (U i = 0; i < 5; ++i)
                paths[(round/2 + (round%2 ? 4-i : i)) % 5](batch,g,round,i);
    }
    CHECK(std::cin.peek() == EOF);
}
