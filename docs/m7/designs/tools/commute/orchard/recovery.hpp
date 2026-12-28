// Read-only planning for one paid replanting after the commute sale.
#pragma once
#include "plot.hpp"
#include <optional>

namespace commute {
constexpr u32 viable = 4 * Q;
struct Interval {
    u32 lo, hi;
};

// On [4Q,8Q] the growth map increases inside each eight-raw block. For a fixed
// residue it also increases from block to block, up to clipping. Therefore only
// the first block head and last block tail can beat the endpoints.
inline Interval hull(Interval x) {
    const u32 head = (x.lo + 7u) & ~7u;
    const u32 tail = ((x.hi + 1u) & ~7u) - 1;
    const auto grow = [](u32 p) { return detail::next(p, 1); };
    Interval y{grow(x.lo), grow(x.hi)};
    if (head <= x.hi) y.lo = std::min(y.lo, grow(head));
    if (tail >= x.lo) y.hi = std::max(y.hi, grow(tail));
    return y;
}

struct Boundary {
    u32 exact, safe, nodes;
};

class Search {
    u32 steps, goal, nodes = 0;

    // Endpoint bounds are inclusive. Later hulls can fill holes, so a mixed
    // answer always branches in the original planting domain.
    template<bool Failure>
    std::optional<u32> find(Interval x) {
        ++nodes;
        Interval y = x;
        for (u32 t = 0; t < steps; ++t) y = hull(y);
        if (y.lo >= goal) {
            if constexpr (!Failure) return x.lo;
            return std::nullopt;
        }
        if (y.hi < goal) {
            if constexpr (Failure) return x.hi;
            return std::nullopt;
        }
        require(x.lo < x.hi, "non-exact singleton hull");
        const u32 mid = (x.lo + x.hi) / 2;
        const Interval left{x.lo, mid}, right{mid + 1, x.hi};
        const auto first = find<Failure>(Failure ? right : left);
        if (first) return first;
        return find<Failure>(Failure ? left : right);
    }

public:
    // Every viable producer mass reaches 8Q within six successful growth steps.
    // The control exhausts all 262145 raw starting masses to verify this cap.
    Search(u32 growths, u32 ceiling) : steps(std::min(6u, growths)) {
        require(ceiling >= 1 && ceiling <= 4, "ceiling outside 1..4");
        goal = 2 * Q * ceiling;
    }
    Boundary solve() {
        nodes = 0;
        const auto first = find<false>({viable, capacity});
        const auto last_miss = find<true>({viable, capacity});
        require(first.has_value(), "capacity must attain the goal");
        return {*first, last_miss ? *last_miss + 1 : viable, nodes};
    }
};

struct Plan {
    u32 first_bloom;
    Boundary dose;
};

// This counterfactual has its own fully reserved planting account. The sale
// does not fund it. No later orders, disturbances or other observations.
inline std::optional<Plan> plan(u32 plant_at, u32 target, u32 ceiling) {
    require(2 <= plant_at && plant_at < target && target <= last_season &&
            (target & 1) && 1 <= ceiling && ceiling <= 4,
            "expected 2 <= planting < odd target <= 65535 and ceiling 1..4");
    Orchard trial(capacity);
    const Close sold = trial.step(sale);
    require(sold.effect.taken[0] == sale, "sale refused");
    for (u32 n = 2; n < plant_at; ++n)
        if (!trial.step().point.total[1]) return std::nullopt;

    // Below 4Q no producer growth is possible. From 4Q on the moth trajectory
    // up to the first successful bloom is independent of the producer amount.
    const u32 before = trial.owner.opening[0].total[0];
    require(before < viable, "uninjured plot");
    const Close paid = trial.step(0, false, viable - before);
    require(paid.effect.paid == viable - before && paid.point.total[0] == viable, "unpaid planting");
    if (!paid.point.total[1]) return std::nullopt;

    Projection future{};
    require(forecast<true>(trial.save.live, trial.owner.in, trial.owner.opening, target - plant_at,
                           epoch + interval * (target + 1), future), "forecast denied");
    if (!future.row[0].first_success) return std::nullopt;
    const u32 first = plant_at + future.row[0].first_success;
    require((first & 1) && first <= target, "forecast bloom outside window");
    // The ceiling reads pre-growth adults. The first success has zero prior gains.
    auto cost = Search((target - first) / 2, ceiling).solve();
    cost.exact -= before;
    cost.safe -= before;
    return Plan{first, cost};
}
} // namespace commute
