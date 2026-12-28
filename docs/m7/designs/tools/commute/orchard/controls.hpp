#pragma once
#include "recovery.hpp"

namespace commute {
inline void terminal(const Orchard& source) {
    auto last = source.owner;
    const Live& live = source.save.live;
    require(last.in.expected.season == last_season, "missing terminal row");
    test::deny_start(last, live);
    auto failed = source.save;
    require(!suspend<Method::single>(failed, last.in, last.opening) && test::same(failed.live, live) &&
            failed.frozen == source.save.frozen, "entry 65536 wrote state");
    last.in.crossing = 0;
    last.in.actions[0].count = 1;
    last.in.actions[0].debits[0] = {99999, 1, 0, FA};
    Live ordinary = live;
    const auto old = last.in.expected;
    Point expected = last.opening[0];
    Four lane = unpack(expected, 0);
    --lane[FA];
    pack(expected, 0, lane);
    require(cycle<Method::single>(ordinary, last.in, last.opening, {}) &&
            ordinary.stamp.season == old.season && ordinary.stamp.due == old.due &&
            ordinary.stamp.generation == old.generation + 1 &&
            ordinary.get(ordinary.stamp.bank, 0, plot.key) == expected &&
            ordinary.effects[ordinary.stamp.bank][0].taken[0] == 1 &&
            ordinary.effects[ordinary.stamp.bank][0].ceiling == no_ceiling,
            "terminal ordinary census");
}

inline void paired() {
    Orchard protect, cut;
    Scalar keep_reference, cut_reference;
    u32 sold = 0, kept = 0;
    for (u32 n = 1; n <= last_season; ++n) {
        const u32 order = n == 1 ? sale : 0;
        protect.stage(order);
        cut.stage(order);
        keep_reference.stage(order);
        cut_reference.stage(order);
        require(test::same(protect.save.live, keep_reference.save.live) &&
                test::same(cut.save.live, cut_reference.save.live), "scalar phase 4");
        if (n == 1) {
            const auto prepared = cut.save.live.get(1, 0, plot.key);
            require(test::same(protect.save.live, cut.save.live) && protect.save.frozen == cut.save.frozen &&
                    cut.save.live.effects[1][0].taken[0] == sale &&
                    prepared.total[0] == 3 * Q && prepared.total[1] == 3 * Q,
                    "unmatched first opening or premature growth");
        }
        if (n == 3) {
            const auto prepared = protect.save.live.get(1, 0, plot.key);
            require(unpack(protect.owner.opening[0], 0)[FY] == 3 * Q / 2 &&
                    unpack(prepared, 0) == Four{0, 0, 15 * Q / 2, 0},
                    "second bloom did not mature exactly once");
        }
        const Close a = protect.commit(n == 1), b = cut.commit(false);
        require(encode(a) == encode(keep_reference.commit(n == 1)) &&
                encode(b) == encode(cut_reference.commit(false)) &&
                test::same(protect.save.live, keep_reference.save.live) &&
                test::same(cut.save.live, cut_reference.save.live), "scalar phase 12");
        kept += a.effect.taken[0];
        sold += b.effect.taken[0];
        require(!kept && sold == sale && a.at == b.at && a.pollinated() == bool(n & 1) &&
                !b.pollinated() && b.point.total[0] == 3 * Q, "paired treatment");
        if (n == 1)
            require(a.effect.ceiling == 3 && a.point.total[0] == 15 * Q / 2 &&
                    b.point.total[1] == 73728, "first bloom");
        if (n == 6 || n == 7)
            require(b.point.total[1] == (n == 6 ? 205u : 0u), "moth extinction");
        if (n == 1960)
            require(a.at < (1ULL << 32) && a.next == (1ULL << 32) + 4, "32-bit clock crossing");
        if (n == job) {
            const u64 now = epoch + 4 * day + 1500;
            require(a.work(now) && a.work(now + 99) && !a.work(now - 1) && !a.work(now + 100) &&
                    !b.work(now) && a.effect.ceiling == 4 && !b.effect.ceiling, "day-5 opportunity");
        }
        if (n == length) require(a.at == epoch + 28 * day, "wrong last crossing");
    }
    terminal(protect);
    terminal(cut);
}

inline void adverse() {
    // A second use of the same frozen claim, or a different command under
    // that revision, cannot collect another debit or another stock receipt.
    Orchard original(Q);
    auto held = original.save.live;
    held.readers = 2;
    test::deny_start(original.owner, held);
    original.stage(sale);
    const auto frozen = original.owner;
    auto wrong = frozen;
    ++wrong.in.actions[0].debits[0].id;
    test::deny_resume(wrong, original.save.live, original.save.frozen);
    auto restored = original;
    require(encode(original.commit(false)) == encode(restored.commit(false)), "resume diverged");
    test::deny_resume(frozen, original.save.live);
    test::deny_start(frozen, original.save.live);
    auto shortfall = original.owner;
    shortfall.in.actions[0] = {};
    shortfall.in.actions[0].stock = Q + 1;
    test::deny_start(shortfall, original.save.live);
    original.stage(0, Q);
    const auto payment = original.owner;
    auto torn = original.save.live;
    ++torn.effects[0][0].paid;
    test::deny_resume(payment, torn);
    require(original.commit(false).effect.paid == Q && !original.save.live.stamp.balance, "stock bill");
    test::deny_resume(payment, original.save.live);
    test::deny_start(payment, original.save.live);

    // A rejected all-or-nothing order has a different effect from a full cut.
    for (u32 amount : {2 * Q, 2 * Q + 1, 6 * Q, 6 * Q + 1}) {
        Orchard fresh;
        const auto bloom = fresh.step(amount);
        const u32 accepted = amount <= 6 * Q ? amount : 0;
        require(bloom.effect.taken[0] == accepted && bloom.pollinated() == (accepted <= 2 * Q) &&
                unpack(bloom.point, 0)[FA] == 6 * Q - accepted, "claim threshold");
    }

    auto end = founding(0);
    end.in.expected.generation = last_second - 1;
    end.in.expected.due = last_second - interval;
    Live image = test::initial(end);
    require(cycle<Method::single>(image, end.in, end.opening, {}) &&
            image.stamp.due == last_second && image.stamp.generation == last_second, "last u64 cut");
    ++end.in.expected.due;
    test::deny_start(end, test::initial(end));
    --end.in.expected.due;
    ++end.in.expected.generation;
    test::deny_start(end, test::initial(end));
}

// Scalar oracle for every initial viable mass and every distinct deadline.
inline void inverse_controls() {
    Boundary oracle[7][4]{};
    for (auto& row : oracle)
        for (auto& b : row) b = {capacity, viable, 0};
    for (u32 x = viable; x <= capacity; ++x) {
        u32 y = x;
        for (u32 steps = 0; steps <= 6; ++steps) {
            for (u32 c = 1; c <= 4; ++c) {
                auto& b = oracle[steps][c - 1];
                if (y / (2 * Q) >= c) b.exact = std::min(x, b.exact);
                else b.safe = x + 1;
            }
            if (steps < 6) y = detail::scalar_next(y, 1);
        }
        require(y == capacity, "producer growth cap");
    }
    for (u32 steps = 0; steps <= 6; ++steps) {
        for (u32 c = 1; c <= 4; ++c) {
            const auto want = oracle[steps][c - 1];
            const auto found = Search(steps, c).solve();
            require(found.exact == want.exact && found.safe == want.safe && found.nodes <= 60,
                    "unsafe recovery boundary or unexpected search work");
        }
    }
}

struct Outcome {
    u32 first, ceiling;
};

// Replay actual paid interventions without a projection or a skipped crossing.
inline Outcome replay(u32 at, u32 target, u32 dose) {
    Scalar trial(capacity);
    trial.step(sale);
    Outcome result{};
    for (u32 n = 2; n <= target; ++n) {
        const auto closed = trial.step(0, false, n == at ? dose : 0);
        require(closed.effect.paid == (n == at ? std::min(dose, 5 * Q) : 0), "wrong payment");
        if (closed.pollinated() && !result.first) result.first = n;
        result.ceiling = closed.effect.ceiling;
    }
    require(trial.save.live.stamp.balance == capacity - std::min(dose, 5 * Q), "duplicate bill");
    return result;
}

inline void recovery_controls() {
    inverse_controls();
    for (u32 at = 2; at <= 6; ++at) {
        const u32 first = at == 2 ? 7 : at <= 4 ? 15 : 29;
        require(!plan(at, first - 2, 1) && !replay(at, first - 2, capacity).first, "premature work");
        for (u32 steps = 0; steps <= 6; ++steps) {
            const u32 target = first + 2 * steps;
            for (u32 c = 1; c <= 4; ++c) {
                auto offer = plan(at, target, c);
                require(offer && offer->first_bloom == first, "recovery date");
                const auto d = offer->dose;
                require(Q <= d.exact && d.exact <= d.safe && d.safe <= 5 * Q, "unsupported dose");
                const auto low = replay(at, target, d.exact);
                const auto high = replay(at, target, d.safe);
                require(low.first == first && high.first == first &&
                        low.ceiling >= c && high.ceiling >= c &&
                        replay(at, target, d.exact - 1).ceiling < c &&
                        replay(at, target, d.safe - 1).ceiling < c, "unwitnessed recovery boundary");
            }
        }
    }
    require(replay(2, 15, 67774).ceiling == 4 && replay(2, 15, 67775).ceiling == 3,
            "non-monotone planting witness");
    require(!plan(7, job, 1) && !plan(8, job, 1) && !replay(7, job, capacity).first &&
            !replay(8, job, capacity).first, "reactivated extinct moths");
    const auto late = plan(6, last_season, 4);
    require(late && late->dose.exact == Q && late->dose.safe == Q &&
            replay(6, job, Q).ceiling == 4, "last rescue");
}
} // namespace commute
