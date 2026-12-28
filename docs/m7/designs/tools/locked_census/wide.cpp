// Standalone LC5 experiment. Reuse the original fixtures, arithmetic and
// noinline controls in one translation unit. Do not change the frozen report.
#define M7_WIDE_TRIAL
#include "bloom.cpp"

// One entry, two independent four-row operations. The memcpy-based vector
// loads and stores in the shared bodies require no packet alignment.
template<> JOB void colPrep<8>(const Bank& in, const Columns& src, Bank& out, Columns& dst, int k) {
    prepRows<4>(in, src, out, dst, k);
    prepRows<4>(in, src, out, dst, k+4);
}
template<> JOB void colFold<8>(const Bank& in, Bank& out, Columns& dst, int k) {
    foldRows<4>(in, out, dst, k);
    foldRows<4>(in, out, dst, k+4);
}

struct Shape {
    int rows;
    decltype(&colPrep<1>) prepare;
    decltype(&colFold<1>) fold;
};
constexpr Shape shapes[] = {
    {1, colPrep<1>, colFold<1>}, {2, colPrep<2>, colFold<2>}, {3, colPrep<3>, colFold<3>},
    {4, colPrep<4>, colFold<4>}, {8, colPrep<8>, colFold<8>}
};

static const Shape* findShape(int k, int n) {
    for (const auto& packet : shapes)
        if (packet.rows == n && k >= 0 && k <= count-n) return &packet;
    return nullptr;
}

// Check both the physical writes and the logical save view before any
// subsequent packet gets a chance to overwrite a damaged boundary.
static void isolated(const Trial& x, int k, const Shape& packet) {
    const int end = k + packet.rows;
    const Bank empty = poisoned(x.start);
    Bank out = empty;
    Columns dst, expected;
    std::memset(&dst, 0xff, sizeof(dst));
    expected = dst;
    packet.prepare(x.start, x.opening, out, dst, k);
    for (int i = k; i < end; ++i) {
        const auto& r = x.staged.detail[i];
        expected.identity[i] = (uint32_t(r.realm) << 16) | (uint32_t(r.key) << 8) | uint32_t(r.flags);
        expected.season[i] = r.season;
        expected.due[i] = r.due;
        expected.fy[2][i] = expected.fy[3][i] = 0;
    }
    check(!std::memcmp(&dst, &expected, sizeof(dst)));
    checkBank(out, withCeilings(empty, x.staged, k, end));
    Bank decoded = out;
    stageArchive(x.start, dst, decoded, k, end);
    checkBank(decoded, withRows(empty, x.staged, k, end));
    const Bank before = out;
    packet.fold(x.start, out, dst, k);
    check(!std::memcmp(out.crates, before.crates, sizeof(out.crates)));
    check(!std::memcmp(out.detail, before.detail, sizeof(out.detail)));
    archive(dst, out);
    checkBank(out, withRows(empty, x.result, k, end));
}

// Bit i denotes a break immediately after habitat i. Enumerate the complete
// nine-bit space independently of the original recursive partition generator.
static std::vector<Partition> cuts() {
    std::vector<Partition> list;
    for (int mask = 0; mask < (1 << (count-1)); ++mask) {
        Partition p;
        int k = 0;
        for (int end = 1; end <= count; ++end) {
            if (end != count && !(mask & (1 << (end-1)))) continue;
            if (!findShape(k, end-k)) break;
            p.width[p.n++] = end-k;
            k = end;
        }
        if (k == count) list.push_back(p);
    }
    return list;
}

static void boundaries(const Trial& x) {
    int tested = 0;
    for (int k = -1; k <= count; ++k) for (int n = -1; n <= count+1; ++n) {
        const auto* packet = findShape(k, n);
        const bool legal = (n == 8 || (n >= 1 && n <= 4)) && k >= 0 && k+n <= count;
        check(bool(packet) == legal);
        if (packet) {
            isolated(x, k, *packet);
            ++tested;
        }
    }
    check(tested == 37);
    const auto list = cuts();
    check(list.size() == 406);
    const Bank empty = poisoned(x.start);
    for (const auto& a : list) {
        Bank prepared = empty;
        Columns columns;
        std::memset(&columns, 0xa5, sizeof(columns));
        int k = 0;
        for (int i = 0; i < a.n; ++i) {
            findShape(k, a.width[i])->prepare(x.start, x.opening, prepared, columns, k);
            k += a.width[i];
        }
        checkBank(prepared, withCeilings(empty, x.staged));
        Bank staged = prepared;
        stageArchive(x.start, columns, staged, 0, count);
        checkBank(staged, x.staged);
        for (const auto& b : list) {
            Bank out = prepared;
            Columns dst = columns;
            k = 0;
            for (int i = 0; i < b.n; ++i) {
                findShape(k, b.width[i])->fold(x.start, out, dst, k);
                k += b.width[i];
            }
            archive(dst, out);
            checkBank(out, x.result);
        }
    }
    std::printf("%d packet boundaries, %zu staged exports, %zu x %zu independent cuts passed\n",
                tested, list.size(), list.size(), list.size());
}

// Time the exact same non-inlined entries checked above. The caller has
// already admitted each cut and paid for its input lease.
template<Op phase, int N, int... Rest>
static inline __attribute__((always_inline)) void sequence(Trial& x, int k) {
    job<phase, N>(x, k);
    if constexpr (sizeof...(Rest)) sequence<phase, Rest...>(x, k+N);
}

template<int... Widths> static void dump(Trial& x) {
    static_assert((Widths + ...) == count);
    const Bank expected = x.result;
    x.result = poisoned(x.start);
    std::memset(&x.closing, 0xff, sizeof(x.closing));
    sequence<columnPrep, Widths...>(x, 0);
    Bank staged = x.result;
    stageArchive(x.start, x.closing, staged, 0, count);
    checkBank(staged, x.staged);
    sequence<columnFold, Widths...>(x, 0);
    archive(x.closing, x.result);
    checkBank(x.result, expected);
    for (const Bank* b : {&x.start, &staged, &x.result}) {
        for (int k = 0; k < count; ++k) {
            for (auto& lane : b->total) check(std::fwrite(&lane[first+k], sizeof(i32), 1, stdout) == 1);
            check(std::fwrite(&b->detail[k], sizeof(Detail), 1, stdout) == 1);
            check(std::fwrite(&b->crates[k], 1, 1, stdout) == 1);
        }
    }
}

template<Op phase, int... Widths> static double timeCut(Trial& x, int k) {
    auto execute = [&] {
        sequence<phase, Widths...>(x, k);
        asm volatile("" ::: "memory");
    };
    for (int i = 0; i < 256; ++i) execute();
    auto start = std::chrono::steady_clock::now();
    for (int i = 0; i < iterations; ++i) execute();
    auto end = std::chrono::steady_clock::now();
    return std::chrono::duration<double, std::nano>(end-start).count() / iterations;
}

struct Sample {
    const char* cut;
    int offset, entries;
    Op phase;
    double (*measure)(Trial&, int);
    std::array<double, repeats> ns{};
};

template<int... Widths> static void add(std::vector<Sample>& cases, const char* cut) {
    for (int k = 0; k + (Widths + ...) <= count; ++k) {
        cases.push_back({cut, k, sizeof...(Widths), columnPrep, timeCut<columnPrep, Widths...>});
        cases.push_back({cut, k, sizeof...(Widths), columnFold, timeCut<columnFold, Widths...>});
    }
}

static void benchmark(Trial& x, std::mt19937& rng) {
    std::vector<Sample> cases;
    add<1>(cases, "1"); add<2>(cases, "2"); add<3>(cases, "3"); add<4>(cases, "4");
    add<4,4>(cases, "4/4"); add<8>(cases, "8");
    add<4,4,2>(cases, "4/4/2"); add<8,2>(cases, "8/2"); add<2,8>(cases, "2/8");
    add<1,8,1>(cases, "1/8/1"); add<1,1,8>(cases, "1/1/8"); add<8,1,1>(cases, "8/1/1");
    // Preparation writes identical metadata each time. Fold consumes that
    // metadata and the pinned opening, never the prior fold's mass output.
    pass<columnPrep, 4>(x);
    std::vector<Sample*> order;
    for (auto& c : cases) order.push_back(&c);
    for (int round = 0; round < repeats; ++round) {
        std::shuffle(order.begin(), order.end(), rng);
        for (auto* c : order) c->ns[round] = c->measure(x, c->offset);
    }
    std::printf("%d shuffled rounds x %d iterations, ns per complete cut\n", repeats, iterations);
    std::puts("cut     offset phase   entries  median     p95      max");
    for (auto& c : cases) {
        auto& t = c.ns;
        std::sort(t.begin(), t.end());
        std::printf("%-7s %3d    %-7s %4d %9.3f %7.3f %8.3f\n", c.cut, c.offset,
                    c.phase == columnPrep ? "prepare" : "fold", c.entries,
                    t[repeats/2], t[(95*repeats-1)/100], t.back());
    }
}

int main(int argc, char** argv) {
    std::mt19937 rng(4405);
    Trial x;
    seed(x, rng, 0);
    verify(x, 0);
    if (argc == 2 && !std::strcmp(argv[1], "--dump")) {
        dump<4,4,2>(x);
        dump<8,2>(x);
        dump<1,8,1>(x);
        dump<2,8>(x);
        return 0;
    }
    check(argc == 1 || (argc == 2 && !std::strcmp(argv[1], "--check")));
    independent(x);
    checkLeases(x);
    boundaries(x);
    Trial varied;
    for (int run = 1; run <= 10000; ++run) {
        seed(varied, rng, run);
        verify(varied, run);
        for (int k = 0; k <= count-8; ++k) isolated(varied, k, *findShape(k, 8));
    }
    std::puts("10001 ten-row fixtures passed, including all three eight-row starts");
    if (argc == 1) benchmark(x, rng);
}
