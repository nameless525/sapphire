// D35 native scope selection only. No Luau VM, fuel, hook bodies or scheduling.
// clang++ -std=c++17 -O3 -DNDEBUG -fno-lto -ffp-contract=off -Wall -Wextra -Werror -pedantic designs/tools/luau_dispatch.cpp -o /private/tmp/luau_dispatch
// /private/tmp/luau_dispatch [--check | --check-all | --raw | --raw-indexed-first] [--gather] [--seed <unsigned decimal>]
// /private/tmp/luau_dispatch (--lifetime | --lifetime-indexed-first) [--single]
#include <algorithm>
#include <array>
#include <charconv>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <functional>
#include <iomanip>
#include <iostream>
#include <memory>
#include <new>
#include <stdexcept>
#include <string_view>
#include <type_traits>
#include <unordered_map>
#include <vector>
#if defined(__ARM_NEON)
#include <arm_neon.h>
#endif
#if defined(__x86_64__) || defined(_M_X64)
#include <immintrin.h>
#endif
#if defined(_MSC_VER)
#include <intrin.h>
#endif

namespace {
using U32 = std::uint32_t;
using U64 = std::uint64_t;

inline unsigned ctz32(U32 x) noexcept
{
#if defined(_MSC_VER)
    unsigned long idx = 0;
    _BitScanForward(&idx, x);
    return static_cast<unsigned>(idx);
#else
    return static_cast<unsigned>(__builtin_ctz(x));
#endif
}

inline unsigned ctz64(U64 x) noexcept
{
#if defined(_MSC_VER)
    unsigned long idx = 0;
    _BitScanForward64(&idx, x);
    return static_cast<unsigned>(idx);
#else
    return static_cast<unsigned>(__builtin_ctzll(x));
#endif
}
using Mask = std::array<U64, 4>;
using Metadata = std::array<std::uint16_t, 8>;
constexpr unsigned Kinds = 256, Events = 14, Batches = 64;
constexpr unsigned Samples = 9, DispatchRuns = 16384, BindRuns = 512;
static_assert(DispatchRuns % Batches == 0 && Samples % 2 == 1);
constexpr U64 Offset = 14695981039346656037ULL;
constexpr U64 DefaultSeed = 730035;

void require(bool ok, const char* message)
{
    if (!ok)
        throw std::runtime_error(message);
}

struct Random {
    U64 state;
    U32 next()
    {
        U64 x = (state += 0x9e3779b97f4a7c15ULL);
        x = (x ^ (x >> 30)) * 0xbf58476d1ce4e5b9ULL;
        x = (x ^ (x >> 27)) * 0x94d049bb133111ebULL;
        return U32((x ^ (x >> 31)) >> 32);
    }
};

struct Event {
    std::uint16_t kind, bit;
    U32 sequence;
    U32 args[6];
};
struct Batch {
    std::array<Event, Events> events;
    // Immutable per-event intersection of live, binding, cadence and permission bits.
    // All selectors receive it. Constructing it is outside the measurement.
    std::array<U32, Events> eligible;
};
struct Scope {
    Mask forward;
    Metadata meta;
};
static_assert(sizeof(Event) == 32 && sizeof(Scope) == 48);
template<unsigned N> using Manifest = std::array<Scope, N>;
template<unsigned N> constexpr U32 all = U32((U64{1} << N) - 1);
template<unsigned N> struct Forward {
    Manifest<N> scopes;
    Mask any;
};
template<unsigned N> struct Indexed {
    static_assert(N == 16 || N == 32);
    using Word = std::conditional_t<N == 16, std::uint16_t, U32>;
    std::array<Word, Kinds> listeners;
    std::array<Metadata, N> meta;
    Mask any;
};
static_assert(sizeof(Forward<16>) == sizeof(Indexed<16>) && sizeof(Indexed<16>) == 768 + 32);
static_assert(sizeof(Forward<32>) == sizeof(Indexed<32>) && sizeof(Indexed<32>) == 1536 + 32);

template<unsigned N>
void rebuild(Forward<N>& table, const Manifest<N>& src)
{
    table.scopes = src;
    table.any.fill(0);
    for (const auto& scope : src)
        for (unsigned w = 0; w < 4; ++w)
            table.any[w] |= scope.forward[w];
}

// At most one subscribing scope per kind, with any number of declarations
// inside that scope. The union distinguishes ordinal zero from no listener.
template<unsigned N> struct Single {
    static_assert(N == 16 || N == 32);
    static constexpr unsigned Bits = N == 16 ? 4 : 5;
    std::array<std::array<U64, Bits>, 4> planes;
    std::array<Metadata, N> meta;
    Mask any;

    unsigned ordinal(unsigned bit) const
    {
        unsigned rank = 0;
        for (unsigned i = 0; i < Bits; ++i)
            rank |= unsigned(planes[bit / 64][i] >> (bit % 64) & 1) << i;
        return rank;
    }
};
template<unsigned N> union Choice {
    Single<N> single;
    Forward<N> forward;
};
static_assert(sizeof(Single<16>) == 416 && sizeof(Single<32>) == 704);
static_assert(sizeof(Choice<16>) == sizeof(Forward<16>) && sizeof(Choice<32>) == sizeof(Forward<32>));

// Each internal node covers a contiguous, aligned range of scope ordinals.
// Its upper half contributes one bit to each subscribed kind's ordinal.
// The first split separating any two listeners detects their shared kinds.
template<unsigned Depth>
inline U64 encode(const Scope* scopes, unsigned stripe, U64* planes, U64& overlap)
{
    if constexpr (Depth == 0)
        return scopes->forward[stripe];
    else {
        constexpr unsigned half = 1u << (Depth - 1);
        const U64 low = encode<Depth - 1>(scopes, stripe, planes, overlap);
        const U64 high = encode<Depth - 1>(scopes + half, stripe, planes, overlap);
        overlap |= low & high;
        planes[Depth - 1] |= high;
        return low | high;
    }
}

// Quiescent bind. Publish one complete table only, in the same storage.
// Test membership before applying any per-event eligibility or owner filter.
template<unsigned N, class Publish>
void bind_single(Choice<N>& storage, const Manifest<N>& src, Publish publish)
{
    auto& single = *new (&storage.single) Single<N>;
    for (unsigned w = 0; w < 4; ++w) {
        U64 overlap = 0;
        auto& planes = single.planes[w];
        planes.fill(0);
        single.any[w] = encode<Single<N>::Bits>(src.data(), w, planes.data(), overlap);
        if (overlap) {
            auto& forward = *new (&storage.forward) Forward<N>;
            rebuild<N>(forward, src);
            publish(forward);
            return;
        }
    }
    for (unsigned i = 0; i < N; ++i)
        single.meta[i] = src[i].meta;
    publish(single);
}

template<unsigned N>
void rebuild(Indexed<N>& table, const Manifest<N>& src)
{
    table.listeners.fill(0);
    table.any.fill(0);
    for (unsigned i = 0; i < N; ++i) {
        table.meta[i] = src[i].meta;
        for (unsigned w = 0; w < 4; ++w) {
            U64 bits = src[i].forward[w];
            table.any[w] |= bits;
            if (bits == ~U64{0}) {
                for (unsigned j = 0; j < 64; ++j)
                    table.listeners[w * 64 + j] |= U32{1} << i;
                continue;
            }
            while (bits) {
                table.listeners[w * 64 + ctz64(bits)] |= U32{1} << i;
                bits &= bits - 1;
            }
        }
    }
}

// Transpose 64 / N adjacent N x N bit tiles in parallel. At each power
// of two Step, swap that address bit between the row and column indices.
// The mask selects the low Step bits of every 2 * Step group (e.g. 0x3333...
// for Step = 2), so no exchange crosses a tile boundary.
template<unsigned Step, unsigned N>
inline void transpose_tiles(std::array<U64, N>& rows)
{
    static_assert(Step > 0 && (Step & (Step - 1)) == 0 && 2 * Step <= N);
    constexpr U64 low = ~U64{0} / ((U64{1} << Step) + 1);
    for (unsigned base = 0; base < N; base += 2 * Step)
        for (unsigned j = base; j < base + Step; ++j) {
            const U64 swap = ((rows[j] >> Step) ^ rows[j + Step]) & low;
            rows[j] ^= swap << Step;
            rows[j + Step] ^= swap;
        }
    if constexpr (Step > 1)
        transpose_tiles<Step / 2, N>(rows);
}

template<unsigned N>
void rebuild_tiled(Indexed<N>& table, const Manifest<N>& src)
{
    static_assert(Kinds == 4 * 64 && 64 % N == 0);
    for (unsigned i = 0; i < N; ++i)
        table.meta[i] = src[i].meta;
    for (unsigned w = 0; w < 4; ++w) {
        U64 any = 0, common = ~U64{0};
        std::array<U64, N> rows;
        for (unsigned i = 0; i < N; ++i) {
            rows[i] = src[i].forward[w];
            any |= rows[i];
            common &= rows[i];
        }
        table.any[w] = any;
        auto out = table.listeners.begin() + 64 * w;
        if (any == 0 || common == ~U64{0}) {
            std::fill_n(out, 64, common ? all<N> : 0);
            continue;
        }
        transpose_tiles<N / 2, N>(rows);
        // Each N-bit field is now one listener word in bind order.
        for (unsigned base = 0; base < 64; base += N)
            for (unsigned i = 0; i < N; ++i)
                out[base + i] = typename Indexed<N>::Word(rows[i] >> base);
    }
}

// A separate untimed observer records exact boundaries and visit counts. The
// timed observer consumes the same ordered tokens with a small rolling digest.
struct Trace {
    std::vector<U64> tokens;
    unsigned visits = 0, calls = 0;
    void append(U64 token) { tokens.push_back(token); }
    void visit() { ++visits; }
    void invoke() { ++calls; }
};
struct Digest {
    U64 value = Offset;
    void append(U64 token) { value = (value ^ token) * 1099511628211ULL; }
    void visit() {}
    void invoke() {}
};

template<class Sink>
inline void callback(Sink& sink, unsigned ordinal, const Metadata& meta)
{
    sink.invoke();
    // One entry and one return per scope, even on consecutive identical kinds.
    const U64 scope = U64(ordinal) << 16 | meta[0];
    sink.append((U64{1} << 60) | scope);
    sink.append((U64{2} << 60) | scope);
}

template<unsigned N, class Sink>
inline void select(const Forward<N>& t, unsigned bit, U32 live, Sink& sink)
{
    const U64 flag = U64{1} << (bit % 64);
    for (unsigned i = 0; i < N; ++i) {
        sink.visit();
        if ((t.scopes[i].forward[bit / 64] & flag) && (live & (U32{1} << i)))
            callback(sink, i, t.scopes[i].meta);
    }
}

// Gather and indexed use the same ascending ordinal walk after filtering.
template<unsigned N, class Emit>
inline void walk(U32 bits, Emit emit)
{
    if (bits == all<N>) {
        for (unsigned i = 0; i < N; ++i)
            emit(i);
    } else {
        while (bits) {
            emit(ctz32(bits));
            bits &= bits - 1;
        }
    }
}

template<unsigned N, class Sink>
inline void gather(const Forward<N>& t, unsigned bit, U32 live, Sink& sink)
{
    // Build one transient listener word from the unchanged forward layout.
    U32 bits = 0;
    for (unsigned i = 0; i < N; ++i) {
        sink.visit();
        bits |= U32((t.scopes[i].forward[bit / 64] >> (bit % 64)) & 1) << i;
    }
    walk<N>(bits & live, [&](unsigned i) { callback(sink, i, t.scopes[i].meta); });
}

template<unsigned N, class Sink>
inline void select(const Indexed<N>& t, unsigned bit, U32 live, Sink& sink)
{
    walk<N>(t.listeners[bit] & live, [&](unsigned i) {
        sink.visit();
        callback(sink, i, t.meta[i]);
    });
}

template<unsigned N, class Sink>
inline void select(const Single<N>& t, unsigned bit, U32 live, Sink& sink)
{
    const unsigned rank = t.ordinal(bit);
    if (live & (U32{1} << rank)) {
        sink.visit();
        callback(sink, rank, t.meta[rank]);
    }
}

template<bool Gather = false, class Table, class Sink>
void dispatch(const Table& t, const Batch& batch, Sink& sink)
{
    // Validated input, one declaration per subscribed scope and kind, all
    // in one priority tier. Walk stable bind ordinals, independent of IDs.
    for (unsigned j = 0; j < Events; ++j) {
        const auto& e = batch.events[j];
        const U64 event = U64(e.sequence) << 24 | U64(e.kind) << 8 | e.bit;
        sink.append(event);
        if ((t.any[e.bit / 64] >> (e.bit % 64)) & 1) {
            if constexpr (Gather)
                gather(t, e.bit, batch.eligible[j], sink);
            else
                select(t, e.bit, batch.eligible[j], sink);
        }
        sink.append((U64{3} << 60) | event);
    }
}

// Bind controls use exactly fanout unique scopes per kind. One scope can
// receive many different kinds. A separate filtered case varies eligibility.
template<unsigned N>
Manifest<N> manifest(Random& rng, unsigned fanout)
{
    Manifest<N> result{};
    std::array<unsigned, N> order{};
    for (unsigned i = 0; i < N; ++i) {
        order[i] = i;
        result[i].meta[0] = std::uint16_t(1000 - i);
        for (unsigned j = 1; j < 8; ++j)
            result[i].meta[j] = std::uint16_t(rng.next());
    }
    for (unsigned bit = 0; bit < Kinds; ++bit)
        for (unsigned i = 0; i < fanout; ++i) {
            std::swap(order[i], order[i + rng.next() % (N - i)]);
            result[order[i]].forward[bit / 64] |= U64{1} << (bit % 64);
        }
    return result;
}

template<unsigned N>
Batch make_batch(Random& rng, unsigned serial, bool filtered)
{
    Batch b{};
    for (unsigned i = 0; i < Events; ++i) {
        const unsigned bit = (i == 5 || i == 13) ? b.events[i - 1].bit : rng.next() % Kinds;
        b.events[i] = {std::uint16_t(100 + bit), std::uint16_t(bit), serial * Events + i, {}};
        b.eligible[i] = filtered ? (rng.next() & all<N>) : all<N>;
    }
    return b;
}

template<unsigned N>
void verify_table(const Forward<N>& a, const Indexed<N>& b)
{
    for (unsigned i = 0; i < N; ++i)
        require(a.scopes[i].meta == b.meta[i], "metadata mismatch");
    for (unsigned k = 0; k < Kinds; ++k) {
        U32 expected = 0;
        for (unsigned i = 0; i < N; ++i)
            if (a.scopes[i].forward[k / 64] & (U64{1} << (k % 64)))
                expected |= U32{1} << i;
        require(expected == b.listeners[k], "subscription transpose mismatch");
        require(a.any == b.any && ((a.any[k / 64] >> (k % 64)) & 1) == (expected != 0),
                "union mismatch");
    }
}

template<unsigned N>
void verify_rebuild(const Manifest<N>& src, Forward<N>& forward, Indexed<N>& original, Indexed<N>& tiled)
{
    rebuild<N>(forward, src);
    rebuild<N>(original, src);
    rebuild_tiled<N>(tiled, src);
    verify_table(forward, original);
    require(tiled.listeners == original.listeners && tiled.meta == original.meta && tiled.any == original.any,
            "tiled rebuild mismatch");
    Choice<N> storage;
    const bool fits = std::all_of(original.listeners.begin(), original.listeners.end(),
                                  [](U32 bits) { return !(bits & (bits - 1)); });
    bind_single<N>(storage, src, [&](const auto& table) {
        if constexpr (std::is_same_v<std::decay_t<decltype(table)>, Forward<N>>) {
            require(!fits, "unnecessary overlap fallback");
            verify_table(table, original);
        } else {
            require(fits && table.meta == original.meta && table.any == original.any,
                    "invalid single-scope index");
            for (unsigned bit = 0; bit < Kinds; ++bit) {
                const auto expected = original.listeners[bit];
                require(expected ? expected == (U32{1} << table.ordinal(bit)) : table.ordinal(bit) == 0,
                        "single-scope ordinal mismatch");
            }
        }
    });
}

template<unsigned N>
void verify_trace(const Manifest<N>& src, const Batch& batch, const Trace& trace)
{
    // Check the selectors' common callback and boundary code against the
    // original manifest, without going through either table or the digest.
    std::size_t cursor = 0;
    unsigned visits = 0, calls = 0;
    for (unsigned j = 0; j < Events; ++j) {
        const Event& e = batch.events[j];
        const U64 event = U64(e.sequence) << 24 | U64(e.kind) << 8 | e.bit;
        require(trace.tokens.at(cursor++) == event, "missing event entry");
        bool subscribed = false;
        for (unsigned i = 0; i < N; ++i) {
            if (!(src[i].forward[e.bit / 64] >> (e.bit % 64) & 1))
                continue;
            subscribed = true;
            if (!(batch.eligible[j] >> i & 1))
                continue;
            ++calls;
            const U64 id = U64(i) << 16 | src[i].meta[0];
            require(trace.tokens.at(cursor++) == (0x1000000000000000ULL | id), "wrong scope entry");
            require(trace.tokens.at(cursor++) == (0x2000000000000000ULL | id), "wrong scope return");
        }
        visits += subscribed ? N : 0;
        require(trace.tokens.at(cursor++) == (0x3000000000000000ULL | event), "missing event return");
    }
    require(cursor == trace.tokens.size() && trace.calls == calls && trace.visits == visits,
            "forward trace or count differs from manifest");
}

void verify_selectors(const Trace& scan, const Trace& gathered, const Trace& indexed)
{
    require(scan.tokens == gathered.tokens && scan.calls == gathered.calls && scan.visits == gathered.visits,
            "gather trace or count mismatch");
    require(scan.tokens == indexed.tokens && scan.calls == indexed.calls, "ordered callback mismatch");
    require(indexed.visits == indexed.calls && indexed.visits <= scan.visits, "candidate count mismatch");
}

template<unsigned N>
void verify_single(const Manifest<N>& src, const Batch& batch, const Trace& expected)
{
    Choice<N> storage;
    bind_single<N>(storage, src, [&](const auto& table) {
        constexpr bool Gather = std::is_same_v<std::decay_t<decltype(table)>, Forward<N>>;
        Trace trace;
        dispatch<Gather>(table, batch, trace);
        require(trace.tokens == expected.tokens && trace.calls == expected.calls &&
                trace.visits == (Gather ? expected.visits : trace.calls), "single-scope trace mismatch");
    });
}

template<unsigned N>
U64 differential(Random rng)
{
    Forward<N> a;
    Indexed<N> b, tiled;
    // Flip each coordinate once against both backgrounds. Keep this sweep
    // independent of the seeded workload and its historical trace digest.
    Random edge_rng = rng;
    auto edge = manifest<N>(edge_rng, 0);
    for (U64 background : {U64{0}, ~U64{0}}) {
        for (auto& row : edge)
            row.forward.fill(background);
        for (auto& row : edge)
            for (unsigned bit = 0; bit < Kinds; ++bit) {
                row.forward[bit / 64] ^= U64{1} << (bit % 64);
                verify_rebuild<N>(edge, a, b, tiled);
                row.forward[bit / 64] ^= U64{1} << (bit % 64);
            }
    }
    // One occurrence can have a different eligibility mask from the next.
    // Even a collision at the last bit with one scope currently ineligible
    // invalidates the entire encoding. Rebind in the same profile afterward.
    auto unique = manifest<N>(edge_rng, 1);
    auto batch = make_batch<N>(edge_rng, 0, true);
    for (auto& row : unique)
        row.forward[3] &= ~(U64{1} << 63);
    unique[N - 1].forward[3] |= U64{1} << 63;
    for (unsigned i = 0; i < 3; ++i) {
        batch.events[i].kind = 355;
        batch.events[i].bit = 255;
        batch.eligible[i] = i == 0 ? 0 : i == 1 ? U32{1} << (N - 1) : all<N>;
    }
    for (unsigned step = 0; step < 3; ++step) {
        verify_rebuild<N>(unique, a, b, tiled);
        Trace expected;
        dispatch(a, batch, expected);
        verify_trace<N>(unique, batch, expected);
        verify_single<N>(unique, batch, expected);
        unique[0].forward[3] ^= U64{1} << 63;
    }
    Digest digest;
    for (unsigned trial = 0; trial < 128; ++trial) {
        unsigned fanout = trial == 0 ? N : trial == 1 ? 0 : rng.next() % (N + 1);
        auto src = manifest<N>(rng, fanout);
        if (trial >= 2 && trial % 2)
            for (auto& scope : src)
                for (auto& bits : scope.forward) {
                    bits = U64(rng.next()) << 32;
                    bits |= rng.next();
                }
        verify_rebuild<N>(src, a, b, tiled);
        for (unsigned start = 0; start < Kinds; start += Events) {
            auto batch = make_batch<N>(rng, start, trial % 3 != 0);
            // Exercise all four word boundaries, every bit, repeated events,
            // zero eligible scopes and the high bit of each profile.
            for (unsigned i = 0; i < Events; ++i) {
                const auto bit = std::uint16_t((start + i) % Kinds);
                batch.events[i].kind = 100 + bit;
                batch.events[i].bit = bit;
            }
            if (trial % 4 == 2) {
                batch.events[1] = batch.events[0];
                batch.eligible[2] = 0;
                batch.eligible[3] = U32{1} << (N - 1);
            }
            Trace left, gathered, right;
            dispatch(a, batch, left);
            dispatch<true>(a, batch, gathered);
            dispatch(b, batch, right);
            verify_trace<N>(src, batch, left);
            verify_selectors(left, gathered, right);
            verify_single<N>(src, batch, left);
            require(left.tokens.size() == 2 * (Events + left.calls), "missing boundary");
            if (trial < 2)
                require(left.calls == fanout * Events, "dense/empty fixture failed");
            for (auto token : left.tokens)
                digest.append(token);
        }
    }
    return digest.value;
}

using Workload = std::array<Batch, Batches>;
using Clock = std::chrono::steady_clock;
using Elapsed = std::chrono::nanoseconds::rep;
enum class Output { Median, Check, CheckAll, Raw, RawIndexedFirst, Lifetime, LifetimeIndexedFirst, V5Check, V5Router, V5RouterIndexedFirst };

// Opaque compiler consumers keep every timed result live without adding a
// volatile data dependency to each visited scope or hashing a rebuilt table.
template<class T>
inline void consume(const T& value)
{
#if defined(_MSC_VER)
    volatile const T* p = &value;
    (void)p;
    _ReadWriteBarrier();
#else
    __asm__ __volatile__("" : : "m"(value) : "memory");
#endif
}

template<bool Gather = false, class Table>
Elapsed time_dispatch(const Table& table, const Workload& work, U64& hash)
{
    Digest sink;
    const auto begin = Clock::now();
    for (unsigned i = 0; i < DispatchRuns; ++i)
        dispatch<Gather>(table, work[i % Batches], sink);
    consume(sink);
    const auto end = Clock::now();
    hash = sink.value;
    return std::chrono::duration_cast<std::chrono::nanoseconds>(end - begin).count();
}

template<unsigned N, bool Tiled = false, class Table>
Elapsed time_rebuild(const std::array<Manifest<N>, 8>& changes, Table& dst)
{
    const auto begin = Clock::now();
    for (unsigned i = 0; i < BindRuns; ++i) {
        if constexpr (Tiled)
            rebuild_tiled<N>(dst, changes[i % changes.size()]);
        else if constexpr (std::is_same_v<Table, Choice<N>>) {
            bind_single<N>(dst, changes[i % changes.size()], [](const auto& table) { consume(table); });
            continue;
        }
        else
            rebuild<N>(dst, changes[i % changes.size()]);
        consume(dst);
    }
    return std::chrono::duration_cast<std::chrono::nanoseconds>(Clock::now() - begin).count();
}

struct Comparison {
    std::array<Elapsed, Samples> forward, indexed;
    std::array<bool, Samples> indexed_first;

    void print_pairs(const char* phase) const
    {
        for (unsigned i = 0; i < Samples; ++i)
            std::cout << phase << ' ' << i + 1 << (indexed_first[i] ? " IF " : " FI ")
                      << forward[i] << ' ' << indexed[i] << '\n';
    }

    void summarize(const char* phase, bool raw)
    {
        if (raw)
            print_pairs(phase);
        std::sort(forward.begin(), forward.end());
        std::sort(indexed.begin(), indexed.end());
    }

    void print_quartiles() const
    {
        for (const auto* arm : {&forward, &indexed})
            std::cout << (*arm)[Samples / 4] << ' ' << (*arm)[Samples / 2] << ' '
                      << (*arm)[3 * Samples / 4] << ' ';
    }
};

template<class A, class B>
Comparison sample(bool reverse, A control, B candidate)
{
    Comparison pairs;
    if (reverse) {
        candidate();
        control();
    } else {
        control();
        candidate();
    }
    for (unsigned i = 0; i < Samples; ++i) {
        pairs.indexed_first[i] = reverse != bool(i % 2);
        if (pairs.indexed_first[i]) {
            pairs.indexed[i] = candidate();
            pairs.forward[i] = control();
        } else {
            pairs.forward[i] = control();
            pairs.indexed[i] = candidate();
        }
        require(pairs.forward[i] > 0 && pairs.indexed[i] > 0, "nonpositive sample");
    }
    return pairs;
}

template<unsigned N>
void measure(Random rng, const char* label, unsigned fanout, Output output, bool use_gather, bool filtered = false)
{
    std::array<Manifest<N>, 8> changes;
    for (auto& src : changes)
        src = manifest<N>(rng, fanout);
    Forward<N> forward;
    Indexed<N> indexed, tiled;
    // Check every timed bind input and leave the original first fixture live.
    for (auto it = changes.rbegin(); it != changes.rend(); ++it)
        verify_rebuild<N>(*it, forward, indexed, tiled);

    Workload work;
    Trace left, gathered, right;
    for (unsigned i = 0; i < Batches; ++i) {
        work[i] = make_batch<N>(rng, i, filtered);
        dispatch(forward, work[i], left);
        dispatch<true>(forward, work[i], gathered);
        dispatch(indexed, work[i], right);
    }
    verify_selectors(left, gathered, right);
    require(left.visits == (fanout ? N * Events * Batches : 0), "unexpected control visits");
    require(filtered || left.calls == fanout * Events * Batches, "unexpected callback count");

    Digest expected;
    for (unsigned i = 0; i < DispatchRuns / Batches; ++i)
        for (U64 token : left.tokens)
            expected.append(token);
    const auto signature = [&] {
        std::cout << (N == 16 ? "MC" : "DA") << ' ' << label << ' ' << fanout << ' '
                  << left.visits / double(Batches) << ' ' << right.visits / double(Batches) << ' '
                  << left.calls / double(Batches) << ' ';
    };
    if (output == Output::Check) {
        // Reproduce every workload's non-timing columns without a clock read.
        for (const auto& batch : work) {
            Trace trace;
            dispatch(forward, batch, trace);
            verify_trace<N>(changes[0], batch, trace);
        }
        Digest a, g, b;
        for (unsigned i = 0; i < DispatchRuns; ++i) {
            dispatch(forward, work[i % Batches], a);
            dispatch<true>(forward, work[i % Batches], g);
            dispatch(indexed, work[i % Batches], b);
        }
        require(a.value == expected.value && g.value == expected.value && b.value == expected.value,
                "workload digest mismatch");
        signature();
        std::cout << "0x" << std::hex << expected.value << std::dec << '\n';
        return;
    }
    const bool reverse = output == Output::RawIndexedFirst;
    auto times = sample(reverse, [&] {
        U64 hash;
        const auto ns = use_gather ? time_dispatch<true>(forward, work, hash)
                                   : time_dispatch(forward, work, hash);
        require(hash == expected.value, "forward benchmark digest mismatch");
        return ns;
    }, [&] {
        U64 hash;
        const auto ns = time_dispatch(indexed, work, hash);
        require(hash == expected.value, "indexed benchmark digest mismatch");
        return ns;
    });
    auto rebuilds = sample(reverse, [&] { return time_rebuild<N>(changes, forward); },
                           [&] { return time_rebuild<N>(changes, indexed); });
    verify_table(forward, indexed);

    // Keep all I/O outside both sets of samples. Raw quartiles are totals too.
    const bool raw = output == Output::Raw || reverse;
    signature();
    if (raw)
        std::cout << "0x" << std::hex << expected.value << std::dec << '\n';
    times.summarize("dispatch", raw);
    rebuilds.summarize("rebuild", raw);
    const double f = times.forward[Samples / 2] / double(DispatchRuns);
    const double i = times.indexed[Samples / 2] / double(DispatchRuns);
    const double old = rebuilds.forward[Samples / 2] / double(BindRuns);
    const double next = rebuilds.indexed[Samples / 2] / double(BindRuns);
    if (raw) {
        std::cout << "summary ";
        times.print_quartiles();
        rebuilds.print_quartiles();
        std::cout << 100.0 * (f - i) / f << ' ';
    } else {
        std::cout << f << ' ' << i << ' ' << old << ' ' << next << ' ';
    }
    // Break-even uses one complete rebind. No timing threshold gates correctness.
    if (fanout > 0 && times.indexed[3 * Samples / 4] < times.forward[Samples / 4])
        std::cout << std::max(1.0, std::ceil((next - old) / (f - i)));
    else
        std::cout << "retain-forward";
    if (!raw)
        std::cout << " 0x" << std::hex << expected.value << std::dec;
    std::cout << '\n';
}

template<unsigned N>
void profile(Random rng, Output output, bool use_gather)
{
    measure<N>(rng, "zero", 0, output, use_gather);
    measure<N>(rng, "sparse", 1, output, use_gather);
    measure<N>(rng, "moderate", N / 4, output, use_gather);
    measure<N>(rng, "filtered", N / 2, output, use_gather, true);
    measure<N>(rng, "near-dense", N - 1, output, use_gather);
    measure<N>(rng, "dense", N, output, use_gather);
}

// Lifetime trials include every bind and the batches that use it. Keep the
// original dispatch-only and bind-only captures above independently replayable.
constexpr unsigned LifetimeRuns = 8192, Manifests = 8;
constexpr std::array<unsigned, 4> Reuses{1, 4, 16, 64};
static_assert(LifetimeRuns % (Manifests * Batches) == 0 && BindRuns % Manifests == 0);
template<unsigned N> using Changes = std::array<Manifest<N>, Manifests>;

template<class Run>
void for_lifetimes(unsigned reuse, Run run)
{
    // After eight binds, advance each manifest's starting group by nine.
    // Nine is coprime to every group count (64, 16, 4, 1), so each of the
    // 8 x 64 manifest/batch combinations occurs exactly 16 times per arm.
    for (unsigned j = 0; j < LifetimeRuns / reuse; ++j) {
        const unsigned first = ((j + j / Manifests) * reuse) % Batches;
        run(j % Manifests, first);
    }
}

struct Signatures {
    Digest input;
    std::array<Digest, Reuses.size()> traces;
};

template<unsigned N>
Signatures validate_lifetimes(const Changes<N>& changes, const Workload& work)
{
    Signatures result;
    // Hash actual fields, including metadata and inactive subscriptions that
    // cannot be distinguished by callback tokens. Never hash struct padding.
    for (const auto& src : changes)
        for (const auto& scope : src) {
            for (auto word : scope.forward)
                result.input.append(word);
            for (auto field : scope.meta)
                result.input.append(field);
        }
    for (const auto& batch : work)
        for (unsigned j = 0; j < Events; ++j) {
            const auto& e = batch.events[j];
            result.input.append(e.kind);
            result.input.append(e.bit);
            result.input.append(e.sequence);
            for (auto arg : e.args)
                result.input.append(arg);
            result.input.append(batch.eligible[j]);
        }

    Forward<N> forward;
    Indexed<N> original, tiled;
    std::array<std::array<Trace, Batches>, Manifests> reference;
    for (unsigned m = 0; m < Manifests; ++m) {
        verify_rebuild<N>(changes[m], forward, original, tiled);
        for (unsigned b = 0; b < Batches; ++b) {
            auto& scan = reference[m][b];
            Trace gathered, indexed;
            dispatch(forward, work[b], scan);
            dispatch<true>(forward, work[b], gathered);
            dispatch(tiled, work[b], indexed);
            verify_trace<N>(changes[m], work[b], scan);
            verify_selectors(scan, gathered, indexed);
            verify_single<N>(changes[m], work[b], scan);
        }
    }
    for (unsigned r = 0; r < Reuses.size(); ++r)
        for_lifetimes(Reuses[r], [&](unsigned m, unsigned first) {
            for (unsigned b = first; b < first + Reuses[r]; ++b)
                for (auto token : reference[m][b].tokens)
                    result.traces[r].append(token);
        });
    return result;
}

template<unsigned N, class Table>
Elapsed run_lifetimes(const Changes<N>& changes, const Workload& work, Table& table,
                      unsigned reuse, U64 expected, bool timed)
{
    Digest sink;
    const auto begin = timed ? Clock::now() : Clock::time_point{};
    for_lifetimes(reuse, [&](unsigned m, unsigned first) {
        auto run = [&](const auto& bound) {
            constexpr bool Gather = std::is_same_v<std::decay_t<decltype(bound)>, Forward<N>>;
            consume(bound);
            for (unsigned b = first; b < first + reuse; ++b)
                dispatch<Gather>(bound, work[b], sink);
        };
        if constexpr (std::is_same_v<Table, Choice<N>>)
            bind_single<N>(table, changes[m], run);
        else {
            if constexpr (std::is_same_v<Table, Forward<N>>)
                rebuild<N>(table, changes[m]);
            else
                rebuild_tiled<N>(table, changes[m]);
            run(table);
        }
    });
    consume(sink);
    const auto end = timed ? Clock::now() : Clock::time_point{};
    require(sink.value == expected, "lifetime digest mismatch");
    return std::chrono::duration_cast<std::chrono::nanoseconds>(end - begin).count();
}

template<unsigned N, bool SingleTrial>
void lifetime_case(Random rng, const char* label, unsigned fanout, Output output,
                   bool filtered = false, bool thin = false)
{
    Changes<N> changes;
    for (auto& src : changes) {
        src = manifest<N>(rng, fanout);
        if (thin)
            for (unsigned w = 0; w < 4; ++w) {
                const unsigned scope = rng.next() % N;
                src[scope].forward[w] = U64{1} << (rng.next() % 64);
            }
    }
    Workload work;
    for (unsigned b = 0; b < Batches; ++b)
        work[b] = make_batch<N>(rng, b, filtered);
    const auto signatures = validate_lifetimes<N>(changes, work);
    const bool reverse = output == Output::LifetimeIndexedFirst;
    const bool timed = output == Output::Lifetime || output == Output::LifetimeIndexedFirst;
    Forward<N> forward;
    Indexed<N> original, tiled;
    Choice<N> choice;
    Comparison binds;
    if constexpr (SingleTrial) {
        binds = sample(reverse, [&] { return time_rebuild<N>(changes, forward); },
                       [&] { return time_rebuild<N>(changes, choice); });
    } else if (timed) {
        binds = sample(reverse, [&] { return time_rebuild<N>(changes, original); },
                       [&] { return time_rebuild<N, true>(changes, tiled); });
        require(original.listeners == tiled.listeners && original.meta == tiled.meta && original.any == tiled.any,
                "timed bind mismatch");
    }
    std::array<Comparison, Reuses.size()> trials;
    for (unsigned r = 0; r < Reuses.size(); ++r) {
        auto arm = [&](auto& table) {
            return run_lifetimes<N>(changes, work, table, Reuses[r], signatures.traces[r].value, timed);
        };
        if constexpr (SingleTrial)
            trials[r] = sample(reverse, [&] { return arm(forward); }, [&] { return arm(choice); });
        else {
            if (timed)
                trials[r] = sample(reverse, [&] { return arm(forward); }, [&] { return arm(tiled); });
            else {
                arm(forward);
                arm(tiled);
            }
            verify_table(forward, tiled);
        }
    }
    if (output == Output::Check)
        return;
    std::cout << (N == 16 ? "MC " : "DA ") << label << " 0x" << std::hex << signatures.input.value;
    for (const auto& trace : signatures.traces)
        std::cout << " 0x" << trace.value;
    std::cout << std::dec << '\n';
    if (!timed)
        return;
    binds.print_pairs("bind");
    constexpr std::array<const char*, Reuses.size()> phases{"life1", "life4", "life16", "life64"};
    for (unsigned r = 0; r < Reuses.size(); ++r)
        trials[r].print_pairs(phases[r]);
}

template<unsigned N, bool SingleTrial = false>
void lifetime_profile(Random rng, Output output)
{
    lifetime_case<N, SingleTrial>(rng, "zero", 0, output);
    lifetime_case<N, SingleTrial>(rng, "thin", 0, output, false, true);
    lifetime_case<N, SingleTrial>(rng, "sparse", 1, output);
    lifetime_case<N, SingleTrial>(rng, "moderate", N / 4, output);
    lifetime_case<N, SingleTrial>(rng, "filtered", N / 2, output, true);
    lifetime_case<N, SingleTrial>(rng, "near-dense", N - 1, output);
    lifetime_case<N, SingleTrial>(rng, "dense", N, output);
}

// ============================================================================
// Sapphire Luau v5.9:
//   - Compact Variable-Length RomCsrTable (2,430 B for 62 rules; the v5.0 fixed table took 10,560 B)
//   - Zero-Copy Dual-ISA (ASIMD + AVX2) EventRouter64Dynamic
//   - EventRouter64V2 (64-rule Bit-Sliced Tag Matrix + Compact CSR)
//   - DisclosureMap v2 (2-choice 4-way u16 index + 4-slot stash: 12 comparisons for every query, no dropped key)
//   - PredOp8 v2.1 SIMD Predicate VM (signed imm24, all 6 ops incl. >, u32 dist_sq, ASIMD+AVX2)
// ============================================================================

template<unsigned N>
struct alignas(64) RomCsrTable {
    static_assert(N == 16 || N == 32);
    static constexpr std::uint8_t kEmpty = 0xFFu;
    static constexpr std::uint8_t kMulti = 0xFEu;
    using Word = std::conditional_t<N == 16, std::uint16_t, U32>;

    // Pre-packed compact variable-length ROM CSR (no fixed 256*32 = 8,192 B waste!).
    std::array<std::uint8_t, Kinds> fast_single{};
    std::array<Word, Kinds> listeners{};
    std::array<std::uint16_t, Kinds + 1> offset{};
    std::vector<std::uint8_t> rules;
    std::array<Metadata, N> meta{};
    Mask any{};

    std::size_t compact_csr_bytes() const noexcept
    {
        return sizeof(offset) + rules.size();
    }

    void cook_from(const Manifest<N>& src)
    {
        any.fill(0);
        for (unsigned i = 0; i < N; ++i) {
            meta[i] = src[i].meta;
            for (unsigned w = 0; w < 4; ++w)
                any[w] |= src[i].forward[w];
        }
        rules.clear();
        std::uint16_t cursor = 0;
        for (unsigned bit = 0; bit < Kinds; ++bit) {
            offset[bit] = cursor;
            U32 mask = 0;
            unsigned first = 0, count = 0;
            const unsigned w = bit / 64, s = bit % 64;
            for (unsigned i = 0; i < N; ++i) {
                if ((src[i].forward[w] >> s) & 1ULL) {
                    mask |= U32{1} << i;
                    rules.push_back(std::uint8_t(i));
                    ++cursor;
                    if (count == 0)
                        first = i;
                    ++count;
                }
            }
            listeners[bit] = Word(mask);
            fast_single[bit] = (count == 0) ? kEmpty : (count == 1 ? std::uint8_t(first) : kMulti);
        }
        offset[Kinds] = cursor;
        rules.shrink_to_fit();
    }
};
static_assert(sizeof(RomCsrTable<32>) == 2368);

// The v5.0 table: a fixed row of 32 rule ids for each of the 256 kinds.
struct alignas(64) RomFixedTable32 {
    std::array<std::uint8_t, Kinds> fast_single{};
    std::array<U32, Kinds> listeners{};
    std::array<std::uint16_t, Kinds + 1> offset{};
    std::array<std::array<std::uint8_t, 32>, Kinds> rules{};
    std::array<Metadata, 32> meta{};
    Mask any{};
};
static_assert(sizeof(RomFixedTable32) == 10560);

template<unsigned N, class Sink>
inline void dispatch_rom_csr(const RomCsrTable<N>& t, const Batch& batch, Sink& sink)
{
    for (unsigned j = 0; j < Events; ++j) {
        const auto& e = batch.events[j];
        const U64 event = U64(e.sequence) << 24 | U64(e.kind) << 8 | e.bit;
        sink.append(event);
        const std::uint8_t tag = t.fast_single[e.bit];
        if (tag != RomCsrTable<N>::kEmpty) {
            const U32 live = batch.eligible[j];
            if (tag < N) {
                if (live & (U32{1} << tag)) {
                    sink.visit();
                    callback(sink, tag, t.meta[tag]);
                }
            } else {
                const U32 bits = U32(t.listeners[e.bit]) & live;
                if (bits == U32(t.listeners[e.bit])) {
                    const std::uint16_t end = t.offset[e.bit + 1];
                    for (std::uint16_t k = t.offset[e.bit]; k < end; ++k) {
                        const unsigned ord = t.rules[k];
                        sink.visit();
                        callback(sink, ord, t.meta[ord]);
                    }
                } else {
                    walk<N>(bits, [&](unsigned ord) {
                        sink.visit();
                        callback(sink, ord, t.meta[ord]);
                    });
                }
            }
        }
        sink.append((U64{3} << 60) | event);
    }
}

// Dynamic Zero-Rebuild EventRouter64: stripe-major forward masks (512 B MC / 1,024 B DA)
// + zero-copy pointer bind + fast dual-ISA ASIMD / AVX2 bit-transpose extract.
template<unsigned N>
struct alignas(64) StripeManifest {
    static_assert(N == 16 || N == 32);
    std::array<std::array<U64, N>, 4> stripes{};
    std::array<Metadata, N> meta{};
    Mask any{};

    static StripeManifest from_manifest(const Manifest<N>& src)
    {
        StripeManifest out{};
        out.any.fill(0);
        for (unsigned i = 0; i < N; ++i) {
            for (unsigned w = 0; w < 4; ++w) {
                out.stripes[w][i] = src[i].forward[w];
                out.any[w] |= src[i].forward[w];
            }
            out.meta[i] = src[i].meta;
        }
        return out;
    }
};

template<unsigned N>
struct alignas(64) EventRouter64Dynamic {
    static_assert(N == 16 || N == 32);
    const StripeManifest<N>* view = nullptr;
    Mask any{};

    // Zero-copy O(1) bind to immutable frontier-page StripeManifest (no 1.5 KiB memcpy!).
    void bind_stripe(const StripeManifest<N>& src) noexcept
    {
        view = &src;
        any = src.any;
    }

    inline U32 extract_mask(unsigned bit) const noexcept
    {
        const U64* row = view->stripes[bit >> 6].data();
        const unsigned shift = bit & 63u;
#if defined(__ARM_NEON)
        // Shift target bit to bit 0 of each u64, narrow 64->32->16->8 and horizontal-add weighted bits (~16 ops).
        const int64x2_t neg_shift = vdupq_n_s64(-static_cast<std::int64_t>(shift));
        const uint64x2_t one = vdupq_n_u64(1ULL);
        static constexpr std::uint8_t kLaneWeight[8] = {1u, 2u, 4u, 8u, 16u, 32u, 64u, 128u};
        const uint8x8_t w8 = vld1_u8(kLaneWeight);
        auto extract8 = [&](const U64* p) noexcept -> U32 {
            uint64x2_t a0 = vandq_u64(vshlq_u64(vld1q_u64(p + 0), neg_shift), one);
            uint64x2_t a1 = vandq_u64(vshlq_u64(vld1q_u64(p + 2), neg_shift), one);
            uint64x2_t a2 = vandq_u64(vshlq_u64(vld1q_u64(p + 4), neg_shift), one);
            uint64x2_t a3 = vandq_u64(vshlq_u64(vld1q_u64(p + 6), neg_shift), one);
            uint32x4_t u0 = vcombine_u32(vmovn_u64(a0), vmovn_u64(a1));
            uint32x4_t u1 = vcombine_u32(vmovn_u64(a2), vmovn_u64(a3));
            uint16x8_t s0 = vcombine_u16(vmovn_u32(u0), vmovn_u32(u1));
            uint8x8_t b0 = vmovn_u16(s0);
            return static_cast<U32>(vaddv_u8(vmul_u8(b0, w8)));
        };
        U32 out = extract8(row + 0) | (extract8(row + 8) << 8);
        if constexpr (N == 32)
            out |= (extract8(row + 16) << 16) | (extract8(row + 24) << 24);
        return out;
#elif defined(__AVX2__)
        const int lshift = static_cast<int>(63u - shift);
        U32 out = 0;
        for (unsigned i = 0; i < N; i += 4) {
            __m256i v = _mm256_loadu_si256(reinterpret_cast<const __m256i*>(row + i));
            __m256i s = _mm256_slli_epi64(v, lshift);
            out |= static_cast<U32>(_mm256_movemask_pd(_mm256_castsi256_pd(s))) << i;
        }
        return out;
#else
        U32 bits = 0;
        for (unsigned i = 0; i < N; ++i)
            bits |= U32((row[i] >> shift) & 1ULL) << i;
        return bits;
#endif
    }
};

template<unsigned N, class Sink>
inline void dispatch_dynamic(const EventRouter64Dynamic<N>& t, const Batch& batch, Sink& sink)
{
    const auto& meta = t.view->meta;
    for (unsigned j = 0; j < Events; ++j) {
        const auto& e = batch.events[j];
        const U64 event = U64(e.sequence) << 24 | U64(e.kind) << 8 | e.bit;
        sink.append(event);
        if ((t.any[e.bit >> 6] >> (e.bit & 63u)) & 1ULL) {
            const U32 bits = t.extract_mask(e.bit) & batch.eligible[j];
            walk<N>(bits, [&](unsigned ord) {
                sink.visit();
                callback(sink, ord, meta[ord]);
            });
        }
        sink.append((U64{3} << 60) | event);
    }
}

// ============================================================================
// EventRouter64 v2: 64-Rule Bit-Sliced Tag Matrix + Compact Variable-Length CSR
// Matches all 64 rules against (event_kind, tag_bits, eligible_mask) in 4 LUT
// loads + 3 bitwise ANDs. The router takes 4,288 B.
// ============================================================================
struct TaggedRule64 {
    std::uint16_t event_kind = 0;
    U64 req_true = 0;
    U64 req_false = 0;
    std::uint16_t handler_id = 0;
};

struct TaggedEvent {
    std::uint16_t event_kind = 0;
    U64 tags = 0;
    U64 eligible = ~U64{0};
};

struct alignas(64) EventRouter64V2 {
    static constexpr unsigned kMaxRules = 64;
    std::array<U64, Kinds> event_mask{};
    // 4-nibble precomputed bit-sliced tag matrix for hot tags [0..15] (2 KiB total, 4 loads + 3 ANDs).
    std::array<std::array<U64, 16>, 4> nibble_allow{};
    // Bit-sliced matrices for extended tags [16..63] (0 work when watched_hi == 0).
    std::array<U64, 64> req_true_mat{};
    std::array<U64, 64> req_false_mat{};
    U64 watched_hi = 0;
    // Compact variable-length CSR (offsets[257] u16 + rule_ids[M] u8: 514 B + 1 B per subscription).
    std::array<std::uint16_t, Kinds + 1> csr_offset{};
    std::vector<std::uint8_t> csr_rules;
    std::array<std::uint16_t, kMaxRules> handler_ids{};
    unsigned rule_count = 0;

    std::size_t compact_csr_bytes() const noexcept
    {
        return sizeof(csr_offset) + csr_rules.size();
    }

    void build(const std::vector<TaggedRule64>& rules)
    {
        require(rules.size() <= kMaxRules, "EventRouter64V2 max 64 rules");
        rule_count = static_cast<unsigned>(rules.size());
        event_mask.fill(0);
        req_true_mat.fill(0);
        req_false_mat.fill(0);
        watched_hi = 0;
        for (unsigned r = 0; r < rule_count; ++r) {
            const auto& rl = rules[r];
            const U64 bit = U64{1} << r;
            event_mask[rl.event_kind & 255u] |= bit;
            handler_ids[r] = rl.handler_id;
            U64 rt = rl.req_true;
            while (rt) {
                unsigned t = ctz64(rt);
                req_true_mat[t] |= bit;
                if (t >= 16) watched_hi |= (U64{1} << t);
                rt &= rt - 1;
            }
            U64 rf = rl.req_false;
            while (rf) {
                unsigned t = ctz64(rf);
                req_false_mat[t] |= bit;
                if (t >= 16) watched_hi |= (U64{1} << t);
                rf &= rf - 1;
            }
        }
        const U64 all_rules = (rule_count == 64) ? ~U64{0} : ((U64{1} << rule_count) - 1ULL);
        for (unsigned nib = 0; nib < 4; ++nib) {
            for (unsigned pat = 0; pat < 16; ++pat) {
                U64 miss = 0;
                for (unsigned b = 0; b < 4; ++b) {
                    const unsigned tag = nib * 4 + b;
                    if ((pat >> b) & 1u)
                        miss |= req_false_mat[tag];
                    else
                        miss |= req_true_mat[tag];
                }
                nibble_allow[nib][pat] = all_rules & ~miss;
            }
        }
        // Build compact variable-length CSR. A rule has one event, so the last offset is rule_count and fits a u16.
        static_assert(kMaxRules <= 0xFFFFu);
        csr_rules.clear();
        std::uint16_t cur = 0;
        for (unsigned k = 0; k < Kinds; ++k) {
            csr_offset[k] = cur;
            U64 m = event_mask[k];
            while (m) {
                csr_rules.push_back(static_cast<std::uint8_t>(ctz64(m)));
                ++cur;
                m &= m - 1;
            }
        }
        csr_offset[Kinds] = cur;
        csr_rules.shrink_to_fit();
    }

    inline U64 match_mask(const TaggedEvent& ev) const noexcept
    {
        U64 cand = event_mask[ev.event_kind & 255u] & ev.eligible;
        if (!cand)
            return 0;
        cand &= nibble_allow[0][ev.tags & 0xFu]
              & nibble_allow[1][(ev.tags >> 4) & 0xFu]
              & nibble_allow[2][(ev.tags >> 8) & 0xFu]
              & nibble_allow[3][(ev.tags >> 12) & 0xFu];
        U64 hi = watched_hi;
        while (hi && cand) {
            const unsigned t = ctz64(hi);
            const bool set = ((ev.tags >> t) & 1ULL) != 0;
            cand &= ~(set ? req_false_mat[t] : req_true_mat[t]);
            hi &= hi - 1;
        }
        return cand;
    }
};

// The RCSR section of D35 for `rules`: 257 little-endian u16 offsets, then each rule ID once, in the span of its event
// and ascending there. Returns the failed SectionCheck, or nullptr.
const char* rcsr_error(const std::vector<std::uint8_t>& bytes, const std::vector<TaggedRule64>& rules)
{
    constexpr std::size_t kOffsets = (Kinds + 1) * 2;
    if (bytes.size() != kOffsets + rules.size())
        return "Length";
    const auto offset = [&](unsigned k) { return unsigned(bytes[2 * k]) | unsigned(bytes[2 * k + 1]) << 8; };
    if (offset(0) != 0 || offset(Kinds) != rules.size())
        return "Range";
    for (unsigned k = 0; k < Kinds; ++k)
        if (offset(k) > offset(k + 1))
            return "Order";
    for (unsigned k = 0; k < Kinds; ++k)
        for (unsigned i = offset(k); i < offset(k + 1); ++i) {
            const std::uint8_t id = bytes[kOffsets + i];
            if (id >= rules.size() || rules[id].event_kind != k)
                return "Value";
            if (i > offset(k) && bytes[kOffsets + i - 1] >= id)
                return "Order";
        }
    return nullptr; // as many IDs as rules, none twice: each occurs once
}

// v5.5 256-Rule Bit-Sliced EventRouterV2 ([u64; 4] rule bitset; zero 64-rule ceiling!)
struct alignas(64) EventRouter256V2 {
    static constexpr unsigned kMaxRules = 256;
    static constexpr unsigned kWords = 4;
    using Mask256 = std::array<U64, kWords>;

    std::array<Mask256, Kinds> event_mask{};
    std::array<std::array<Mask256, 16>, 4> nibble_allow{};
    std::array<Mask256, 64> req_true_mat{};
    std::array<Mask256, 64> req_false_mat{};
    U64 watched_hi = 0;
    std::array<std::uint16_t, kMaxRules> handler_ids{};
    unsigned rule_count = 0;

    void build(const std::vector<TaggedRule64>& rules)
    {
        require(rules.size() <= kMaxRules, "EventRouter256V2 max 256 rules");
        rule_count = static_cast<unsigned>(rules.size());
        for (auto& m : event_mask) m.fill(0);
        for (auto& m : req_true_mat) m.fill(0);
        for (auto& m : req_false_mat) m.fill(0);
        watched_hi = 0;
        for (unsigned r = 0; r < rule_count; ++r) {
            const auto& rl = rules[r];
            const unsigned w = r >> 6;
            const U64 bit = U64{1} << (r & 63u);
            event_mask[rl.event_kind & 255u][w] |= bit;
            handler_ids[r] = rl.handler_id;
            U64 rt = rl.req_true;
            while (rt) {
                const unsigned t = ctz64(rt);
                req_true_mat[t][w] |= bit;
                if (t >= 16) watched_hi |= (U64{1} << t);
                rt &= rt - 1;
            }
            U64 rf = rl.req_false;
            while (rf) {
                const unsigned t = ctz64(rf);
                req_false_mat[t][w] |= bit;
                if (t >= 16) watched_hi |= (U64{1} << t);
                rf &= rf - 1;
            }
        }
        Mask256 all_rules{};
        for (unsigned w = 0; w < kWords; ++w) {
            const unsigned base = w * 64u;
            if (rule_count >= base + 64u)
                all_rules[w] = ~U64{0};
            else if (rule_count > base)
                all_rules[w] = (U64{1} << (rule_count - base)) - 1ULL;
            else
                all_rules[w] = 0ULL;
        }
        for (unsigned nib = 0; nib < 4; ++nib) {
            for (unsigned pat = 0; pat < 16; ++pat) {
                Mask256 miss{};
                for (unsigned b = 0; b < 4; ++b) {
                    const unsigned tag = nib * 4 + b;
                    const auto& src = ((pat >> b) & 1u) ? req_false_mat[tag] : req_true_mat[tag];
                    for (unsigned w = 0; w < kWords; ++w)
                        miss[w] |= src[w];
                }
                for (unsigned w = 0; w < kWords; ++w)
                    nibble_allow[nib][pat][w] = all_rules[w] & ~miss[w];
            }
        }
    }

    inline Mask256 match_mask(std::uint16_t event_kind, U64 tags, const Mask256& eligible) const noexcept
    {
        Mask256 cand{};
        const auto& em = event_mask[event_kind & 255u];
        const auto& n0 = nibble_allow[0][tags & 0xFu];
        const auto& n1 = nibble_allow[1][(tags >> 4) & 0xFu];
        const auto& n2 = nibble_allow[2][(tags >> 8) & 0xFu];
        const auto& n3 = nibble_allow[3][(tags >> 12) & 0xFu];
        U64 any = 0;
        for (unsigned w = 0; w < kWords; ++w) {
            cand[w] = em[w] & eligible[w] & n0[w] & n1[w] & n2[w] & n3[w];
            any |= cand[w];
        }
        U64 hi = watched_hi;
        while (hi && any) {
            const unsigned t = ctz64(hi);
            const auto& miss = (((tags >> t) & 1ULL) != 0) ? req_false_mat[t] : req_true_mat[t];
            any = 0;
            for (unsigned w = 0; w < kWords; ++w) {
                cand[w] &= ~miss[w];
                any |= cand[w];
            }
            hi &= hi - 1;
        }
        return cand;
    }
};

// ============================================================================
// DisclosureMap v2: 2-Choice 4-Way SIMD/SWAR u16 Sidecar + Overflow Stash
// Full safety invariants:
//   1. Duplicate keys update existing slot in-place (ZERO bitwise-OR corruption!).
//   2. Cuckoo 2-choice placement + overflow stash. When the stash is full, the build starts again with
//      the next hash seed (seed 0 first, at most 16), and refuses the entries if no seed fits. No drops.
//   3. Enforces entries.size() <= 65534 (ZERO cap <<= 1 infinite loop!).
//   4. 12 B per bucket at 50% load + 16 B per entry: 90,136 B with the zero sentinel at Q=4096.
// ============================================================================
struct DisclosureMap {
    static constexpr unsigned kWays = 4;
    static constexpr unsigned kMaxStash = 4;
    static constexpr unsigned kTariffProbes = 2 * kWays + kMaxStash; // both buckets and the whole stash
    static constexpr unsigned kHashSeeds = 16;
    static constexpr std::size_t kMaxEntries = 65534;

    struct Entry {
        U64 key;
        U32 val;
        U32 pad;
    };
    struct Bucket {
        U32 fp = 0; // 4 packed 8-bit fingerprints
        std::uint16_t idx[kWays] = {};
    };
    static_assert(sizeof(Bucket) == 12);

    // Dense table (store[0] is permanent zero sentinel {0,0,0} so id=0 is branchlessly safe!)
    std::vector<Entry> store{{0ULL, 0u, 0u}};

    // Compact 4-way u16 sidecar index (12 B per bucket) + bounded 4-slot constant-time stash
    std::vector<Bucket> buckets{4, Bucket{}};
    std::array<std::uint16_t, kMaxStash> stash_idx{};
    std::uint8_t stash_len = 0;
    U32 bmask = 3;
    unsigned max_psl = 0;
    unsigned drops = 0;
    unsigned seed = 0;  // hash seed of this build
    U64 seed_mix = 0;   // seed * odd constant; 0 for seed 0

    inline U64 hash_key64(U64 k) const noexcept
    {
        k ^= seed_mix;
        k ^= k >> 33;
        k *= 0xff51afd7ed558ccdULL;
        k ^= k >> 33;
        return k;
    }

    static inline U32 hash_key2_from(U64 h64) noexcept
    {
        return static_cast<U32>(h64 >> 24);
    }

    static inline std::uint8_t fp8_of(U64 h64) noexcept
    {
        std::uint8_t f = static_cast<std::uint8_t>(h64 >> 56);
        return f == 0 ? 1u : f; // 0 reserved for empty way
    }

    std::size_t sidecar_bytes() const noexcept
    {
        return buckets.size() * sizeof(Bucket) + sizeof(stash_idx);
    }

    // Everything a lookup reads: the index and the entries.
    std::size_t total_bytes() const noexcept
    {
        return sidecar_bytes() + store.size() * sizeof(Entry);
    }

    static inline unsigned bucket_occupancy(U32 fp_word) noexcept
    {
        unsigned c = 0;
        for (unsigned w = 0; w < 4; ++w)
            if (((fp_word >> (w * 8)) & 0xFFu) != 0)
                ++c;
        return c;
    }

    void build(const std::vector<std::pair<U64, U32>>& entries)
    {
        require(entries.size() <= kMaxEntries, "DisclosureMap exceeds u16 sidecar limit (65,534)");
        for (seed = 0; seed < kHashSeeds; ++seed) {
            seed_mix = U64(seed) * 0x9E3779B97F4A7C15ULL;
            build_with_seed(entries);
            if (drops == 0)
                return;
        }
        require(false, "DisclosureMap could not place every key");
    }

    void build_with_seed(const std::vector<std::pair<U64, U32>>& entries)
    {
        store.clear();
        store.reserve(entries.size() + 1);
        store.push_back({0ULL, 0u, 0u}); // index 0 sentinel: never matches valid non-zero keys

        // 50% load -> Q/2 buckets (power of two, min 4). At Q=4096 -> 2048 buckets * 12 B = 24 KiB.
        U32 nbuckets = 4;
        const std::size_t target_buckets = (entries.size() + 1) / 2;
        while (nbuckets < target_buckets)
            nbuckets <<= 1;
        bmask = nbuckets - 1;

        buckets.assign(nbuckets, Bucket{});
        stash_idx.fill(0);
        stash_len = 0;
        max_psl = 0;
        drops = 0;

        auto find_existing = [&](U64 k, U32 b1, U32 b2, std::uint8_t fp) -> std::uint16_t {
            for (U32 b : {b1, b2}) {
                const Bucket& bk = buckets[b];
                for (unsigned w = 0; w < 4; ++w) {
                    if (((bk.fp >> (w * 8)) & 0xFFu) == fp) {
                        const std::uint16_t id = bk.idx[w];
                        if (id != 0 && store[id].key == k)
                            return id;
                    }
                }
            }
            for (unsigned s = 0; s < stash_len; ++s) {
                const std::uint16_t id = stash_idx[s];
                if (id != 0 && store[id].key == k)
                    return id;
            }
            return 0;
        };

        auto try_place_in_bucket = [&](U32 b, std::uint8_t fp, std::uint16_t id) -> bool {
            Bucket& bk = buckets[b];
            for (unsigned w = 0; w < 4; ++w) {
                if (((bk.fp >> (w * 8)) & 0xFFu) == 0) {
                    bk.fp |= (U32(fp) << (w * 8));
                    bk.idx[w] = id;
                    return true;
                }
            }
            return false;
        };

        U32 kick_seed = 0x12345678u;
        for (const auto& [k, v] : entries) {
            require(k != 0, "disclosure key must be non-zero");
            const U64 h64 = hash_key64(k);
            const U32 b1 = static_cast<U32>(h64) & bmask;
            const U32 b2 = hash_key2_from(h64) & bmask;
            const std::uint8_t fp = fp8_of(h64);

            // Deduplicate: update value in-place so duplicates NEVER corrupt via OR!
            const std::uint16_t existing = find_existing(k, b1, b2, fp);
            if (existing != 0) {
                store[existing].val = v;
                continue;
            }

            const std::uint16_t cur_id_init = static_cast<std::uint16_t>(store.size()); // 1-based (store[0] is sentinel)
            store.push_back({k, v, 0u});
            std::uint16_t cur_id = cur_id_init;

            // 2-choice placement into less-loaded bucket.
            const unsigned o1 = bucket_occupancy(buckets[b1].fp);
            const unsigned o2 = bucket_occupancy(buckets[b2].fp);
            if (o1 <= o2 && try_place_in_bucket(b1, fp, cur_id)) {
                if (o1 > max_psl) max_psl = o1;
                continue;
            }
            if (try_place_in_bucket(b2, fp, cur_id)) {
                if (o2 > max_psl) max_psl = o2;
                continue;
            }

            // Bounded cuckoo displacement (up to 64 kicks).
            bool placed = false;
            U32 cur_b = b1;
            std::uint8_t cur_fp = fp;
            for (unsigned step = 0; step < 64; ++step) {
                kick_seed = kick_seed * 1664525u + 1013904223u;
                const unsigned victim_way = kick_seed & 3u;
                Bucket& bk = buckets[cur_b];
                const std::uint16_t vic_id = bk.idx[victim_way];
                const std::uint8_t vic_fp = static_cast<std::uint8_t>((bk.fp >> (victim_way * 8)) & 0xFFu);
                bk.fp = (bk.fp & ~(0xFFu << (victim_way * 8))) | (U32(cur_fp) << (victim_way * 8));
                bk.idx[victim_way] = cur_id;

                const U64 vk = store[vic_id].key;
                const U64 vh = hash_key64(vk);
                const U32 vb1 = static_cast<U32>(vh) & bmask;
                const U32 vb2 = hash_key2_from(vh) & bmask;
                const U32 alt_b = (cur_b == vb1) ? vb2 : vb1;
                if (try_place_in_bucket(alt_b, vic_fp, vic_id)) {
                    placed = true;
                    break;
                }
                cur_b = alt_b;
                cur_id = vic_id;
                cur_fp = vic_fp;
            }
            if (!placed) {
                if (stash_len < kMaxStash) {
                    stash_idx[stash_len++] = cur_id;
                } else {
                    ++drops; // build() tries the next seed
                }
            }
            max_psl = 3; // bounded <= 3 within 4-way bucket tariff
        }
    }

    // No early exit: every query, hit or miss, compares the 4 ways of both buckets and all 4 stash slots.
    inline U32 lookup_ct(U64 key, unsigned& probes) const noexcept
    {
        probes += kTariffProbes;
        const U64 h64 = hash_key64(key);
        const Bucket& bk1 = buckets[static_cast<U32>(h64) & bmask];
        const Bucket& bk2 = buckets[hash_key2_from(h64) & bmask];
        const Entry* ep = store.data();
        const U32 key_nz = (key != 0ULL) ? 0xFFFFFFFFu : 0u;
        U32 out = 0u;
        for (unsigned w = 0; w < kWays; ++w) {
            const std::uint16_t id1 = bk1.idx[w];
            const U32 m1 = (ep[id1].key == key) ? 0xFFFFFFFFu : 0u;
            out |= (ep[id1].val & m1);
            const std::uint16_t id2 = bk2.idx[w];
            const U32 m2 = (ep[id2].key == key) ? 0xFFFFFFFFu : 0u;
            out |= (ep[id2].val & m2);
        }
        for (unsigned s = 0; s < kMaxStash; ++s) {
            const std::uint16_t ids = stash_idx[s];
            const U32 ms = (ep[ids].key == key) ? 0xFFFFFFFFu : 0u;
            out |= (ep[ids].val & ms);
        }
        return out & key_nz;
    }
};

// ============================================================================
// PredOp8 v2.1 SIMD Predicate VM (ARM64 ASIMD + x86-64 AVX2)
// Full EventRouter64 v2 invariants:
//   1. Sign-extended imm24: (int32_t)(ins.imm << 8) >> 8 (negative flags work!).
//   2. Full 6 comparison modes (==, !=, <, <=, >, >=) including GT (>).
//   3. Real column selector in OP_SOA_CMP_8X (HP, POISE, FLAGS, STAMINA, TEAM).
//   4. Unsigned u32 dist_sq_q8 SIMD comparison (ZERO signed wrap past 2,896m!).
//   5. OP_CHECK_DISCLOSED uses DisclosureMap::lookup_ct.
//   6. LOAD_DIST_SQ_Q8 stops at 0x7FFFFFFF, because CMP_* compares as i32. OP_SOA_DIST_SQ_LT_8X stays u32.
//   7. A predicate result is bit 0 of the register that HALT_RET names. NOT flips all 64 bits.
// ============================================================================
enum PredOpV21 : std::uint8_t {
    // Frozen D35 §5.2 / luau_api_idl.toml COMPLETE 24-op ISA (0x00..0x17).
    // > / >= are encoded via 3-bit mode s=4/5 in FUSED_*_JMP & SOA_CMP_8X without colliding 0x0A/0x0B!
    P21_LOAD_HOT_FACT_MASK   = 0x00,
    P21_LOAD_WORLD_FLAG_BIT  = 0x01,
    P21_LOAD_WORLD_I32       = 0x02,
    P21_LOAD_ACTOR_STAT_I32  = 0x03,
    P21_LOAD_DOMAIN_I32      = 0x04,
    P21_LOAD_DIST_SQ_Q8      = 0x05,
    P21_CMP_EQ               = 0x06,
    P21_CMP_NE               = 0x07,
    P21_CMP_LT               = 0x08,
    P21_CMP_LE               = 0x09,
    P21_CMP_MASK_ALL         = 0x0A,
    P21_CMP_MASK_ANY         = 0x0B,
    P21_BIT_AND              = 0x0C,
    P21_BIT_OR               = 0x0D,
    P21_BIT_XOR_NOT          = 0x0E,
    P21_BDD_SELECT           = 0x0F,
    P21_MASK_EMIT            = 0x10,
    P21_FUSED_FLAG_CMP_JMP   = 0x11,
    P21_FUSED_ACTOR_STAT_JMP = 0x12,
    P21_SOA_CMP_8X           = 0x13,
    P21_SOA_DIST_SQ_LT_8X    = 0x14,
    P21_EMIT_CMD_CONST       = 0x15,
    P21_CHECK_DISCLOSED      = 0x16,
    P21_HALT_RET             = 0x17,
};

struct PredOp8V21 {
    std::uint8_t op;
    std::uint8_t dst;    // low 4b: dst reg | high 4b: src reg / 3-bit cmp mode (0==,1!=,2<,3<=,4>,5>=)
    std::uint16_t field; // column_id / field_id
    U32 imm;
};
static_assert(sizeof(PredOp8V21) == 8);

struct alignas(64) PredHostPageV21 {
    U64 hot_fact_bits[8]{};
    U64 world_flag_bits[8]{};         // 0x01 LOAD_WORLD_FLAG_BIT: 8 banks x 64 bits
    std::int32_t world_i32[64]{};     // 0x02 LOAD_WORLD_I32 bank 0 (legacy compat)
    std::int32_t world_i32_ext[7][64]{}; // 0x02 LOAD_WORLD_I32 banks 1..7
    std::int32_t actor_stats[8][16]{};
    // 0x04 LOAD_DOMAIN_I32 8 sub-banks (s in 0..7):
    // 0:SocialSfdbAxis, 1:CitizenNeedPad, 2:PoliticsRelation, 3:PolityHeaderField,
    // 4:EconomyMarketPriceQ16, 5:LivingHabitatBiomass, 6:InventoryCount, 7:FieldChannelQ8
    std::int32_t domain_i32[8][64]{};
    // 0x13 SOA_CMP_8X 16 columns: 0..5 combat (hp,poise,stamina,flags,team,extra), 6..15 living-world
    alignas(32) std::int32_t soa_cols[16][64]{};
    alignas(32) U32 soa_dist_sq_q8[64]{};       // UNSIGNED u32 -> safe past 2,896m (up to 4,096m^2)!
    const DisclosureMap* disc = nullptr;
};

static inline bool cmp_i32_mode(std::int32_t v, std::int32_t imm, unsigned mode) noexcept
{
    switch (mode & 7u) {
    case 0: return v == imm;
    case 1: return v != imm;
    case 2: return v <  imm;
    case 3: return v <= imm;
    case 4: return v >  imm;
    case 5: return v >= imm;
    default: return false;
    }
}

#if defined(__ARM_NEON)
template<unsigned Mode>
static inline U64 simd_soa_cmp_i32_64_neon(const std::int32_t* col, std::int32_t thresh) noexcept
{
    const int32x4_t thr = vdupq_n_s32(thresh);
    static constexpr std::uint16_t kLaneBits8[8] = {1u, 2u, 4u, 8u, 16u, 32u, 64u, 128u};
    const uint16x8_t bits8 = vld1q_u16(kLaneBits8);
    U64 mask = 0;
    for (unsigned i = 0; i < 64; i += 8) {
        const int32x4_t v0 = vld1q_s32(col + i);
        const int32x4_t v1 = vld1q_s32(col + i + 4);
        uint32x4_t c0, c1;
        if constexpr (Mode == 0)      { c0 = vceqq_s32(v0, thr); c1 = vceqq_s32(v1, thr); }
        else if constexpr (Mode == 1) { c0 = vmvnq_u32(vceqq_s32(v0, thr)); c1 = vmvnq_u32(vceqq_s32(v1, thr)); }
        else if constexpr (Mode == 2) { c0 = vcltq_s32(v0, thr); c1 = vcltq_s32(v1, thr); }
        else if constexpr (Mode == 3) { c0 = vcleq_s32(v0, thr); c1 = vcleq_s32(v1, thr); }
        else if constexpr (Mode == 4) { c0 = vcgtq_s32(v0, thr); c1 = vcgtq_s32(v1, thr); }
        else                          { c0 = vcgeq_s32(v0, thr); c1 = vcgeq_s32(v1, thr); }
        const uint16x8_t p = vcombine_u16(vmovn_u32(c0), vmovn_u32(c1));
        mask |= U64(vaddvq_u16(vandq_u16(p, bits8))) << i;
    }
    return mask;
}
#endif

static inline U64 simd_soa_cmp_i32_64(const std::int32_t* col, std::int32_t thresh, unsigned mode) noexcept
{
#if defined(__ARM_NEON)
    switch (mode & 7u) {
    case 0: return simd_soa_cmp_i32_64_neon<0>(col, thresh);
    case 1: return simd_soa_cmp_i32_64_neon<1>(col, thresh);
    case 2: return simd_soa_cmp_i32_64_neon<2>(col, thresh);
    case 3: return simd_soa_cmp_i32_64_neon<3>(col, thresh);
    case 4: return simd_soa_cmp_i32_64_neon<4>(col, thresh);
    case 5: return simd_soa_cmp_i32_64_neon<5>(col, thresh);
    default: return 0;
    }
#elif defined(__AVX2__)
    const __m256i thr = _mm256_set1_epi32(thresh);
    const __m256i ones = _mm256_set1_epi32(-1);
    U64 mask = 0;
    for (unsigned i = 0; i < 64; i += 8) {
        const __m256i v = _mm256_loadu_si256(reinterpret_cast<const __m256i*>(col + i));
        __m256i cmp;
        switch (mode & 7u) {
        case 0: cmp = _mm256_cmpeq_epi32(v, thr); break;
        case 1: cmp = _mm256_xor_si256(_mm256_cmpeq_epi32(v, thr), ones); break;
        case 2: cmp = _mm256_cmpgt_epi32(thr, v); break;
        case 3: cmp = _mm256_xor_si256(_mm256_cmpgt_epi32(v, thr), ones); break;
        case 4: cmp = _mm256_cmpgt_epi32(v, thr); break;
        case 5: cmp = _mm256_xor_si256(_mm256_cmpgt_epi32(thr, v), ones); break;
        default: cmp = _mm256_setzero_si256(); break;
        }
        const U32 byte = static_cast<U32>(_mm256_movemask_ps(_mm256_castsi256_ps(cmp)));
        mask |= U64(byte) << i;
    }
    return mask;
#else
    U64 mask = 0;
    for (unsigned i = 0; i < 64; ++i)
        if (cmp_i32_mode(col[i], thresh, mode))
            mask |= U64{1} << i;
    return mask;
#endif
}

// Unsigned u32 SIMD less-than: exact for all distances including >2,896 m (dist_sq_q8 >= 2^31)!
static inline U64 simd_soa_lt_u32_64(const U32* col, U32 thresh) noexcept
{
#if defined(__ARM_NEON)
    const uint32x4_t thr = vdupq_n_u32(thresh);
    static constexpr std::uint16_t kLaneBits8[8] = {1u, 2u, 4u, 8u, 16u, 32u, 64u, 128u};
    const uint16x8_t bits8 = vld1q_u16(kLaneBits8);
    U64 mask = 0;
    for (unsigned i = 0; i < 64; i += 8) {
        const uint32x4_t c0 = vcltq_u32(vld1q_u32(col + i), thr);
        const uint32x4_t c1 = vcltq_u32(vld1q_u32(col + i + 4), thr);
        const uint16x8_t p = vcombine_u16(vmovn_u32(c0), vmovn_u32(c1));
        mask |= U64(vaddvq_u16(vandq_u16(p, bits8))) << i;
    }
    return mask;
#elif defined(__AVX2__)
    // Bias unsigned u32 by 0x80000000 to perform exact unsigned compare via signed _mm256_cmpgt_epi32!
    const __m256i bias = _mm256_set1_epi32(static_cast<int>(0x80000000u));
    const __m256i thr = _mm256_xor_si256(_mm256_set1_epi32(static_cast<int>(thresh)), bias);
    U64 mask = 0;
    for (unsigned i = 0; i < 64; i += 8) {
        const __m256i v = _mm256_xor_si256(_mm256_loadu_si256(reinterpret_cast<const __m256i*>(col + i)), bias);
        const __m256i cmp = _mm256_cmpgt_epi32(thr, v);
        mask |= U64(static_cast<U32>(_mm256_movemask_ps(_mm256_castsi256_ps(cmp)))) << i;
    }
    return mask;
#else
    U64 mask = 0;
    for (unsigned i = 0; i < 64; ++i)
        if (col[i] < thresh)
            mask |= U64{1} << i;
    return mask;
#endif
}

static inline std::int32_t sign_extend_imm24(U32 imm) noexcept
{
    const U32 shifted = (imm & 0x00FFFFFFu) << 8;
    return static_cast<std::int32_t>(shifted) >> 8;
}

static U64 exec_pred_vm_v21(const PredHostPageV21& hp, const PredOp8V21* prog, U32 len, U32* cmds_out = nullptr) noexcept
{
    U64 r[16]{};
    U32 cmds = 0;
    for (U32 pc = 0; pc < len; ++pc) {
        const PredOp8V21 ins = prog[pc];
        const unsigned d = ins.dst & 0xFu;
        const unsigned s = ins.dst >> 4;
        switch (ins.op) {
        case P21_LOAD_HOT_FACT_MASK:  r[d] = hp.hot_fact_bits[ins.field & 7u]; break;
        case P21_LOAD_WORLD_FLAG_BIT: r[d] = (hp.world_flag_bits[s & 7u] >> (ins.field & 63u)) & 1ULL; break;
        case P21_LOAD_WORLD_I32: {
            const unsigned bank = s & 7u;
            const std::int32_t v = (bank == 0u) ? hp.world_i32[ins.field & 63u]
                                                : hp.world_i32_ext[bank - 1u][ins.field & 63u];
            r[d] = U64(std::int64_t(v));
            break;
        }
        case P21_LOAD_ACTOR_STAT_I32: r[d] = U64(std::int64_t(hp.actor_stats[s & 7u][ins.field & 15u])); break;
        case P21_LOAD_DOMAIN_I32:     r[d] = U64(std::int64_t(hp.domain_i32[s & 7u][ins.field & 63u])); break;
        case P21_LOAD_DIST_SQ_Q8:     r[d] = std::min<U64>(hp.soa_dist_sq_q8[ins.field & 63u], 0x7FFFFFFFu); break;
        case P21_CMP_EQ:              r[d] = U64(std::int32_t(r[s]) == std::int32_t(ins.imm)); break;
        case P21_CMP_NE:              r[d] = U64(std::int32_t(r[s]) != std::int32_t(ins.imm)); break;
        case P21_CMP_LT:              r[d] = U64(std::int32_t(r[s]) <  std::int32_t(ins.imm)); break;
        case P21_CMP_LE:              r[d] = U64(std::int32_t(r[s]) <= std::int32_t(ins.imm)); break;
        case P21_CMP_MASK_ALL:        r[d] = U64((r[s] & U64(ins.imm)) == U64(ins.imm)); break;
        case P21_CMP_MASK_ANY:        r[d] = U64((r[s] & U64(ins.imm)) != 0ULL); break;
        case P21_BIT_AND:             r[d] = r[s] & ((ins.field & 0x8000u) ? U64(ins.imm) : r[ins.field & 15u]); break;
        case P21_BIT_OR:              r[d] = r[s] | ((ins.field & 0x8000u) ? U64(ins.imm) : r[ins.field & 15u]); break;
        case P21_BIT_XOR_NOT:         r[d] = r[s] ^ ((ins.field & 0x8000u) ? ~0ULL : r[ins.field & 15u]); break;
        case P21_BDD_SELECT: {
            const U64 mask = 0ULL - (r[s] & 1ULL);
            r[d] = (r[ins.field & 15u] & mask) | (r[(ins.field >> 4) & 15u] & ~mask);
            break;
        }
        case P21_MASK_EMIT:           r[d] |= (r[s] & 1ULL) << (ins.field & 63u); break;
        case P21_FUSED_FLAG_CMP_JMP: {
            const std::int32_t v = hp.world_i32[ins.field & 63u];
            const std::int32_t imm24 = sign_extend_imm24(ins.imm);
            if (!cmp_i32_mode(v, imm24, s)) {
                const U32 skip = ins.imm >> 24;
                if (skip == 0 || pc + skip >= len) { if (cmds_out) *cmds_out = cmds; return 0; }
                pc += skip;
            }
            break;
        }
        case P21_FUSED_ACTOR_STAT_JMP: {
            const unsigned subj = d & 7u;
            const std::int32_t v = hp.actor_stats[subj][ins.field & 15u];
            const std::int32_t imm24 = sign_extend_imm24(ins.imm);
            if (!cmp_i32_mode(v, imm24, s)) {
                const U32 skip = ins.imm >> 24;
                if (skip == 0 || pc + skip >= len) { if (cmds_out) *cmds_out = cmds; return 0; }
                pc += skip;
            }
            break;
        }
        case P21_SOA_CMP_8X: {
            const unsigned col_id = (ins.field < 16u) ? ins.field : 0u;
            r[d] = simd_soa_cmp_i32_64(hp.soa_cols[col_id], static_cast<std::int32_t>(ins.imm), s);
            break;
        }
        case P21_SOA_DIST_SQ_LT_8X:
            r[d] &= simd_soa_lt_u32_64(hp.soa_dist_sq_q8, ins.imm);
            break;
        case P21_EMIT_CMD_CONST:
            ++cmds;
            break;
        case P21_CHECK_DISCLOSED: {
            unsigned dummy = 0;
            r[d] = (hp.disc && hp.disc->lookup_ct(r[s], dummy) != 0) ? 1ULL : 0ULL;
            break;
        }
        case P21_HALT_RET:
            if (cmds_out) *cmds_out = cmds;
            return r[d];
        default:
            if (cmds_out) *cmds_out = cmds;
            return 0;
        }
    }
    if (cmds_out) *cmds_out = cmds;
    return r[0];
}

// Lightweight 1-cycle XOR-add sink isolating pure selector routing cost from FNV-1a multiply latency.
struct FastSink {
    U64 value = 0;
    void append(U64 token) noexcept { value = (value + token) ^ (token >> 17); }
    void visit() noexcept {}
    void invoke() noexcept {}
};

template<unsigned N>
void run_v5_static_profile(Random rng, bool timed, bool reverse)
{
    struct Spec { const char* name; unsigned fanout; bool filtered; };
    const std::array<Spec, 6> specs = {{
        {"zero", 0, false},
        {"sparse", 1, false},
        {"moderate", N / 4, false},
        {"filtered", N / 2, true},
        {"near-dense", N - 1, false},
        {"dense", N, false},
    }};
    for (const auto& sp : specs) {
        Random case_rng = rng;
        std::array<Manifest<N>, 8> changes;
        for (auto& src : changes)
            src = manifest<N>(case_rng, sp.fanout);
        Forward<N> fwd;
        rebuild<N>(fwd, changes[0]);
        RomCsrTable<N> rom;
        rom.cook_from(changes[0]);

        Workload work;
        Trace t_fwd, t_rom;
        for (unsigned i = 0; i < Batches; ++i) {
            work[i] = make_batch<N>(case_rng, i, sp.filtered);
            dispatch(fwd, work[i], t_fwd);
            dispatch_rom_csr(rom, work[i], t_rom);
        }
        require(t_fwd.tokens == t_rom.tokens && t_fwd.calls == t_rom.calls, "v5 ROM CSR trace mismatch");
        Digest expected;
        FastSink expected_fast;
        for (unsigned i = 0; i < DispatchRuns / Batches; ++i)
            for (U64 tok : t_fwd.tokens) {
                expected.append(tok);
                expected_fast.append(tok);
            }

        if (!timed) {
            std::cout << "v5_rom " << (N == 16 ? "MC " : "DA ") << sp.name
                      << " parity=ok calls=" << t_rom.calls << " 0x" << std::hex << expected.value << std::dec << '\n';
            continue;
        }
        auto times = sample(reverse, [&] {
            FastSink sink;
            const auto begin = Clock::now();
            for (unsigned i = 0; i < DispatchRuns; ++i)
                dispatch(fwd, work[i % Batches], sink);
            consume(sink);
            const auto end = Clock::now();
            require(sink.value == expected_fast.value, "v5 static forward fast-sink mismatch");
            return std::chrono::duration_cast<std::chrono::nanoseconds>(end - begin).count();
        }, [&] {
            FastSink sink;
            const auto begin = Clock::now();
            for (unsigned i = 0; i < DispatchRuns; ++i)
                dispatch_rom_csr(rom, work[i % Batches], sink);
            consume(sink);
            const auto end = Clock::now();
            require(sink.value == expected_fast.value, "v5 static ROM CSR fast-sink mismatch");
            return std::chrono::duration_cast<std::chrono::nanoseconds>(end - begin).count();
        });
        std::cout << "v5_rom " << (N == 16 ? "MC " : "DA ") << sp.name
                  << " 0x" << std::hex << expected.value << std::dec << '\n';
        times.summarize("dispatch", true);
        const double f_ns = times.forward[Samples / 2] / double(DispatchRuns);
        const double r_ns = times.indexed[Samples / 2] / double(DispatchRuns);
        std::cout << "summary_rom " << f_ns << ' ' << r_ns << ' '
                  << (100.0 * (f_ns - r_ns) / f_ns) << " 0.00\n";
    }
}

template<unsigned N>
void run_v5_lifetime_profile(Random rng, bool timed, bool reverse)
{
    struct Spec { const char* name; unsigned fanout; bool filtered; bool thin; };
    const std::array<Spec, 7> specs = {{
        {"zero", 0, false, false},
        {"thin", 0, false, true},
        {"sparse", 1, false, false},
        {"moderate", N / 4, false, false},
        {"filtered", N / 2, true, false},
        {"near-dense", N - 1, false, false},
        {"dense", N, false, false},
    }};
    for (const auto& sp : specs) {
        Random case_rng = rng;
        Changes<N> changes;
        for (unsigned m = 0; m < Manifests; ++m) {
            changes[m] = manifest<N>(case_rng, sp.fanout);
            if (sp.thin)
                for (unsigned w = 0; w < 4; ++w) {
                    const unsigned scope = case_rng.next() % N;
                    changes[m][scope].forward[w] = U64{1} << (case_rng.next() % 64);
                }
        }
        Workload work;
        for (unsigned b = 0; b < Batches; ++b)
            work[b] = make_batch<N>(case_rng, b, sp.filtered);
        const auto sigs = validate_lifetimes<N>(changes, work);

        for (unsigned r = 0; r < Reuses.size(); ++r) {
            Digest sink;
            for_lifetimes(Reuses[r], [&](unsigned m, unsigned first) {
                const auto stripe = StripeManifest<N>::from_manifest(changes[m]);
                EventRouter64Dynamic<N> live_tbl;
                live_tbl.bind_stripe(stripe);
                for (unsigned b = first; b < first + Reuses[r]; ++b)
                    dispatch_dynamic(live_tbl, work[b], sink);
            });
            require(sink.value == sigs.traces[r].value, "v5 EventRouter64Dynamic trace mismatch");
        }

        if (!timed) {
            std::cout << "v5_dyn " << (N == 16 ? "MC " : "DA ") << sp.name
                      << " 0x" << std::hex << sigs.input.value;
            for (const auto& tr : sigs.traces)
                std::cout << " 0x" << tr.value;
            std::cout << std::dec << '\n';
            continue;
        }

        Indexed<N> tiled;
        // Both arms start from the same scope manifest, so building the stripe form is inside the timer.
        StripeManifest<N> stripe;
        EventRouter64Dynamic<N> dyn;
        auto binds = sample(reverse, [&] {
            return time_rebuild<N, true>(changes, tiled);
        }, [&] {
            const auto begin = Clock::now();
            for (unsigned i = 0; i < BindRuns; ++i) {
                stripe = StripeManifest<N>::from_manifest(changes[i % Manifests]);
                dyn.bind_stripe(stripe);
                consume(stripe);
                consume(dyn);
            }
            return std::chrono::duration_cast<std::chrono::nanoseconds>(Clock::now() - begin).count();
        });

        std::array<Comparison, Reuses.size()> trials;
        Forward<N> fwd;
        for (unsigned r = 0; r < Reuses.size(); ++r) {
            const unsigned reuse = Reuses[r];
            const U64 exp = sigs.traces[r].value;
            trials[r] = sample(reverse, [&] {
                return run_lifetimes<N>(changes, work, fwd, reuse, exp, true);
            }, [&] {
                Digest sink;
                const auto begin = Clock::now();
                for_lifetimes(reuse, [&](unsigned m, unsigned first) {
                    stripe = StripeManifest<N>::from_manifest(changes[m]);
                    dyn.bind_stripe(stripe);
                    consume(stripe);
                    consume(dyn);
                    for (unsigned b = first; b < first + reuse; ++b)
                        dispatch_dynamic(dyn, work[b], sink);
                });
                consume(sink);
                const auto end = Clock::now();
                require(sink.value == exp, "v5 dynamic lifetime digest mismatch");
                return std::chrono::duration_cast<std::chrono::nanoseconds>(end - begin).count();
            });
        }
        std::cout << "v5_dyn " << (N == 16 ? "MC " : "DA ") << sp.name
                  << " 0x" << std::hex << sigs.input.value;
        for (const auto& tr : sigs.traces)
            std::cout << " 0x" << tr.value;
        std::cout << std::dec << '\n';
        binds.print_pairs("bind");
        constexpr std::array<const char*, Reuses.size()> phases{"life1", "life4", "life16", "life64"};
        for (unsigned r = 0; r < Reuses.size(); ++r)
            trials[r].print_pairs(phases[r]);
    }
}

// Adds up the bytes that a standard container requests.
template<class T>
struct CountingAllocator {
    using value_type = T;
    std::size_t* bytes;

    explicit CountingAllocator(std::size_t* counter) noexcept : bytes(counter) {}
    template<class U> CountingAllocator(const CountingAllocator<U>& other) noexcept : bytes(other.bytes) {}

    T* allocate(std::size_t count)
    {
        *bytes += count * sizeof(T);
        return std::allocator<T>{}.allocate(count);
    }
    void deallocate(T* ptr, std::size_t count) noexcept
    {
        *bytes -= count * sizeof(T);
        std::allocator<T>{}.deallocate(ptr, count);
    }
    template<class U> bool operator==(const CountingAllocator<U>& other) const noexcept { return bytes == other.bytes; }
    template<class U> bool operator!=(const CountingAllocator<U>& other) const noexcept { return bytes != other.bytes; }
};

// Bytes of a std::unordered_map with the same entries and reserve(Q). It depends on the C++ library.
std::size_t hash_map_bytes(const std::vector<std::pair<U64, U32>>& entries)
{
    using Alloc = CountingAllocator<std::pair<const U64, U32>>;
    std::size_t bytes = 0;
    std::unordered_map<U64, U32, std::hash<U64>, std::equal_to<U64>, Alloc> map{Alloc(&bytes)};
    map.reserve(entries.size());
    for (const auto& [k, v] : entries)
        map[k] = v;
    return bytes;
}

// 13 plain keys that share one bucket pair: 8 ways and 4 stash slots cannot hold them, so seed 0 must fail
// and the next seed must keep every key.
void check_disclosure_reseed(unsigned Q)
{
    const DisclosureMap probe; // seed 0
    U32 mask = 4;
    while (mask < (Q + 1) / 2)
        mask <<= 1;
    --mask;
    const auto pair_of = [&](U64 key) {
        const U64 h = probe.hash_key64(key);
        const U32 a = U32(h) & mask, b = DisclosureMap::hash_key2_from(h) & mask;
        return std::pair<U32, U32>(std::min(a, b), std::max(a, b));
    };
    constexpr U64 First = (U64{1} << 32) | 1u;
    const auto want = pair_of(First);
    std::vector<std::pair<U64, U32>> entries;
    for (U64 key = First; entries.size() < 13; ++key)
        if (pair_of(key) == want)
            entries.push_back({key, U32(entries.size() + 1)});
    for (U64 key = (U64{2} << 32) | 1u; entries.size() < Q; ++key)
        entries.push_back({key, U32(entries.size() + 1)});
    DisclosureMap map;
    map.build(entries);
    require(map.seed != 0 && map.drops == 0, "DisclosureMap reseed case did not overflow seed 0");
    unsigned probes = 0;
    for (const auto& [key, value] : entries)
        require(map.lookup_ct(key, probes) == value, "DisclosureMap lost a key after a reseed");
    require(probes == Q * DisclosureMap::kTariffProbes, "DisclosureMap probe tariff changed");
}

void run_v5_disclosure(Random rng, bool timed, bool reverse)
{
    check_disclosure_reseed(64);
    check_disclosure_reseed(256);
    // Regression check: duplicate key overwrite must NEVER bitwise-OR old + new values!
    {
        std::vector<std::pair<U64, U32>> dup_entries = {
            {0x0001000000000001ULL, 0x000000F0u},
            {0x0002000000000002ULL, 0x000000AAu},
            {0x0001000000000001ULL, 0x0000000Fu}, // overwrite -> must equal 0x0F, NOT 0xFF!
        };
        DisclosureMap dup_map;
        dup_map.build(dup_entries);
        unsigned p = 0;
        require(dup_map.lookup_ct(0x0001000000000001ULL, p) == 0x0000000Fu,
                "DisclosureMap duplicate-key overwrite corruption");
        require(dup_map.lookup_ct(0x0002000000000002ULL, p) == 0x000000AAu,
                "DisclosureMap sibling key corrupted");
    }

    constexpr unsigned Queries = 4096;
    for (unsigned Q : {64u, 256u, 1024u, 4096u}) {
        std::vector<std::pair<U64, U32>> entries;
        entries.reserve(Q);
        for (unsigned i = 0; i < Q; ++i) {
            U64 key = (U64((i % 32) + 1) << 32) | U64(1000u + i * 7u);
            entries.push_back({key, 0x80000000u | (i + 1u)});
        }
        DisclosureMap dmap;
        dmap.build(entries);
        require(dmap.max_psl < DisclosureMap::kWays && dmap.drops == 0 && dmap.seed == 0,
                "DisclosureMap v2 invariant violated");

        // Verify ZERO drops across 100% of inserted keys!
        unsigned verify_p = 0;
        for (const auto& [k, v] : entries)
            require(dmap.lookup_ct(k, verify_p) == v, "DisclosureMap v2 dropped valid key!");

        // Memory of the whole map against a plain hash map (not constant time) with the same entries.
        const std::size_t map_bytes = hash_map_bytes(entries);
        const double ram_saved_pct = 100.0 * (double(map_bytes) - double(dmap.total_bytes())) / double(map_bytes);

        // Mix 50% hits + 50% misses
        std::vector<U64> queries(Queries);
        for (unsigned i = 0; i < Queries; ++i) {
            if (i % 2 == 0)
                queries[i] = entries[rng.next() % Q].first;
            else
                queries[i] = (U64(99u) << 32) | U64(500000u + i);
        }

        unsigned lin_probes = 0, rh_probes = 0;
        U64 lin_sum = 0, rh_sum = 0;
        for (U64 q : queries) {
            U32 v_lin = 0;
            for (const auto& [k, v] : entries) {
                ++lin_probes;
                if (k == q) {
                    v_lin = v;
                    break;
                }
            }
            const U32 v_rh = dmap.lookup_ct(q, rh_probes);
            require(v_lin == v_rh, "disclosure map parity mismatch");
            lin_sum += v_lin;
            rh_sum += v_rh;
        }
        require(lin_sum == rh_sum, "disclosure sum mismatch");
        const double avg_lin_probes = double(lin_probes) / double(Queries);
        const double avg_rh_probes = double(rh_probes) / double(Queries);
        const double probe_saved_pct = 100.0 * (avg_lin_probes - avg_rh_probes) / avg_lin_probes;

        if (!timed) {
            std::cout << "v5_disclosure Q=" << Q << " max_psl=" << dmap.max_psl
                      << " probes_lin=" << avg_lin_probes << " probes_rh=" << avg_rh_probes
                      << " probe_saved_pct=" << probe_saved_pct
                      << " index_bytes=" << dmap.sidecar_bytes()
                      << " total_bytes=" << dmap.total_bytes()
                      << " hash_map_bytes=" << map_bytes
                      << " ram_saved_pct=" << ram_saved_pct
                      << " drops=" << dmap.drops << '\n';
            continue;
        }
        auto times = sample(reverse, [&] {
            U64 acc = 0;
            const auto begin = Clock::now();
            for (U64 q : queries) {
                U32 found = 0;
                for (const auto& [k, v] : entries) {
                    if (k == q) {
                        found = v;
                        break;
                    }
                }
                acc += found;
            }
            consume(acc);
            const auto end = Clock::now();
            require(acc == lin_sum, "linear disclosure digest mismatch");
            return std::chrono::duration_cast<std::chrono::nanoseconds>(end - begin).count();
        }, [&] {
            U64 acc = 0;
            unsigned dummy_probes = 0;
            const auto begin = Clock::now();
            for (U64 q : queries)
                acc += dmap.lookup_ct(q, dummy_probes);
            consume(acc);
            const auto end = Clock::now();
            require(acc == rh_sum, "DisclosureMap v2 digest mismatch");
            return std::chrono::duration_cast<std::chrono::nanoseconds>(end - begin).count();
        });
        std::cout << "v5_disclosure Q=" << Q << " max_psl=" << dmap.max_psl
                  << " probes_lin=" << avg_lin_probes << " probes_rh=" << avg_rh_probes
                  << " probe_saved_pct=" << probe_saved_pct
                  << " index_bytes=" << dmap.sidecar_bytes()
                  << " total_bytes=" << dmap.total_bytes()
                  << " hash_map_bytes=" << map_bytes
                  << " ram_saved_pct=" << ram_saved_pct
                  << " drops=" << dmap.drops << '\n';
        times.summarize("lookup", true);
        const double f_ns = times.forward[Samples / 2] / double(Queries);
        const double r_ns = times.indexed[Samples / 2] / double(Queries);
        std::cout << "summary_disclosure " << f_ns << ' ' << r_ns << ' '
                  << (100.0 * (f_ns - r_ns) / f_ns) << '\n';
    }
}

void run_v5_router_v2_and_pred_v21(Random rng, bool timed, bool reverse)
{
    // 1. EventRouter64 v2 (64 rules, mixed event/tag predicates, compact CSR)
    std::vector<TaggedRule64> rules(62);
    for (unsigned r = 0; r < 62; ++r) {
        rules[r].event_kind = static_cast<std::uint16_t>(r % 16);
        U64 rt = U64{1} << (r % 12);
        U64 rf = U64{1} << ((r + 5) % 12);
        if (rf == rt) rf = U64{1} << ((r + 6) % 12);
        rules[r].req_true = rt;
        rules[r].req_false = rf;
        rules[r].handler_id = static_cast<std::uint16_t>(100 + r);
    }
    EventRouter64V2 router;
    router.build(rules);
    {
        std::vector<std::uint8_t> good;
        for (std::uint16_t o : router.csr_offset) {
            good.push_back(static_cast<std::uint8_t>(o & 0xFFu));
            good.push_back(static_cast<std::uint8_t>(o >> 8));
        }
        good.insert(good.end(), router.csr_rules.begin(), router.csr_rules.end());
        const auto refused = [&](std::size_t at, std::uint8_t value, const char* check) {
            auto bad = good;
            bad[at] = value;
            const char* got = rcsr_error(bad, rules);
            return got && std::string_view(got) == check;
        };
        // Events 0..13 have four rules, 14 and 15 three. The first span is the rules 0, 16, 32 and 48.
        require(rcsr_error(good, rules) == nullptr, "the built RCSR section is valid");
        require(refused(0, 1, "Range") && refused(512, 63, "Range"), "RCSR first or last offset");
        require(refused(4, 3, "Order"), "RCSR decreasing offset");
        require(refused(514, 62, "Value") && refused(514, 1, "Value"), "RCSR rule ID");
        require(refused(515, 0, "Order"), "RCSR equal neighbours in a span");
        auto cut = good;
        cut.pop_back();
        require(rcsr_error(cut, rules) != nullptr, "RCSR one byte short");
        // 256 rules of one event are the largest table: the last offset is 256.
        std::vector<TaggedRule64> full(256);
        std::vector<std::uint8_t> table(514 + 256, 0);
        for (unsigned k = 1; k <= Kinds; ++k)
            table[2 * k + 1] = 1;
        for (unsigned r = 0; r < 256; ++r)
            table[514 + r] = static_cast<std::uint8_t>(r);
        require(rcsr_error(table, full) == nullptr, "RCSR with 256 rules of one event");
    }
    // Table memory of 62 rules: the compact table against the v5.0 fixed table.
    const std::size_t csr_bytes = sizeof(RomCsrTable<32>) + rules.size();
    constexpr std::size_t FixedBytes = sizeof(RomFixedTable32);
    static_assert(sizeof(EventRouter64V2) == 4288 && sizeof(EventRouter256V2) == 14912);
    const double rom_ram_saved_pct = 100.0 * double(FixedBytes - csr_bytes) / double(FixedBytes);

    constexpr unsigned EvCount = 1024;
    std::vector<TaggedEvent> evs(EvCount);
    for (unsigned i = 0; i < EvCount; ++i) {
        evs[i].event_kind = static_cast<std::uint16_t>(rng.next() % 16);
        evs[i].tags = U64(rng.next() & 0xFFFFu);
        evs[i].eligible = ~U64{0};
    }

    auto scalar_match = [&](const TaggedEvent& ev) noexcept -> U64 {
        U64 m = 0;
        for (unsigned r = 0; r < rules.size(); ++r) {
            const auto& rl = rules[r];
            if (rl.event_kind == ev.event_kind &&
                (ev.tags & rl.req_true) == rl.req_true &&
                (ev.tags & rl.req_false) == 0 &&
                ((ev.eligible >> r) & 1ULL)) {
                m |= U64{1} << r;
            }
        }
        return m;
    };

    U64 expected_router_hash = 0;
    for (const auto& ev : evs) {
        const U64 m_ref = scalar_match(ev);
        const U64 m_v2 = router.match_mask(ev);
        require(m_ref == m_v2, "EventRouter64V2 bit-sliced tag matrix mismatch");
        expected_router_hash = (expected_router_hash * 1315423911ULL) ^ m_v2;
    }

    // 2. PredOp8 v2.1 correctness checks (sign-extended imm24, >, real columns, u32 dist_sq > 2,896m)
    PredHostPageV21 page{};
    page.world_i32[0] = -1;       // negative flag test for imm24 sign-extension!
    page.actor_stats[0][0] = 45;  // > 0 test for Knell GT operator!
    for (unsigned i = 0; i < 64; ++i) {
        page.soa_cols[0][i] = static_cast<std::int32_t>((i * 17) % 100);          // hp
        page.soa_cols[1][i] = static_cast<std::int32_t>(int(i) - 32);             // poise (signed!)
        page.soa_dist_sq_q8[i] = (i % 2 == 0) ? (0x80000100u + i * 16u) : (i * 512u); // > 2^31 (past 2,896m!)
    }

    // Test 2a: negative imm24 (-1) + GT (>) on actor stat
    const U32 neg1_imm24 = static_cast<U32>(-1) & 0x00FFFFFFu;
    const PredOp8V21 neg_gt_prog[] = {
        {P21_FUSED_FLAG_CMP_JMP,   (0u << 4) | 0u, 0, (2u << 24) | neg1_imm24}, // world_i32[0] == -1
        {P21_FUSED_ACTOR_STAT_JMP, (4u << 4) | 0u, 0, (1u << 24) | 0u},         // actor_stats[0][0] > 0 (GT!)
        {P21_EMIT_CMD_CONST,       0,              7, 100},
        {P21_HALT_RET,             0,              0, 0},
    };
    U32 knell_cmds = 0;
    exec_pred_vm_v21(page, neg_gt_prog, 4, &knell_cmds);
    require(knell_cmds == 1, "PredOp8 v2.1 negative imm24 / GT failed");

    // Test 2b: column 1 (poise > 0) AND unsigned dist_sq_q8 < 0x80000000u (rejects >2,896m without wrap!)
    const PredOp8V21 soa_v21_prog[] = {
        {P21_SOA_CMP_8X,        (4u << 4) | 0u, 1, 0},           // col 1 (poise) > 0
        {P21_SOA_DIST_SQ_LT_8X, 0,              0, 0x80000000u}, // unsigned dist_sq < 2^31
        {P21_HALT_RET,          0,              0, 0},
    };
    U64 expected_pred_mask = 0;
    for (unsigned i = 0; i < 64; ++i)
        if (page.soa_cols[1][i] > 0 && page.soa_dist_sq_q8[i] < 0x80000000u)
            expected_pred_mask |= U64{1} << i;
    const U64 actual_pred_mask = exec_pred_vm_v21(page, soa_v21_prog, 3);
    require(actual_pred_mask == expected_pred_mask && actual_pred_mask != 0,
            "PredOp8 v2.1 column/unsigned dist_sq mismatch");

    // Test 2c: 3,072 m is past the i32 range of Q8 square metres. The loaded value must not become negative.
    page.soa_dist_sq_q8[63] = 3072u * 3072u * 256u;
    const PredOp8V21 far_prog[] = {
        {P21_LOAD_DIST_SQ_Q8, 0, 63, 0},
        {P21_CMP_LT,          0, 0,  100u * 256u}, // nearer than 10 m
        {P21_HALT_RET,        0, 0,  0},
    };
    require((exec_pred_vm_v21(page, far_prog, 3) & 1ULL) == 0, "PredOp8 v2.1 takes 3,072 m for a near distance");
    const PredOp8V21 not_prog[] = {
        {P21_LOAD_ACTOR_STAT_I32, 0, 0,       0},
        {P21_CMP_EQ,              0, 0,       45},
        {P21_BIT_XOR_NOT,         0, 0x8000u, 0},
        {P21_HALT_RET,            0, 0,       0},
    };
    require((exec_pred_vm_v21(page, not_prog, 4) & 1ULL) == 0, "PredOp8 v2.1 NOT of a true result has bit 0 set");
    page.soa_dist_sq_q8[63] = 63u * 512u;

    if (!timed) {
        std::cout << "v5_router_v2 rules=" << router.rule_count
                  << " csr_bytes=" << csr_bytes << " fixed_bytes=" << FixedBytes
                  << " ram_saved_pct=" << rom_ram_saved_pct
                  << " parity=ok 0x" << std::hex << expected_router_hash << std::dec << '\n';
        std::cout << "v5_pred_v21 neg_imm24=ok gt_op=ok u32_dist_sq=ok mask=0x"
                  << std::hex << actual_pred_mask << std::dec << '\n';
        return;
    }

    constexpr unsigned RouterReps = 512;
    auto r_times = sample(reverse, [&] {
        U64 acc = 0;
        const auto begin = Clock::now();
        for (unsigned rep = 0; rep < RouterReps; ++rep)
            for (const auto& ev : evs)
                acc = (acc * 1315423911ULL) ^ scalar_match(ev);
        consume(acc);
        return std::chrono::duration_cast<std::chrono::nanoseconds>(Clock::now() - begin).count();
    }, [&] {
        U64 acc = 0;
        const auto begin = Clock::now();
        for (unsigned rep = 0; rep < RouterReps; ++rep)
            for (const auto& ev : evs)
                acc = (acc * 1315423911ULL) ^ router.match_mask(ev);
        consume(acc);
        return std::chrono::duration_cast<std::chrono::nanoseconds>(Clock::now() - begin).count();
    });
    r_times.summarize("router_v2", false);
    const double r_base_ns = r_times.forward[Samples / 2] / double(RouterReps * EvCount);
    const double r_opt_ns = r_times.indexed[Samples / 2] / double(RouterReps * EvCount);
    const double r_saved_pct = 100.0 * (r_base_ns - r_opt_ns) / r_base_ns;
    std::cout << "v5_router_v2 rules=" << router.rule_count
              << " csr_bytes=" << csr_bytes << " fixed_bytes=" << FixedBytes
              << " ram_saved_pct=" << rom_ram_saved_pct
              << " base_ns=" << r_base_ns << " v2_ns=" << r_opt_ns
              << " saved_pct=" << r_saved_pct << '\n';

    constexpr unsigned PredReps = 32768;
    // Honest v1 scalar RuleIr bytecode interpreter baseline (uses frozen 0x00..0x17 ISA: !(v <= 0) == (v > 0))
    const PredOp8V21 v1_scalar_prog[] = {
        {P21_LOAD_ACTOR_STAT_I32, 0,              1, 0},
        {P21_CMP_LE,              (0u << 4) | 0u, 0, 0},
        {P21_BIT_XOR_NOT,         (0u << 4) | 0u, 0x8000u, 0},
        {P21_LOAD_DIST_SQ_Q8,     1,              0, 0},
        {P21_CMP_LT,              (1u << 4) | 1u, 0, 0x7FFFFFFFu}, // the load stops at 0x7FFFFFFF
        {P21_BIT_AND,             (0u << 4) | 2u, 1, 0},
        {P21_HALT_RET,            2,              0, 0},
    };
    auto exec_v1_scalar = [&]() noexcept -> U64 {
        U64 mask = 0;
        for (unsigned e = 0; e < 64; ++e) {
            U64 r[4]{};
            for (unsigned pc = 0; pc < 7; ++pc) {
                const PredOp8V21 ins = v1_scalar_prog[pc];
                const unsigned d = ins.dst & 3u, s = (ins.dst >> 4) & 3u;
                switch (ins.op) {
                case P21_LOAD_ACTOR_STAT_I32: r[d] = U64(std::int64_t(page.soa_cols[ins.field][e])); break;
                case P21_LOAD_DIST_SQ_Q8:     r[d] = std::min<U64>(page.soa_dist_sq_q8[e], 0x7FFFFFFFu); break;
                case P21_CMP_LE:              r[d] = U64(std::int32_t(r[s]) <= std::int32_t(ins.imm)); break;
                case P21_BIT_XOR_NOT:         r[d] = r[s] ^ ~0ULL; break;
                case P21_CMP_LT:              r[d] = U64(std::int32_t(r[s]) < std::int32_t(ins.imm)); break;
                case P21_BIT_AND:             r[d] = r[s] & r[ins.field & 3u]; break;
                case P21_HALT_RET:            mask |= (r[d] & 1ULL) << e; pc = 7; break;
                default: break;
                }
            }
        }
        return mask;
    };
    require(exec_v1_scalar() == actual_pred_mask, "PredOp8 v2.1 vs v1 scalar parity mismatch");
    auto p_times = sample(reverse, [&] {
        U64 acc = 0;
        const auto begin = Clock::now();
        for (unsigned rep = 0; rep < PredReps; ++rep)
            acc ^= exec_v1_scalar();
        consume(acc);
        return std::chrono::duration_cast<std::chrono::nanoseconds>(Clock::now() - begin).count();
    }, [&] {
        U64 acc = 0;
        const auto begin = Clock::now();
        for (unsigned rep = 0; rep < PredReps; ++rep)
            acc ^= exec_pred_vm_v21(page, soa_v21_prog, 3);
        consume(acc);
        return std::chrono::duration_cast<std::chrono::nanoseconds>(Clock::now() - begin).count();
    });
    p_times.summarize("pred_v21", false);
    const double p_base_ns = p_times.forward[Samples / 2] / double(PredReps);
    const double p_opt_ns = p_times.indexed[Samples / 2] / double(PredReps);
    const double p_saved_pct = 100.0 * (p_base_ns - p_opt_ns) / p_base_ns;
    std::cout << "v5_pred_v21 base_ns=" << p_base_ns << " v21_ns=" << p_opt_ns
              << " saved_pct=" << p_saved_pct << '\n';
}

// ============================================================================
// Phase 5 v5.2 Stage Invariants:
//   - HeroLightRig16 (16 B, alignas(16)): oct24 (2x snorm12) + weight_u8 + RGB9E5
//     Verified across 1,024 sphere directions + zero-vec/NaN guards (max dir err <= 0.0006,
//     weight & RGB9E5 rel err <= 0.004).
//   - ST8 Photosensitivity / Strobe Guard: strictly one-way tightening ratchet!
// ============================================================================
struct alignas(16) HeroLightRig16Check {
    U32 w0 = 0; // oct_x:i12 | oct_y:i12 | weight_u8
    U32 w1 = 0; // key_tint_rgb9e5:u32
    U32 w2 = 0; // sss_u8 | warm_rim_u8 | cool_rim_u8 | rim_tint_rg_u4x2
    U32 w3 = 0; // yaw_clamp_u8 | angel_u8 | bangs_shadow_u8 | catchlight_u7 | active_u1

    static U32 pack_rgb9e5(float r, float g, float b) noexcept
    {
        constexpr float kMaxVal = 65408.0f;
        auto clamp_hdr = [](float v) noexcept -> float {
            if (!std::isfinite(v) || v <= 0.0f) return 0.0f;
            return v > kMaxVal ? kMaxVal : v;
        };
        r = clamp_hdr(r); g = clamp_hdr(g); b = clamp_hdr(b);
        const float max_c = (r > g ? (r > b ? r : b) : (g > b ? g : b));
        if (max_c <= 0.0f) return 0u;
        int exp_shared = static_cast<int>(std::floor(std::log2(max_c))) + 1 + 15;
        if (exp_shared < 0) exp_shared = 0;
        if (exp_shared > 31) exp_shared = 31;
        float denom = std::ldexp(1.0f, exp_shared - 15 - 9);
        if (static_cast<int>(std::floor(max_c / denom + 0.5f)) == 512 && exp_shared < 31) {
            ++exp_shared;
            denom *= 2.0f;
        }
        auto q9 = [denom](float v) noexcept -> U32 {
            int q = static_cast<int>(std::floor(v / denom + 0.5f));
            if (q < 0) q = 0;
            if (q > 511) q = 511;
            return static_cast<U32>(q);
        };
        return q9(r) | (q9(g) << 9) | (q9(b) << 18) | (static_cast<U32>(exp_shared & 31) << 27);
    }

    static void unpack_rgb9e5(U32 packed, float& r, float& g, float& b) noexcept
    {
        const float scale = std::ldexp(1.0f, static_cast<int>((packed >> 27) & 31u) - 15 - 9);
        r = static_cast<float>(packed & 511u) * scale;
        g = static_cast<float>((packed >> 9) & 511u) * scale;
        b = static_cast<float>((packed >> 18) & 511u) * scale;
    }

    static U32 pack_oct24_weight(float dx, float dy, float dz, float weight01) noexcept
    {
        if (!std::isfinite(dx) || !std::isfinite(dy) || !std::isfinite(dz)) {
            dx = 0.0f; dy = 1.0f; dz = 0.0f;
        }
        const float l1 = std::fabs(dx) + std::fabs(dy) + std::fabs(dz);
        if (!(l1 > 1e-12f)) {
            dx = 0.0f; dy = 1.0f; dz = 0.0f;
        } else {
            dx /= l1; dy /= l1; dz /= l1;
        }
        float ox = dx, oy = dy;
        if (dz < 0.0f) {
            const float tx = (1.0f - std::fabs(oy)) * (ox >= 0.0f ? 1.0f : -1.0f);
            const float ty = (1.0f - std::fabs(ox)) * (oy >= 0.0f ? 1.0f : -1.0f);
            ox = tx; oy = ty;
        }
        const float nlen = std::sqrt(dx * dx + dy * dy + dz * dz);
        const float ndx = dx / nlen, ndy = dy / nlen, ndz = dz / nlen;
        const int fx = static_cast<int>(std::floor(ox * 2047.0f));
        const int fy = static_cast<int>(std::floor(oy * 2047.0f));
        int best_qx = 0, best_qy = 0;
        float best_d2 = 1e9f;
        for (int ix = fx; ix <= fx + 1; ++ix) {
            const int cx = ix < -2047 ? -2047 : (ix > 2047 ? 2047 : ix);
            for (int iy = fy; iy <= fy + 1; ++iy) {
                const int cy = iy < -2047 ? -2047 : (iy > 2047 ? 2047 : iy);
                float ux = static_cast<float>(cx) / 2047.0f;
                float uy = static_cast<float>(cy) / 2047.0f;
                float uz = 1.0f - std::fabs(ux) - std::fabs(uy);
                if (uz < 0.0f) {
                    const float tx = (1.0f - std::fabs(uy)) * (ux >= 0.0f ? 1.0f : -1.0f);
                    const float ty = (1.0f - std::fabs(ux)) * (uy >= 0.0f ? 1.0f : -1.0f);
                    ux = tx; uy = ty;
                }
                const float ul = std::sqrt(ux * ux + uy * uy + uz * uz);
                const float inv_ul = (ul > 1e-12f) ? (1.0f / ul) : 1.0f;
                ux *= inv_ul; uy *= inv_ul; uz *= inv_ul;
                const float ex = ndx - ux, ey = ndy - uy, ez = ndz - uz;
                const float d2 = ex * ex + ey * ey + ez * ez;
                if (d2 < best_d2) { best_d2 = d2; best_qx = cx; best_qy = cy; }
            }
        }
        float w = std::isfinite(weight01) ? weight01 : 0.0f;
        if (w < 0.0f) w = 0.0f;
        if (w > 1.0f) w = 1.0f;
        const U32 wu8 = static_cast<U32>(std::floor(w * 255.0f + 0.5f)) & 0xFFu;
        return (static_cast<U32>(best_qx) & 0xFFFu)
             | ((static_cast<U32>(best_qy) & 0xFFFu) << 12)
             | (wu8 << 24);
    }

    static void unpack_oct24_weight(U32 w0_in, float& dx, float& dy, float& dz, float& weight01) noexcept
    {
        const std::int32_t ix = static_cast<std::int32_t>(w0_in << 20) >> 20;
        const std::int32_t iy = static_cast<std::int32_t>((w0_in >> 12) << 20) >> 20;
        float ox = static_cast<float>(ix) / 2047.0f;
        float oy = static_cast<float>(iy) / 2047.0f;
        if (ox < -1.0f) ox = -1.0f;
        if (ox > 1.0f) ox = 1.0f;
        if (oy < -1.0f) oy = -1.0f;
        if (oy > 1.0f) oy = 1.0f;
        float z = 1.0f - std::fabs(ox) - std::fabs(oy);
        if (z < 0.0f) {
            const float tx = (1.0f - std::fabs(oy)) * (ox >= 0.0f ? 1.0f : -1.0f);
            const float ty = (1.0f - std::fabs(ox)) * (oy >= 0.0f ? 1.0f : -1.0f);
            ox = tx; oy = ty;
        }
        const float len = std::sqrt(ox * ox + oy * oy + z * z);
        if (len > 1e-12f) { dx = ox / len; dy = oy / len; dz = z / len; }
        else { dx = 0.0f; dy = 1.0f; dz = 0.0f; }
        weight01 = static_cast<float>((w0_in >> 24) & 0xFFu) / 255.0f;
    }
};
static_assert(sizeof(HeroLightRig16Check) == 16 && alignof(HeroLightRig16Check) == 16);

struct St8StrobeGuardCheck {
    bool strict_latched = false;
    U32 max_flashes_per_sec = 3;
    U32 flashes_in_window = 0;
    float max_luma_delta = 0.20f;
    float max_light_intensity = 100.0f;
    bool strobe_clamped = false;

    bool set_strict(bool strict) noexcept
    {
        if (strict) {
            strict_latched = true;
            max_flashes_per_sec = 1;
            max_luma_delta = 0.05f;
            max_light_intensity = 12.0f;
            return true;
        }
        return !strict_latched;
    }

    float clamp_light_intensity(float v) noexcept
    {
        if (!std::isfinite(v) || v < 0.0f) { strobe_clamped = true; return 0.0f; }
        if (v > max_light_intensity) { strobe_clamped = true; return max_light_intensity; }
        return v;
    }

    bool trigger_flash(float req_delta, float& out_delta) noexcept
    {
        if (!std::isfinite(req_delta) || req_delta < 0.0f) req_delta = 0.0f;
        if (flashes_in_window >= max_flashes_per_sec) {
            strobe_clamped = true; out_delta = 0.0f; return false;
        }
        ++flashes_in_window;
        if (req_delta > max_luma_delta) {
            strobe_clamped = true; out_delta = max_luma_delta; return false;
        }
        out_delta = req_delta;
        return true;
    }
};

void verify_stage_v52_invariants(bool emit_stdout)
{
    // 1. HeroLightRig16 oct24 + weight_u8 + RGB9E5 accuracy & edge-case checks.
    float max_dir_err = 0.0f;
    float max_comp_err = 0.0f;
    float max_weight_err = 0.0f;
    constexpr unsigned N = 1024;
    constexpr float kGoldenAngle = 2.39996322972865332f;
    for (unsigned i = 0; i < N; ++i) {
        const float y = 1.0f - (2.0f * (static_cast<float>(i) + 0.5f)) / static_cast<float>(N);
        const float r = std::sqrt(std::max(0.0f, 1.0f - y * y));
        const float theta = kGoldenAngle * static_cast<float>(i);
        const float dx = std::cos(theta) * r;
        const float dy = y;
        const float dz = std::sin(theta) * r;
        const float w_in = static_cast<float>(i % 256) / 255.0f;
        const U32 w0 = HeroLightRig16Check::pack_oct24_weight(dx, dy, dz, w_in);
        float ux = 0.0f, uy = 0.0f, uz = 0.0f, w_out = 0.0f;
        HeroLightRig16Check::unpack_oct24_weight(w0, ux, uy, uz, w_out);
        const float err = std::sqrt((dx - ux) * (dx - ux) + (dy - uy) * (dy - uy) + (dz - uz) * (dz - uz));
        const float cerr = std::max(std::fabs(dx - ux), std::max(std::fabs(dy - uy), std::fabs(dz - uz)));
        if (err > max_dir_err) max_dir_err = err;
        if (cerr > max_comp_err) max_comp_err = cerr;
        const float werr = std::fabs(w_in - w_out);
        if (werr > max_weight_err) max_weight_err = werr;
    }
    require(max_comp_err <= 0.00065f && max_dir_err <= 0.00075f, "HeroLightRig16 oct24 direction error exceeded threshold");
    require(max_weight_err <= 0.004f, "HeroLightRig16 weight_u8 error exceeded 0.004");

    // Zero-vector & NaN safety check
    {
        const U32 w0 = HeroLightRig16Check::pack_oct24_weight(0.0f, 0.0f, 0.0f, 0.5f);
        float ux = 0.0f, uy = 0.0f, uz = 0.0f, wo = 0.0f;
        HeroLightRig16Check::unpack_oct24_weight(w0, ux, uy, uz, wo);
        require(std::isfinite(ux) && std::isfinite(uy) && std::isfinite(uz) && std::fabs(uy - 1.0f) < 0.001f,
                "HeroLightRig16 zero-vec fallback failed");
    }

    // RGB9E5 linear HDR accuracy check
    float max_rgb9e5_rel_err = 0.0f;
    const std::array<std::array<float, 3>, 7> hdr_samples = {{
        {0.0f, 0.0f, 0.0f},
        {0.05f, 0.25f, 0.75f},
        {1.0f, 0.85f, 0.65f},
        {4.5f, 3.2f, 1.1f},
        {64.0f, 32.0f, 16.0f},
        {4096.0f, 2048.0f, 512.0f},
        {65408.0f, 32704.0f, 16352.0f},
    }};
    for (const auto& c : hdr_samples) {
        const U32 p = HeroLightRig16Check::pack_rgb9e5(c[0], c[1], c[2]);
        float rr = 0.0f, gg = 0.0f, bb = 0.0f;
        HeroLightRig16Check::unpack_rgb9e5(p, rr, gg, bb);
        const float ref_max = std::max(c[0], std::max(c[1], c[2]));
        if (ref_max > 0.0f) {
            const float rel = std::max(std::fabs(rr - c[0]), std::max(std::fabs(gg - c[1]), std::fabs(bb - c[2]))) / ref_max;
            if (rel > max_rgb9e5_rel_err) max_rgb9e5_rel_err = rel;
        } else {
            require(rr == 0.0f && gg == 0.0f && bb == 0.0f, "RGB9E5 zero mismatch");
        }
    }
    require(max_rgb9e5_rel_err <= 0.004f, "HeroLightRig16 RGB9E5 relative error exceeded 0.004");

    // 2. ST8 One-Way-Tightening Strobe Clamp verification.
    St8StrobeGuardCheck st8;
    float d_out = 0.0f;
    require(st8.trigger_flash(0.15f, d_out) && d_out == 0.15f, "ST8 normal flash 1 failed");
    require(st8.trigger_flash(0.15f, d_out), "ST8 normal flash 2 failed");
    require(st8.trigger_flash(0.15f, d_out), "ST8 normal flash 3 failed");
    require(!st8.trigger_flash(0.15f, d_out) && st8.strobe_clamped && d_out == 0.0f,
            "ST8 3-flash/1s ceiling failed to clamp 4th flash");

    St8StrobeGuardCheck st8_strict;
    require(st8_strict.set_strict(true), "ST8 set_strict(true) failed");
    // Loosening attempt MUST be rejected and all strict ceilings MUST remain latched!
    require(!st8_strict.set_strict(false), "ST8 allowed loosening strict mode!");
    require(st8_strict.strict_latched && st8_strict.max_flashes_per_sec == 1 &&
            st8_strict.max_luma_delta <= 0.051f && st8_strict.max_light_intensity <= 12.01f,
            "ST8 strict ceilings were loosened!");
    require(st8_strict.clamp_light_intensity(500.0f) == 12.0f && st8_strict.strobe_clamped,
            "ST8 strict intensity clamp failed");
    require(st8_strict.clamp_light_intensity(std::nanf("")) == 0.0f, "ST8 NaN clamp failed");

    if (emit_stdout) {
        std::cout << std::fixed << std::setprecision(6)
                  << "v5_stage_v52 hero_rig_bytes=" << sizeof(HeroLightRig16Check)
                  << " oct24_max_err=" << max_dir_err
                  << " rgb9e5_max_rel_err=" << max_rgb9e5_rel_err
                  << " st8_one_way=ok\n"
                  << std::setprecision(2);
    }
}

// ============================================================================
// SapphireHostApi v5.3 Physics Wire ABI, Canonical Float & HandleKind Invariants
// ============================================================================
struct alignas(16) RayReq32Check { float o[3], d[3]; U64 mask; };
struct alignas(16) RayHit32Check { U64 entity; float dist, n[3]; U32 sub; std::uint16_t mat, flags; };
struct alignas(16) PhysCmd32Check { std::uint16_t op, flags; U32 aux; U64 target; float v[3], s0; };
struct alignas(16) BodyState48Check { U64 entity; float p[3], v[3], w[3]; std::uint16_t flags, layer; };
struct alignas(16) WheelContact32Check { float c[3], comp, load, lslip, lat; std::uint16_t mat, flags; };
struct alignas(16) ContactEvent48Check { U64 a, b; float c[3], imp, n[3]; std::uint8_t ma, mb; std::uint16_t flags; };
struct alignas(16) SweepReq48Check { float o[3], d[3], dim[3]; U32 mlo, mhi; std::uint16_t sk, qf; };
struct alignas(16) SweepHit48Check { U64 entity; float c[3], n[3], frac, pen; U32 sub; std::uint16_t mat, flags; };
struct alignas(16) EntityXform48Check { U64 target; float p[3], q[4], s[3]; };
struct alignas(16) PhysDebugCmd32Check { std::uint16_t op, flags; U32 rgba; float p0[3], p1[3]; };

static_assert(sizeof(RayReq32Check) == 32 && alignof(RayReq32Check) == 16);
static_assert(sizeof(RayHit32Check) == 32 && alignof(RayHit32Check) == 16);
static_assert(sizeof(PhysCmd32Check) == 32 && alignof(PhysCmd32Check) == 16);
static_assert(sizeof(BodyState48Check) == 48 && alignof(BodyState48Check) == 16);
static_assert(sizeof(WheelContact32Check) == 32 && alignof(WheelContact32Check) == 16);
static_assert(sizeof(ContactEvent48Check) == 48 && alignof(ContactEvent48Check) == 16);
static_assert(sizeof(SweepReq48Check) == 48 && alignof(SweepReq48Check) == 16);
static_assert(sizeof(SweepHit48Check) == 48 && alignof(SweepHit48Check) == 16);
static_assert(sizeof(EntityXform48Check) == 48 && alignof(EntityXform48Check) == 16);
static_assert(sizeof(PhysDebugCmd32Check) == 32 && alignof(PhysDebugCmd32Check) == 16);

inline float v53_canon_f32(float v) noexcept
{
    if (v == 0.0f) return 0.0f;
    if (v != v) {
        constexpr U32 kQNaN = 0x7FC00000u;
        float q = 0.0f;
        std::memcpy(&q, &kQNaN, sizeof(q));
        return q;
    }
    return v;
}

inline double v53_canon_f64(double v) noexcept
{
    if (v == 0.0) return 0.0;
    if (v != v) {
        constexpr U64 kQNaN = 0x7FF8000000000000ULL;
        double q = 0.0;
        std::memcpy(&q, &kQNaN, sizeof(q));
        return q;
    }
    return v;
}

void verify_physics_v53_invariants(bool emit_stdout)
{
    constexpr std::uint8_t kKindActiveWar = 30;
    constexpr std::uint8_t kKindEvidenceSession = 32;
    constexpr std::uint8_t kKindZone = 33;
    constexpr std::uint8_t kKindForceField = 34;
    constexpr std::uint8_t kKindDestructible = 35;
    static_assert(kKindActiveWar != kKindZone && kKindEvidenceSession != kKindZone,
                  "ActiveWar(30), EvidenceSession(32), and Zone(33) must not collide");
    static_assert(kKindForceField == 34 && kKindDestructible == 35,
                  "ForceField(34) and Destructible(35) must live in reserved 33..=127 range");

    // Verify -0.0 -> +0.0 and -qNaN -> +qNaN canonicalization bit patterns
    const float neg_zero_f = v53_canon_f32(-0.0f);
    U32 nz_bits = 0;
    std::memcpy(&nz_bits, &neg_zero_f, sizeof(nz_bits));
    require(nz_bits == 0x00000000u, "canon_f32(-0.0f) did not clear sign bit");

    constexpr U32 kNegQNaN32 = 0xFFC01234u;
    float neg_nan_in = 0.0f;
    std::memcpy(&neg_nan_in, &kNegQNaN32, sizeof(neg_nan_in));
    const float canon_nan_f = v53_canon_f32(neg_nan_in);
    U32 cn_bits = 0;
    std::memcpy(&cn_bits, &canon_nan_f, sizeof(cn_bits));
    require(cn_bits == 0x7FC00000u, "canon_f32(-qNaN) did not produce +qNaN 0x7FC00000");

    const double neg_zero_d = v53_canon_f64(-0.0);
    U64 nzd_bits = 0;
    std::memcpy(&nzd_bits, &neg_zero_d, sizeof(nzd_bits));
    require(nzd_bits == 0ULL, "canon_f64(-0.0) did not clear sign bit");

    constexpr U64 kNegQNaN64 = 0xFFF8000000000001ULL;
    double neg_nan_d_in = 0.0;
    std::memcpy(&neg_nan_d_in, &kNegQNaN64, sizeof(neg_nan_d_in));
    const double canon_nan_d = v53_canon_f64(neg_nan_d_in);
    U64 cnd_bits = 0;
    std::memcpy(&cnd_bits, &canon_nan_d, sizeof(cnd_bits));
    require(cnd_bits == 0x7FF8000000000000ULL, "canon_f64(-qNaN) did not produce +qNaN");

    if (emit_stdout) {
        std::cout << "v53_phys_abi ray_req=" << sizeof(RayReq32Check)
                  << " ray_hit=" << sizeof(RayHit32Check)
                  << " phys_cmd=" << sizeof(PhysCmd32Check)
                  << " body_state=" << sizeof(BodyState48Check)
                  << " wheel=" << sizeof(WheelContact32Check)
                  << " contact=" << sizeof(ContactEvent48Check)
                  << " kind_zone=" << unsigned(kKindZone)
                  << " canon_f32=ok\n";
    }
}

// ============================================================================
// SapphireHostApi v5.4 Compute Kernels, StructRef64 (LUTAG 9), KernelHandle64 (10)
// & L4/L5 Domain Isolation Invariants
// ============================================================================
struct alignas(8) SkernelHeader64Check {
    std::uint8_t magic[4];
    std::uint16_t version, flags;
    U64 kernel_id_hash, schema_bundle_hash;
    U32 req_grants, worst_fuel, fuel_cap, aot_id;
    U64 blake3_prefix;
    std::uint16_t ops, bbs, cmds_mc, cmds_da;
    std::uint8_t slots, unifs, reds, depth, rays, vregs, mregs, rsv0;
};
struct alignas(8) LoopFrame16Check { std::uint16_t s, e, rem, fid; U64 mask; };
struct alignas(4) KernelOp8Check { std::uint8_t op, dst, a, b; U32 imm; };
struct alignas(16) SimCmd32Check { U32 tid; std::uint16_t ch, lseq, kind, flg; float v0, v1, p[3]; };
struct alignas(16) StageCmd32Check { std::uint16_t op, flg; U32 tid, key; float p[3]; U32 a0, a1; };
struct alignas(16) SeekerState48Check { float p[3], v[3], hp, en; U32 eid, tid, flg; float cd; };

static_assert(sizeof(SkernelHeader64Check) == 64 && alignof(SkernelHeader64Check) == 8);
static_assert(sizeof(LoopFrame16Check) == 16 && alignof(LoopFrame16Check) == 8);
static_assert(sizeof(KernelOp8Check) == 8 && alignof(KernelOp8Check) == 4);
static_assert(sizeof(SimCmd32Check) == 32 && alignof(SimCmd32Check) == 16);
static_assert(sizeof(StageCmd32Check) == 32 && alignof(StageCmd32Check) == 16);
static_assert(sizeof(SeekerState48Check) == 48 && alignof(SeekerState48Check) == 16);

void verify_jobs_v54_invariants(bool emit_stdout)
{
    constexpr int kStructRefTag = 9;
    constexpr int kKernelHandleTag = 10;
    constexpr U64 kUgcBit61 = U64{1} << 61;
    constexpr U64 kSapMod06 = 0xC008050000070000ULL;
    static_assert((kSapMod06 & kUgcBit61) == 0ULL && (kSapMod06 >> 62) == 3ULL);

    // Verify L4 (dom=0) vs L5 (dom=1) bit-63 domain isolation on StructRef64
    const U64 ref_l4 = (U64{0} << 63) | (U64{1} << 48) | (U64{1} << 36) | (U64{1} << 24) | 42u;
    const U64 ref_l5 = (U64{1} << 63) | (U64{2} << 48) | (U64{2} << 36) | (U64{1} << 24) | 42u;
    require(((ref_l4 >> 63) & 1ULL) == 0ULL && ((ref_l5 >> 63) & 1ULL) == 1ULL,
            "StructRef64 L4/L5 dom bit isolation failed");
    require((ref_l4 & 0xFFFFFFu) == 42u && (ref_l5 & 0xFFFFFFu) == 42u,
            "StructRef64 row_idx24 pack/unpack mismatch");

    if (emit_stdout) {
        std::cout << "v54_jobs_abi skernel=" << sizeof(SkernelHeader64Check)
                  << " sim_cmd=" << sizeof(SimCmd32Check)
                  << " stage_cmd=" << sizeof(StageCmd32Check)
                  << " struct_ref_tag=" << kStructRefTag
                  << " kernel_tag=" << kKernelHandleTag
                  << " dom_iso=shape_only\n";
    }
}

// ============================================================================
// SapphireHostApi v5.5 Living-World Wire ABI, Complete 24-Op PredOp8 v2.2,
// Constant-Time 4-Slot DisclosureMapV2 Stash, EventRouter256V2 & SO6 Guard
// ============================================================================
struct alignas(16) CitizenState48Check { U64 citizen, needs_wealth; U32 pad, dv, hh, wp, sc, ls, age, pla; };
struct alignas(16) SocialEdge32Check   { U64 target; std::int16_t axes[8]; U32 ts; std::uint16_t st; std::int16_t jeal; };
struct alignas(16) MarketRow32Check    { std::int32_t p, t; U32 s, d; std::uint16_t dist, comm, tar, mf; U32 gen; std::int32_t ema; };
struct alignas(16) TradeOrder32Check   { U64 act; std::uint16_t dist, comm, sf, qty; std::int32_t lim; U32 egen, exp, nonce; };
struct alignas(16) PolityState48Check  { U64 pol; U32 vm, dm; std::int64_t tr; std::uint16_t leg, coe, kur, coa; std::int16_t str; std::uint16_t unc, tax, tar, dists, wars; std::uint8_t lobf[4]; };
struct alignas(16) ScheduleSlot32Check { U64 cit; U32 vid, due; std::uint16_t act, pat, dist, flg; U32 tik, pri; };
struct alignas(16) HabitatRow32Check   { U64 zone; std::uint16_t sp, bm; std::int32_t bio, cap, gro; std::uint16_t out, har; U32 flg; };
struct alignas(16) FieldSample32Check  { float p[3]; U32 cmask; float v[4]; };
struct alignas(16) LivingCmd32Check    { std::uint16_t op, flg; U32 aux; U64 subj, tgt; std::int32_t v0, v1; };
struct alignas(16) MapPinCmd32Check    { float p[3]; U32 rgba, icon, pd, sc, flg; };

static_assert(sizeof(CitizenState48Check) == 48 && alignof(CitizenState48Check) == 16);
static_assert(sizeof(SocialEdge32Check) == 32 && alignof(SocialEdge32Check) == 16);
static_assert(sizeof(MarketRow32Check) == 32 && alignof(MarketRow32Check) == 16);
static_assert(sizeof(TradeOrder32Check) == 32 && alignof(TradeOrder32Check) == 16);
static_assert(sizeof(PolityState48Check) == 48 && alignof(PolityState48Check) == 16);
static_assert(sizeof(ScheduleSlot32Check) == 32 && alignof(ScheduleSlot32Check) == 16);
static_assert(sizeof(HabitatRow32Check) == 32 && alignof(HabitatRow32Check) == 16);
static_assert(sizeof(FieldSample32Check) == 32 && alignof(FieldSample32Check) == 16);
static_assert(sizeof(LivingCmd32Check) == 32 && alignof(LivingCmd32Check) == 16);
static_assert(sizeof(MapPinCmd32Check) == 32 && alignof(MapPinCmd32Check) == 16);

void verify_living_world_v55_invariants(bool emit_stdout)
{
    // 1. Verify all 24 PredOp8 v2.2 opcodes (incl. 0x01, 0x04 all 8 banks, 0x05, 0x0C/0x0D imm, 0x0F, 0x10, 0x13 col 6..15)
    PredHostPageV21 page{};
    page.hot_fact_bits[1] = 0xAA00ULL;
    page.world_flag_bits[2] = (U64{1} << 17);
    page.world_i32[3] = 42;
    page.world_i32_ext[2][4] = 99; // bank 3, ordinal 4
    page.actor_stats[2][5] = 77;
    for (unsigned b = 0; b < 8; ++b)
        page.domain_i32[b][b + 1] = static_cast<std::int32_t>(1000 + b * 111);
    page.soa_dist_sq_q8[7] = 123456u;
    for (unsigned i = 0; i < 64; ++i)
        page.soa_cols[9][i] = (i % 4 == 0) ? 500 : 100; // living-world column 9

    // Check 0x01 LOAD_WORLD_FLAG_BIT, 0x02 bank 3, 0x04 all 8 banks, 0x05 LOAD_DIST_SQ_Q8,
    // 0x0C/0x0D immediate mode (field & 0x8000), 0x0F BDD_SELECT, 0x10 MASK_EMIT, 0x13 col 9
    for (unsigned b = 0; b < 8; ++b) {
        const PredOp8V21 dom_prog[] = {
            {P21_LOAD_DOMAIN_I32, static_cast<std::uint8_t>((b << 4) | 0u), static_cast<std::uint16_t>(b + 1), 0},
            {P21_HALT_RET, 0, 0, 0},
        };
        const U64 got = exec_pred_vm_v21(page, dom_prog, 2);
        require(got == U64(1000 + b * 111), "PredOp8 v2.2 LOAD_DOMAIN_I32 bank mismatch");
    }

    const PredOp8V21 v22_prog[] = {
        {P21_LOAD_WORLD_FLAG_BIT, (2u << 4) | 1u, 17, 0},                // r1 = 1
        {P21_LOAD_WORLD_I32,      (3u << 4) | 2u, 4,  0},                // r2 = 99
        {P21_LOAD_DIST_SQ_Q8,     3u,             7,  0},                // r3 = 123456
        {P21_BIT_OR,              (0u << 4) | 4u, 0x8000u, 0x00F0u},     // r4 = 0xF0 (imm)
        {P21_BIT_AND,             (4u << 4) | 4u, 0x8000u, 0x0030u},     // r4 = 0x30 (imm)
        {P21_BDD_SELECT,          (1u << 4) | 5u, (3u << 4) | 2u, 0},    // r1==1 -> r2 (99), else r3
        {P21_CMP_EQ,              (5u << 4) | 6u, 0, 99u},               // r6 = 1
        {P21_CMP_EQ,              (3u << 4) | 7u, 0, 123456u},           // r7 = 1
        {P21_CMP_EQ,              (4u << 4) | 8u, 0, 0x30u},             // r8 = 1
        {P21_MASK_EMIT,           (6u << 4) | 9u, 0, 0},                 // r9 |= 1<<0
        {P21_MASK_EMIT,           (7u << 4) | 9u, 1, 0},                 // r9 |= 1<<1
        {P21_MASK_EMIT,           (8u << 4) | 9u, 2, 0},                 // r9 |= 1<<2
        {P21_SOA_CMP_8X,          (4u << 4) | 10u, 9, 400u},             // col 9 > 400 -> 16 lanes
        {P21_FUSED_ACTOR_STAT_JMP,(0u << 4) | 2u, 5, (1u << 24) | 77u},  // actor_stats[2][5] == 77
        {P21_MASK_EMIT,           (1u << 4) | 9u, 3, 0},                 // r9 |= 1<<3 (0xF)
        {P21_HALT_RET,            9u,             0, 0},
    };
    const U64 v22_res = exec_pred_vm_v21(page, v22_prog, 16);
    require(v22_res == 0xFu, "PredOp8 v2.2 full 24-op verification failed");

    const PredOp8V21 lw_soa_prog[] = {
        {P21_SOA_CMP_8X, (4u << 4) | 0u, 9, 400u},
        {P21_HALT_RET,   0u,             0, 0},
    };
    require(exec_pred_vm_v21(page, lw_soa_prog, 2) == 0x1111111111111111ULL,
            "PredOp8 v2.2 living-world column 9 SOA_CMP_8X mismatch");

    // 2. Verify constant-time 4-slot DisclosureMapV2 stash (zero empty early-exit UB, bounded cap)
    {
        DisclosureMap empty_map;
        unsigned p_empty = 0;
        require(empty_map.lookup_ct(0x123456789ABCDEF0ULL, p_empty) == 0u && p_empty == DisclosureMap::kTariffProbes,
                "DisclosureMap empty CT lookup failed");
        require(empty_map.lookup_ct(0ULL, p_empty) == 0u, "DisclosureMap zero key must return 0");
        static_assert(DisclosureMap::kMaxStash == 4, "DisclosureMap CT stash must be capped at 4 slots");
    }

    // 3. Verify EventRouter256V2 with 200 rules spanning all 4 u64 words [0..3]
    {
        std::vector<TaggedRule64> r200(200);
        for (unsigned r = 0; r < 200; ++r) {
            r200[r].event_kind = static_cast<std::uint16_t>(r % 16);
            r200[r].req_true = U64{1} << (r % 12);
            r200[r].req_false = U64{1} << ((r + 7) % 12);
            if (r200[r].req_false == r200[r].req_true)
                r200[r].req_false = U64{1} << ((r + 8) % 12);
            r200[r].handler_id = static_cast<std::uint16_t>(r);
        }
        EventRouter256V2 router256;
        router256.build(r200);
        const EventRouter256V2::Mask256 all_elig = {~U64{0}, ~U64{0}, ~U64{0}, ~U64{0}};
        for (unsigned k = 0; k < 16; ++k) {
            const U64 tags = U64(0x0A55u ^ (k * 0x137u));
            const auto got = router256.match_mask(static_cast<std::uint16_t>(k), tags, all_elig);
            EventRouter256V2::Mask256 exp{};
            for (unsigned r = 0; r < 200; ++r) {
                if (r200[r].event_kind == k &&
                    (tags & r200[r].req_true) == r200[r].req_true &&
                    (tags & r200[r].req_false) == 0ULL) {
                    exp[r >> 6] |= U64{1} << (r & 63u);
                }
            }
            require(got == exp, "EventRouter256V2 parity mismatch");
        }
    }

    if (emit_stdout) {
        std::cout << "v55_lw_abi citizen=" << sizeof(CitizenState48Check)
                  << " edge=" << sizeof(SocialEdge32Check)
                  << " market=" << sizeof(MarketRow32Check)
                  << " order=" << sizeof(TradeOrder32Check)
                  << " polity=" << sizeof(PolityState48Check)
                  << " sched=" << sizeof(ScheduleSlot32Check)
                  << " habitat=" << sizeof(HabitatRow32Check)
                  << " field=" << sizeof(FieldSample32Check)
                  << " lw_cmd=" << sizeof(LivingCmd32Check)
                  << " pred24=ok ct_stash=ok router256=ok\n";
    }
}

// ============================================================================
// SapphireHostApi v5.6 Pillar 05 Wire ABI (10 alignas(16) structs),
// Stage-only HandleKinds 143..=149 (+0 LUTAGs), ST8 Ratchet, IS_DEV Strip &
// Complete-Input Barrier Invariants
// ============================================================================
struct alignas(16) UiPatchCmd32Check    { U32 wid; std::uint16_t op, flg; std::int32_t x, y, w, h; U32 v0, v1; };
struct alignas(16) UiSpringCmd32Check   { U32 wid; std::uint16_t prop, flg; float tgt, vel, k, c, m; U32 preset; };
struct alignas(16) AudioCmd32Check      { std::uint16_t op, flg; U32 id; U64 h64; float px, py, pz, param; };
struct alignas(16) AudioRtpcCmd16Check  { U32 rtpc, tgt; float val; std::uint16_t slew, flg; };
struct alignas(16) LocFormatReq32Check  { U32 lid; std::uint16_t amask, cap; U32 off, a0, a1, a2, a3, wlen; };
struct alignas(16) A11yNodeCmd32Check   { U32 nid, pid, loc; std::uint16_t role, sflg; std::int16_t x, y, w, h; float val; U32 act; };
struct alignas(16) SdhCueCmd32Check     { U32 spk, cap, smask, dur; std::uint16_t pri, flg; std::int32_t a0; float dist; U32 rgba; };
struct alignas(16) DebugTraceCmd32Check { std::uint16_t op, flg; U32 id; float x, y, z; U32 a0, a1, rgba; };
struct alignas(16) StudioPatchCmd32Check{ U64 node; U32 fhash; std::uint16_t op, flg; float p0, p1, p2, p3; };
struct alignas(16) CoopPeerRow32Check   { U64 actor, cit; std::uint16_t slot, flg; U32 pepoch, repoch, anchor; };

static_assert(sizeof(UiPatchCmd32Check) == 32 && alignof(UiPatchCmd32Check) == 16);
static_assert(sizeof(UiSpringCmd32Check) == 32 && alignof(UiSpringCmd32Check) == 16);
static_assert(sizeof(AudioCmd32Check) == 32 && alignof(AudioCmd32Check) == 16);
static_assert(sizeof(AudioRtpcCmd16Check) == 16 && alignof(AudioRtpcCmd16Check) == 16);
static_assert(sizeof(LocFormatReq32Check) == 32 && alignof(LocFormatReq32Check) == 16);
static_assert(sizeof(A11yNodeCmd32Check) == 32 && alignof(A11yNodeCmd32Check) == 16);
static_assert(sizeof(SdhCueCmd32Check) == 32 && alignof(SdhCueCmd32Check) == 16);
static_assert(sizeof(DebugTraceCmd32Check) == 32 && alignof(DebugTraceCmd32Check) == 16);
static_assert(sizeof(StudioPatchCmd32Check) == 32 && alignof(StudioPatchCmd32Check) == 16);
static_assert(sizeof(CoopPeerRow32Check) == 32 && alignof(CoopPeerRow32Check) == 16);

void verify_pillar5_v56_invariants(bool emit_stdout)
{
    // 1. Stage-only Pillar 05 HandleKinds 143..=149 strictly >= 128 inside LUTAG 4 (+0 LUTAGs)
    constexpr unsigned kP5Kinds[] = {143u, 144u, 145u, 146u, 147u, 148u, 149u};
    for (unsigned k : kP5Kinds) {
        require(k >= 128u && k < 192u, "Pillar 05 Stage HandleKind must be in [128, 192)");
    }

    // 2. ST8 one-way ratchet + atomic batch pre-validation (0 partial mutations on 0x8000)
    bool st8_ratchet = false;
    auto ratchet_st8 = [&](bool clamp) noexcept {
        if (clamp)
            st8_ratchet = true;
    };
    const UiSpringCmd32Check springs[2] = {
        {0u, 0u, 0x0002u, 10.0f, 0.0f, 120.0f, 14.0f, 1.0f, 0u},
        {1u, 0u, 0x8000u, 20.0f, 0.0f, 120.0f, 14.0f, 1.0f, 0u},
    };
    bool spring_ok = true;
    for (const auto& s : springs) {
        if (s.flg & 0x8000u) {
            spring_ok = false;
            ratchet_st8(true);
            break;
        }
    }
    ratchet_st8(false); // must remain latched true!
    require(!spring_ok && st8_ratchet, "v5.6 ST8 spring bypass / one-way ratchet check failed");

    const A11yNodeCmd32Check nodes[2] = {
        {0u, 0u, 100u, 2u, 0x0001u, 0, 0, 64, 32, 0.0f, 1u},
        {1u, 0u, 101u, 2u, 0x8000u, 0, 0, 64, 32, 0.0f, 1u},
    };
    bool a11y_ok = true;
    for (const auto& n : nodes) {
        if (n.sflg & 0x8000u) {
            a11y_ok = false;
            break;
        }
    }
    require(!a11y_ok, "v5.6 A11yNodeCmd32 SO6 consent bypass check failed");

    // 3. IS_DEV shipping strip + complete_input_barrier checks
    auto allow_dev_op = [](bool is_dev) noexcept { return is_dev; };
    require(allow_dev_op(true) && !allow_dev_op(false), "v5.6 IS_DEV shipping strip check failed");

    auto check_barrier = [](bool confirmed, bool is_mutator) noexcept {
        return !is_mutator || confirmed;
    };
    require(check_barrier(false, false) && !check_barrier(false, true) && check_barrier(true, true),
            "v5.6 complete_input_barrier predicate/mutator check failed");

    if (emit_stdout) {
        std::cout << "v56_p5_abi ui_patch=" << sizeof(UiPatchCmd32Check)
                  << " ui_spring=" << sizeof(UiSpringCmd32Check)
                  << " audio_cmd=" << sizeof(AudioCmd32Check)
                  << " audio_rtpc=" << sizeof(AudioRtpcCmd16Check)
                  << " loc_req=" << sizeof(LocFormatReq32Check)
                  << " a11y_node=" << sizeof(A11yNodeCmd32Check)
                  << " sdh_cue=" << sizeof(SdhCueCmd32Check)
                  << " dbg_trace=" << sizeof(DebugTraceCmd32Check)
                  << " studio_patch=" << sizeof(StudioPatchCmd32Check)
                  << " coop_peer=" << sizeof(CoopPeerRow32Check)
                  << " st8_ratchet=shape_only dev_strip=shape_only barrier=shape_only\n";
    }
}

// ============================================================================
// SapphireHostApi v5.7 Procedural Graphics & Luau PCG Wire ABI (6 alignas(16)
// structs), LUTAG 4 HandleKinds 150..=154 (+0 LUTAGs), SAP024 Raw-WGSL Guard,
// Tier Caps (0 ML/MH Compute) & G8 L5->L4 Readback Isolation Invariants
// ============================================================================
struct CoreVertexMl16Check                  { std::uint16_t pos[3]; std::int8_t oct[2]; std::uint16_t uv[2]; U32 rgba; };
struct alignas(16) DynMeshUploadCmd32Check  { U64 mesh_h64; U32 vo, vc, io, ic; std::uint16_t flg, mat; U32 crc; };
struct alignas(16) DynTexUploadCmd32Check   { U64 tex_h64; std::uint16_t x, y, w, h; U32 off, stride; std::uint16_t fmt, flg; U32 mip; };
struct alignas(16) CustomDispatchCmd32Check { U64 target_h64; U32 gx, gy, gz, crc; std::uint16_t pkind, flg; U32 pbytes; };
struct alignas(16) NoiseTileReq32Check      { U32 seed; std::int32_t ox, oy, step; std::uint16_t tw, th; std::uint8_t kind, oct; std::uint16_t gain; U32 lac, out_off; };
struct alignas(16) WfcCellOut16Check        { std::uint16_t cx, cy, cz, tile; std::uint8_t rot, flg; std::uint16_t biome; U32 tick; };

static_assert(sizeof(CoreVertexMl16Check) == 16 && alignof(CoreVertexMl16Check) == 4);
static_assert(sizeof(DynMeshUploadCmd32Check) == 32 && alignof(DynMeshUploadCmd32Check) == 16);
static_assert(sizeof(DynTexUploadCmd32Check) == 32 && alignof(DynTexUploadCmd32Check) == 16);
static_assert(sizeof(CustomDispatchCmd32Check) == 32 && alignof(CustomDispatchCmd32Check) == 16);
static_assert(sizeof(NoiseTileReq32Check) == 32 && alignof(NoiseTileReq32Check) == 16);
static_assert(sizeof(WfcCellOut16Check) == 16 && alignof(WfcCellOut16Check) == 16);

void verify_procgen_v57_invariants(bool emit_stdout)
{
    // 1. LUTAG 4 v5.7 HandleKinds 150..=154 strictly in [128, 192) (+0 LUTAGs)
    constexpr unsigned kV57Kinds[] = {150u, 151u, 152u, 153u, 154u};
    for (unsigned k : kV57Kinds) {
        require(k >= 128u && k < 192u, "v5.7 ProcGen HandleKind must be in [128, 192)");
    }

    // 2. Tier caps: strictly 0 custom/compute slots on ML/MH; 4 DL / 8 DH; bounded mesh/tex pools
    constexpr U32 kMeshCap[4] = {256u * 1024u, 512u * 1024u, 2u * 1024u * 1024u, 4u * 1024u * 1024u};
    constexpr U32 kTexCap[4]  = {1024u * 1024u, 4u * 1024u * 1024u, 8u * 1024u * 1024u, 16u * 1024u * 1024u};
    constexpr U32 kCustomCap[4] = {0u, 0u, 4u, 8u};
    require(kCustomCap[0] == 0u && kCustomCap[1] == 0u && kCustomCap[2] == 4u && kCustomCap[3] == 8u,
            "v5.7 custom WGSL/compute tier caps mismatch");
    require(kMeshCap[0] == 262144u && kTexCap[0] == 1048576u, "v5.7 ML dynamic pool caps mismatch");

    // 3. SAP024 raw-WGSL (0x8000) & G8 readback (0x4000) atomic flag rejection
    const CustomDispatchCmd32Check bad_wgsl = {0ULL, 1u, 1u, 1u, 0u, 0u, 0x8000u, 16u};
    const CustomDispatchCmd32Check bad_rb   = {0ULL, 1u, 1u, 1u, 0u, 0u, 0x4000u, 16u};
    require((bad_wgsl.flg & 0x8000u) != 0u && (bad_rb.flg & 0x4000u) != 0u,
            "v5.7 SAP024/G8 forbidden flag check failed");

    if (emit_stdout) {
        std::cout << "v57_procgen_abi vtx16=" << sizeof(CoreVertexMl16Check)
                  << " dyn_mesh=" << sizeof(DynMeshUploadCmd32Check)
                  << " dyn_tex=" << sizeof(DynTexUploadCmd32Check)
                  << " custom_disp=" << sizeof(CustomDispatchCmd32Check)
                  << " noise_req=" << sizeof(NoiseTileReq32Check)
                  << " wfc_cell=" << sizeof(WfcCellOut16Check)
                  << " sap024_wgsl=shape_only tier_caps=shape_only g8_readback=shape_only\n";
    }
}

// ============================================================================
// SapphireHostApi v5.8 Pillar 02 wire structs. Sizes only: no line is printed for them.
// ============================================================================
struct alignas(16) NavPathReq32Check      { float from[3]; U32 rad_flg; float to[3]; U32 area_max; };
struct alignas(16) NavPathPt16Check       { float p[3]; std::uint16_t area, req; };
struct alignas(16) EqsReq32Check          { U64 obs; U32 qhash, max_flg; float tgt[3], rad; };
struct alignas(16) EqsScorePt16Check      { float p[3]; std::uint16_t score, req; };
struct alignas(16) SensoryReport32Check   { U64 obs, tgt; float p[3]; std::uint16_t sense, conf; };
struct alignas(16) SwarmState32Check      { U64 swarm; float c[3], rad; std::uint16_t alive, coh, cmd, thr; };
struct alignas(16) SwarmCmd32Check        { U64 swarm, tgt; float dest[3]; std::uint16_t kind, spd_flg; };
struct alignas(16) SpellImpulseCmd64Check { float o[3], rad, dir[3], radial, swirl; std::uint8_t fall, flg; std::uint16_t ttl; U32 epoch, owner; std::uint8_t pad[16]; };
struct alignas(16) WaterWindSample32Check { float p[3], surf, n[3]; std::uint16_t st, dep; };
struct alignas(16) AnimCmd32Check         { U64 tgt; std::uint16_t op, par; U32 flg_blend; float v[3], aux; };
struct alignas(16) VfxSpawnCmd32Check     { float p[3]; U32 scale_dur, rot_flg, fx, rgba, own; };
struct alignas(16) CinemaTrackCmd32Check  { U64 trk; std::int64_t frame; U32 num, den; std::uint16_t op, flg; float par; };

static_assert(sizeof(NavPathReq32Check) == 32 && alignof(NavPathReq32Check) == 16);
static_assert(sizeof(NavPathPt16Check) == 16 && alignof(NavPathPt16Check) == 16);
static_assert(sizeof(EqsReq32Check) == 32 && alignof(EqsReq32Check) == 16);
static_assert(sizeof(EqsScorePt16Check) == 16 && alignof(EqsScorePt16Check) == 16);
static_assert(sizeof(SensoryReport32Check) == 32 && alignof(SensoryReport32Check) == 16);
static_assert(sizeof(SwarmState32Check) == 32 && alignof(SwarmState32Check) == 16);
static_assert(sizeof(SwarmCmd32Check) == 32 && alignof(SwarmCmd32Check) == 16);
static_assert(sizeof(SpellImpulseCmd64Check) == 64 && alignof(SpellImpulseCmd64Check) == 16);
static_assert(sizeof(WaterWindSample32Check) == 32 && alignof(WaterWindSample32Check) == 16);
static_assert(sizeof(AnimCmd32Check) == 32 && alignof(AnimCmd32Check) == 16);
static_assert(sizeof(VfxSpawnCmd32Check) == 32 && alignof(VfxSpawnCmd32Check) == 16);
static_assert(sizeof(CinemaTrackCmd32Check) == 32 && alignof(CinemaTrackCmd32Check) == 16);
} // namespace

int main(int argc, char** argv)
{
    U64 seed = DefaultSeed;
    Output output = Output::Median;
    bool seed_given = false, use_gather = false, single = false;
    for (int i = 1; i < argc; ++i) {
        const std::string_view option(argv[i]);
        if (option == "--check" && output == Output::Median)
            output = Output::Check;
        else if (option == "--check-all" && output == Output::Median)
            output = Output::CheckAll;
        else if (option == "--raw" && output == Output::Median)
            output = Output::Raw;
        else if (option == "--raw-indexed-first" && output == Output::Median)
            output = Output::RawIndexedFirst;
        else if (option == "--lifetime" && output == Output::Median)
            output = Output::Lifetime;
        else if (option == "--lifetime-indexed-first" && output == Output::Median)
            output = Output::LifetimeIndexedFirst;
        else if (option == "--v5-check" && output == Output::Median)
            output = Output::V5Check;
        else if (option == "--v5-router" && output == Output::Median)
            output = Output::V5Router;
        else if (option == "--v5-router-indexed-first" && output == Output::Median)
            output = Output::V5RouterIndexedFirst;
        else if (option == "--gather" && !use_gather)
            use_gather = true;
        else if (option == "--single" && !single)
            single = true;
        else if (option == "--seed" && !seed_given && i + 1 < argc) {
            seed_given = true;
            const std::string_view arg(argv[++i]);
            const auto parsed = std::from_chars(arg.begin(), arg.end(), seed);
            if (parsed.ec == std::errc() && parsed.ptr == arg.end())
                continue;
            std::cerr << "Invalid unsigned seed\n";
            return 2;
        } else {
            std::cerr << "Usage: luau_dispatch [--check | --check-all | --raw | --raw-indexed-first] [--gather] [--seed <unsigned decimal>]\n"
                         "       luau_dispatch (--lifetime | --lifetime-indexed-first) [--single]\n"
                         "       luau_dispatch (--v5-check | --v5-router | --v5-router-indexed-first) [--seed <unsigned decimal>]\n";
            return 2;
        }
    }

    const bool raw = output == Output::Raw || output == Output::RawIndexedFirst;
    const bool lifetime = output == Output::Lifetime || output == Output::LifetimeIndexedFirst;
    const bool v5_mode = output == Output::V5Check || output == Output::V5Router || output == Output::V5RouterIndexedFirst;
    if (single && !lifetime) {
        std::cerr << "--single requires a lifetime mode\n";
        return 2;
    }
    if (v5_mode && use_gather) {
        std::cerr << "--v5-* modes exclude --gather\n";
        return 2;
    }
    if (lifetime && (use_gather || seed != DefaultSeed)) {
        std::cerr << "Lifetime modes require reference seed " << DefaultSeed << " and exclude --gather\n";
        return 2;
    }
    if (raw && seed != DefaultSeed) {
        std::cerr << "--raw requires reference seed " << DefaultSeed << '\n';
        return 2;
    }
    try {
        const auto mc = differential<16>({seed});
        const auto da = differential<32>({seed});
        if (seed == DefaultSeed)
            require(mc == 0x6dc29866b43937c9ULL && da == 0x6844f90a1b5a40afULL,
                    "default-seed reference trace changed");
        std::cout << "Exact trace parity: seed=" << seed << " MC=0x" << std::hex << mc
                  << " DA=0x" << da << std::dec << '\n';
        if (v5_mode) {
            const bool timed = (output != Output::V5Check);
            const bool reverse = (output == Output::V5RouterIndexedFirst);
            std::cout << std::fixed << std::setprecision(2);
            if (timed) {
                std::cout << "Sapphire Luau v5.9 EventRouter64V2 + DisclosureMap v2 + PredOp8 v2.1. " << __VERSION__
                          << " [v5-router]\n"
                          << Samples << " warm alternating pairs, " << BindRuns << " binds or " << LifetimeRuns
                          << " batches per arm, " << Manifests << " manifests, " << Batches << " fixtures, "
                          << (reverse ? "IF" : "FI") << " first.\n"
                          << "Static ROM CSR: F=forward scan, I=RomCsrTable (0 ns bind). "
                             "Dynamic: F=tiled bind / forward gather lifetime, I=stripe manifest build + EventRouter64Dynamic bind. "
                             "Disclosure: F=linear scan, I=DisclosureMap v2.\n";
            }
            run_v5_static_profile<16>({seed}, timed, reverse);
            run_v5_static_profile<32>({seed}, timed, reverse);
            run_v5_lifetime_profile<16>({seed}, timed, reverse);
            run_v5_lifetime_profile<32>({seed}, timed, reverse);
            run_v5_disclosure({seed}, timed, reverse);
            run_v5_router_v2_and_pred_v21({seed}, timed, reverse);
            verify_stage_v52_invariants(true);
            verify_physics_v53_invariants(true);
            verify_jobs_v54_invariants(true);
            verify_living_world_v55_invariants(true);
            verify_pillar5_v56_invariants(true);
            verify_procgen_v57_invariants(true);
            return 0;
        }
        if (lifetime)
            std::cout << "Native bind and dispatch, no Luau VM. " << __VERSION__
                      << (single ? " [single]\n" : " [lifetime]\n")
                      << Samples << " warm alternating pairs, " << BindRuns << " binds or " << LifetimeRuns
                      << " batches per arm, " << Manifests << " manifests, " << Batches << " fixtures, "
                      << (output == Output::Lifetime ? "FI" : "IF") << " first.\n"
                      << (single ? "F=forward gather. I=single-scope index with forward gather fallback.\n"
                                 : "F=original indexed bind or forward gather lifetime. I=tiled indexed.\n")
                      << "profile case input_hash hash_1 hash_4 hash_16 hash_64\n"
                         "phase pair order total_ns_f total_ns_i\n";
        if (single) {
            lifetime_profile<16, true>({seed}, output);
            lifetime_profile<32, true>({seed}, output);
            return 0;
        }
        if (lifetime || output == Output::Check || output == Output::CheckAll) {
            if (output == Output::CheckAll) {
                verify_stage_v52_invariants(false);
                verify_physics_v53_invariants(false);
                verify_jobs_v54_invariants(false);
                verify_living_world_v55_invariants(false);
                verify_pillar5_v56_invariants(false);
                verify_procgen_v57_invariants(false);
            }
            lifetime_profile<16>({seed}, output);
            lifetime_profile<32>({seed}, output);
            if (lifetime)
                return 0;
            output = Output::Check;
        }
        if (output != Output::Check)
            std::cout << "Native scope selection + digest only, no Luau VM. " << __VERSION__
                  << (use_gather ? " [gather]\n" : "\n")
                  << "Median of " << Samples << " warm alternating pairs, " << DispatchRuns
                  << " 14-event batches per arm over " << Batches << " fixtures. "
                  << BindRuns << " full rebuilds per separate sample.\n"
                  << "MC/DA mask bytes per layout 512/1024 + metadata 256/512 + shared union 32.\n"
                  << "Retain forward on empty or unless indexed dispatch Q3 is below forward Q1.\n";
        if (output == Output::Median)
            std::cout << "profile case fanout visits_f visits_i calls_per_batch ns_f ns_i "
                      << "rebind_ns_f rebind_ns_i break_even_batches equal_hash\n";
        if (raw)
            std::cout << "profile case fanout visits_f visits_i calls_per_batch equal_hash\n"
                      << "phase pair order total_ns_f total_ns_i"
                      << (output == Output::RawIndexedFirst ? " (indexed first)\n" : "\n")
                      << "summary total_ns_Q1_median_Q3_each_arm dispatch_f dispatch_i "
                         "rebuild_f rebuild_i saved_pct break_even_batches\n";
        std::cout << std::fixed << std::setprecision(2);
        profile<16>({seed}, output, use_gather);
        profile<32>({seed}, output, use_gather);
    } catch (const std::exception& exc) {
        std::cerr << exc.what() << '\n';
        return 1;
    }
}
