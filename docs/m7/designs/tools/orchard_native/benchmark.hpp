// Optional paired host measurements. The checks never use elapsed time as a gate.
#pragma once
#include "checks.hpp"
#include <chrono>
#include <iomanip>
#include <iostream>

namespace orchard::test {
using Clock = std::chrono::steady_clock;
using Tick = bool (*)(Checkpoint&, const Case&);
using Predict = bool (*)(const Live&, const Inputs&, const Slots<Point>&, u32, u64, Projection&);
constexpr unsigned rounds = 12, batch = 8;

template<Method M, bool Reload> inline bool tick(Checkpoint& state, const Case& c) {
    if constexpr (Reload)
        return suspend<M>(state, c.in, c.opening) && resume<M>(state, c.in, c.opening, c.veto);
    return cycle<M>(state.live, c.in, c.opening, c.veto);
}

// Independently count mixed Hamilton splits in the executed folds. Exclude
// zero deltas and one-sided weights from both division counts.
struct Counts {
    unsigned folds = 0, mixed = 0;
    void add(const Case& c, unsigned slot, u8 veto) {
        Point p = c.opening[slot];
        detail::prepare(p, c.in.actions[slot], veto, true, c.in.expected.season);
        ++folds;
        const Point before = p;
        detail::scalar_fold(p, c.in.expected.season);
        for (unsigned i = 0; i < 4; ++i) {
            if (before.total[i] == p.total[i]) continue;
            // Use the pre-growth cohort weights, including for mortality.
            const Four lane = unpack(before, i);
            mixed += lane[OA] && lane[FA];
        }
    }
};

// The volatile function pointer keeps the full kernel opaque at each invocation.
// Re-arm the opening bank and wheel. Every active private cell is overwritten.
template<bool Reload = false>
inline void census_benchmark(const char* name, bool mixed, bool claims, bool crossing) {
    std::array<Case, batch> cases{};
    std::array<Checkpoint, batch> states{};
    std::array<Prefix, batch> prefix{};
    Counts counts;
    for (unsigned j = 0; j < batch; ++j) {
        auto& c = cases[j];
        c = example(91 + j, mixed, claims);
        c.in.crossing = crossing;
        Live staged{}, closed{};
        check_cycle(c, staged, closed);
        states[j].live = initial(c);
        prefix[j] = states[j].live.seasonal.wheel;
        if (crossing) for (unsigned i = 0; i < c.in.expected.count; ++i) {
            if (c.in.names[i].key < 128) {
                if (Reload) counts.add(c, i, 0);
                if (c.veto[i]) counts.add(c, i, 0);
            }
            counts.add(c, i, c.veto[i]);
        }
    }
    std::cout << "batch " << name << " bloom-folds " << counts.folds << " mixed-splits " << counts.mixed << '\n';
    constexpr Tick arms[] = {tick<Method::scalar, Reload>, tick<Method::paired, Reload>, tick<Method::single, Reload>};
    constexpr unsigned count = 16384;
    std::array<unsigned, 3> order{0, 1, 2};
    for (unsigned round = 0; round <= rounds; ++round) {
        std::array<double, 3> ns{};
        for (unsigned arm : order) {
            Tick volatile call = arms[arm];
            const auto start = Clock::now();
            for (unsigned k = 0; k < count; ++k) {
                const unsigned j = k % batch;
                const Case& c = cases[j];
                Live& state = states[j].live;
                state.stamp = c.in.expected;
                state.seasonal.wheel = prefix[j];
                require(call(states[j], c), "benchmark admission");
            }
            ns[arm] = std::chrono::duration<double, std::nano>(Clock::now() - start).count() / count;
        }
        if (round) {
            std::cout << name << ' ' << round << ' ' << ns[0] << ' ' << ns[1] << ' ' << ns[2] << '\n';
            std::next_permutation(order.begin(), order.end());
        }
    }
}
inline void survey_benchmark(u32 steps) {
    const Case c = example(0, true, false);
    const Live state = initial(c);
    Projection out{};
    check_forecast(c, steps, last_second, out);
    const unsigned evals = out.evaluations;
    const Predict arms[] = {forecast<false>, forecast<true>};
    for (unsigned round = 0; round <= rounds; ++round) {
        std::array<double, 2> ns{};
        for (unsigned n = 0; n < 2; ++n) {
            const unsigned arm = (round + n) % 2;
            Predict volatile call = arms[arm];
            // Vary repetitions to keep both arms measurable even at 65,535 crossings.
            const unsigned count = std::max(2u, 65536u / std::max(1u, arm ? evals / 10 : steps));
            const auto start = Clock::now();
            for (unsigned k = 0; k < count; ++k)
                require(call(state, c.in, c.opening, steps, last_second, out), "benchmark forecast");
            ns[arm] = std::chrono::duration<double, std::nano>(Clock::now() - start).count() / count;
        }
        if (round)
            std::cout << "forecast-" << steps << ' ' << round << ' ' << ns[0] << ' ' << ns[1]
                      << " visits " << steps * 10 << ' ' << evals << '\n';
    }
}
inline void benchmark() {
    std::cout << std::fixed << std::setprecision(3)
              << "bytes live " << sizeof(Live) << " inputs " << sizeof(Inputs)
              << " opening " << sizeof(Slots<Point>) << " veto " << sizeof(Slots<u8>)
              << " projection " << sizeof(Projection) << " checkpoint " << sizeof(Checkpoint) << '\n'
              << "ns per ten-row cycle, scalar paired single\n";
    census_benchmark("ordinary", true, false, false);
    census_benchmark("featured", false, false, true);
    census_benchmark("mixed", true, false, true);
    census_benchmark("claims", true, true, true);
    census_benchmark<true>("restore", true, true, true);
    std::cout << "ns per ten-row forecast, direct tail, visits direct tail\n";
    for (u32 steps : {1u, 16u, 256u, 65535u}) survey_benchmark(steps);
}
} // namespace orchard::test
