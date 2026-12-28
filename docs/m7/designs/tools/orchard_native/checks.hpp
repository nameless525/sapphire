// Test support. Neither fixture construction nor the exhaustive table is resident simulation state.
#pragma once
#include "orchard.hpp"
#include <random>
#include <stdexcept>
#include <vector>

namespace orchard::test {
inline void require(bool ok, const char* what) {
    if (!ok) throw std::runtime_error(what);
}
struct Case {
    Inputs in;
    Slots<Point> opening;
    Slots<u8> veto;
};
struct Installed {
    Slots<Cell> total, young;
};
inline Live initial(const Case& c, const Installed* installed = nullptr) {
    Live live{};
    const Stamp& s = c.in.expected;
    require(s.count <= max_slots && s.bank < 2, "invalid physical shape");
    live.stamp = s;
    live.seasonal.wheel = wheel(s, 0, 0);
    live.page.owner_header.fill(0x75);
    live.seasonal.other.fill(0xcb);
    live.mass.controls.fill(0x24);
    live.mass.slab.blight_b.fill(0x52);
    for (unsigned bank = 0; bank < 2; ++bank) {
        for (auto& row : live.page.rows[bank]) row.fill(u8(0xa5 + bank));
        for (auto& cell : live.mass.total(bank)) cell.fill(u8(0xda + bank));
        for (auto& cell : live.mass.young(bank)) cell.fill(u8(0x8a + bank));
        for (auto& e : live.effects[bank]) e = {{111, 222}, 333, 77};
    }
    for (unsigned i = 0; i < s.count; ++i) {
        const auto key = c.in.names[i].key;
        if (installed) {
            live.page.rows[s.bank][i] = c.opening[i].row;
            live.mass.total(s.bank)[key] = installed->total[i];
            live.mass.young(s.bank)[key] = installed->young[i];
        } else live.set(s.bank, i, key, c.opening[i]);
    }
    return live;
}
inline bool same(const Live& a, const Live& b) {
    return a.stamp == b.stamp && a.suspended == b.suspended && a.readers == b.readers &&
           a.page.rows == b.page.rows && a.mass == b.mass && a.effects == b.effects &&
           a.page.owner_header == b.page.owner_header && a.seasonal.wheel == b.seasonal.wheel &&
           a.seasonal.other == b.seasonal.other;
}
inline void check_write_set(const Live& live, const Live& old, const Case& c, unsigned changed) {
    Live restored = live;
    restored.stamp = old.stamp;
    restored.suspended = old.suspended;
    restored.seasonal.wheel = old.seasonal.wheel;
    const unsigned dst = 1 - old.stamp.bank;
    for (unsigned i = 0; i < old.stamp.count; ++i) {
        if (changed & (1u << i)) {
            const auto name = c.in.names[i];
            const auto p = live.get(dst, i, name.key);
            require(valid_point(p, name, i, old.stamp.season + c.in.crossing) &&
                    live.matches(dst, i, name.key, p), "output shape");
            restored.page.rows[dst][i] = old.page.rows[dst][i];
            restored.mass.total(dst)[name.key] = old.mass.total(dst)[name.key];
            restored.mass.young(dst)[name.key] = old.mass.young(dst)[name.key];
            restored.effects[dst][i] = old.effects[dst][i];
        }
    }
    require(same(restored, old), "write outside authorized cells");
}
inline void check_cycle(const Case& c, Live& staged, Live& closed, const Installed* installed = nullptr) {
    const Live old = initial(c, installed);
    Checkpoint saved{old, {}}, control{old, {}};
    require(suspend<Method::single>(saved, c.in, c.opening) && suspend<Method::scalar>(control, c.in, c.opening) &&
            same(saved.live, control.live) && saved.live.stamp == old.stamp && saved.live.suspended == 1,
            "phase 4");
    staged = saved.live;
    check_write_set(staged, old, c, c.in.ready);
    require(resume<Method::single>(saved, c.in, c.opening, c.veto) &&
            resume<Method::scalar>(control, c.in, c.opening, c.veto) && same(saved.live, control.live), "phase 12");
    closed = saved.live;
    check_write_set(closed, old, c, (1u << old.stamp.count) - 1);
    Live warm = old, paired = old, direct = old;
    require(cycle<Method::single>(warm, c.in, c.opening, c.veto) && cycle<Method::scalar>(direct, c.in, c.opening, c.veto) &&
            cycle<Method::paired>(paired, c.in, c.opening, c.veto) &&
            same(warm, direct) && same(warm, closed) && same(warm, paired),
            "uninterrupted and resumed paths differ");
}
inline Case example(u32 seed, bool mixed, bool claims) {
    std::mt19937 rng(seed);
    Case c{};
    auto& in = c.in;
    in.expected = {seed, 81, 0x100000000ULL + seed, 10 * capacity, u16(seed * 2 % 65534), u8(seed & 1), 10};
    in.crossing = 1;
    in.ready = 0x7f;       // Five first-half rows, two second-half rows.
    in.selected = 0x1e0;   // Four selected, two pending.
    for (unsigned i = 0; i < 10; ++i) {
        in.names[i] = {u16(i ? 7 : 65534), u8(123 + i)};
        Point& p = c.opening[i];
        write<2>(&p.row[36], in.names[i].realm);
        p.row[38] = in.names[i].key;
        p.row[39] = u8((i % 3) | ((i % 2) << 7));
        write<2>(&p.row[40], in.expected.season);
        write<2>(&p.row[42], i);
        for (unsigned lane = 0; lane < 4; ++lane) {
            const u32 x = i == 0 && lane == 1 ? 1 : rng() % (capacity + 1);
            const u32 ordinary = mixed ? rng() % (x + 1) : 0;
            const u32 oy = rng() % (ordinary + 1), fy = rng() % (x - ordinary + 1);
            pack(p, lane, {ordinary - oy, oy, x - ordinary - fy, fy});
        }
        if (claims) {
            auto& a = in.actions[i];
            a.count = 2;
            a.debits[0] = {1, Q, 0, FA};
            a.debits[1] = {2, Q / 2, 0, FA};
            a.disturbed = i == 2;
            a.stock = Q;
            c.veto[i] = i % 3 == 1;
        }
    }
    return c;
}

inline void growth_checks() {
    std::vector<u8> depth(capacity + 1, 0);
    for (u32 x = 0; x <= capacity; ++x)
        for (int r = -1; r <= 1; ++r)
            require(detail::next(x, r) == detail::scalar_next(x, r), "signed growth");
    for (u32 x = 1; x < capacity; ++x) {
        const u32 y = detail::scalar_next(x, -1);
        require(y < x && depth[y] < 20, "mortality bound");
        depth[x] = u8(1 + depth[y]);
    }
    require(*std::max_element(depth.begin(), depth.end()) == 20, "mortality witness");
    for (u32 x = capacity - 1; x; --x) {
        const u32 y = detail::scalar_next(x, 1);
        require(y > x && y <= capacity && depth[y] < 23, "growth bound");
        depth[x] = u8(1 + depth[y]);
    }
    require(depth[1] == 23 && *std::max_element(depth.begin() + 4 * Q, depth.end()) == 6,
            "growth witnesses");
    // Only 13 totals can grow for more than 19 blooms. Exhaust every adult
    // partition there. Gain ties always use an even opening season in this recipe.
    unsigned partitions = 0, longest = 0;
    for (u32 x = 1; x < capacity; ++x) if (depth[x] > 19) {
        require(x <= 12 || x == 20, "new slow total");
        for (u32 f = 0; f <= x; ++f) {
            ++partitions;
            u32 total = x, fa = f, ticks = 0;
            while (total < capacity && fa < 3 * Q) {
                const u32 y = detail::scalar_next(total, 1);
                fa += detail::distribute<2>(y - total, {total - fa, fa, 0, 0}, 0)[1];
                total = y;
                ++ticks;
            }
            if (fa >= 3 * Q) longest = std::max(longest, ticks);
        }
    }
    require(partitions == 111 && longest == 19, "switch bound");
    // Include all season residues. Bloom parity need not be assumed for the identity.
    for (u32 x = 1; x <= 64; ++x) for (u32 fa = 0; fa <= x; ++fa)
        for (u32 d = 1; d <= x; ++d) for (u16 t = 0; t < 4; ++t) {
            require(detail::featured<Method::single>(d, fa, x, true, t) ==
                    detail::distribute<4>(d, {x - fa, 0, fa, 0}, t)[FA], "loss tie");
            require(detail::featured<Method::single>(d, fa, x, false, t) ==
                    detail::distribute<2>(d, {x - fa, fa, 0, 0}, t)[1], "gain tie");
        }
}
inline void golden() {
    const Point p{{1,0,0, 2,0,0, 69,35,1, 0,0,0, 0,0,0, 1,0,0,
                   0,1,0, 3,0,0, 0,0,0, 0,0,0, 0,0,8, 0,0,0,
                   7,0,255,130,255,255,9,0}, {74569, 1, 260, capacity}};
    const std::array<Four, 4> lanes{{{1,1,0x012345,2}, {0,0,1,0}, {1,256,0,3}, {0,0,0,capacity}}};
    Point check = p;
    for (unsigned i = 0; i < 4; ++i) {
        require(unpack(p, i) == lanes[i], "W15 golden OA");
        pack(check, i, lanes[i]);
    }
    require(p == check && valid_point(p, {7,255}, 9, 65535), "W15 golden");
    for (unsigned flags = 0; flags < 256; ++flags) {
        check.row[39] = u8(flags);
        require(valid_point(check, {7,255}, 9, 65535) == (flags < 3 || (flags >= 128 && flags <= 130)),
                "flag alias");
    }
}

inline void deny_start(Case c, Live l) {
    const Live before = l;
    require(!cycle<Method::single>(l, c.in, c.opening, c.veto) && same(l, before) &&
            !cycle<Method::scalar>(l, c.in, c.opening, c.veto) && same(l, before), "nontransactional start");
}
inline void deny_resume(const Case& c, const Live& before, const Inputs& frozen) {
    Checkpoint bad{before, frozen};
    require(!resume<Method::single>(bad, c.in, c.opening, c.veto) && same(bad.live, before) &&
            !resume<Method::scalar>(bad, c.in, c.opening, c.veto) && same(bad.live, before) &&
            bad.frozen == frozen, "nontransactional resume");
}
inline void deny_resume(const Case& c, const Live& before) {
    deny_resume(c, before, c.in);
}
inline void rejection_checks() {
    const Case c = example(42, true, true);
    const Live start = initial(c);
    Live mid{}, end{};
    check_cycle(c, mid, end);
    deny_start(c, mid);
    deny_start(c, end);
    deny_resume(c, start);
    deny_resume(c, end);
    Inputs torn = c.in;
    ++torn.actions[9].debits[0].amount; // No ready effect for this slot yet.
    deny_resume(c, mid, torn);
    torn = c.in;
    --torn.actions[9].stock;
    deny_resume(c, mid, torn);
    torn = c.in;
    torn.crossing = 0;
    deny_resume(c, mid, torn);
    Checkpoint alias{mid, c.in};
    require(!resume<Method::single>(alias, alias.frozen, c.opening, c.veto) && same(alias.live, mid),
            "aliased witness");
    auto changed = [&](auto mutate) {
        Case bad = c;
        mutate(bad);
        deny_start(bad, initial(bad));
    };
    changed([](Case& a){ a.in.expected.revision = 0; });
    changed([](Case& a){ a.in.expected.generation = last_second; });
    changed([](Case& a){ a.in.expected.due = 0; });
    changed([](Case& a){ a.in.expected.due = last_second - 99; });
    changed([](Case& a){ a.in.expected.balance = 10 * Q - 1; });
    changed([](Case& a){
        a.in.expected.balance = 0xffffffffu;
        for (auto& action : a.in.actions) action.stock = 0x7fffffffu;
    });
    changed([](Case& a){ a.in.names[9] = a.in.names[8]; });
    changed([](Case& a){ a.in.names[9].realm = 65535; });
    changed([](Case& a){ a.in.crossing = 2; });
    changed([](Case& a){ a.in.ready = 0x3ff; });
    changed([](Case& a){ a.in.ready = 0x5f; });
    changed([](Case& a){ a.in.ready = 0xf; });
    changed([](Case& a){ a.in.selected |= 1; });
    changed([](Case& a){ a.in.selected |= 0x400; });
    changed([](Case& a){ a.in.actions[9].count = 3; });
    changed([](Case& a){ a.in.actions[9].debits[1].id = 1; });
    changed([](Case& a){ a.in.actions[9].debits[1].amount = 0; });
    changed([](Case& a){ a.in.actions[9].debits[1].amount = 0x80000000; });
    changed([](Case& a){ a.in.actions[9].debits[1].adult = FY; });
    changed([](Case& a){ a.in.actions[9].debits[1].species = 4; });
    changed([](Case& a){ a.in.actions[9].disturbed = 2; });
    changed([](Case& a){ a.veto[9] = 4; });
    changed([](Case& a){ a.opening[9].total[3] = capacity + 1; });
    changed([](Case& a){ write<3>(&a.opening[9].row[33], 0xffffff); });
    for (unsigned j = 36; j < 44; ++j) {
        if (j != 39) changed([j](Case& a){ a.opening[9].row[j] ^= 1; });
    }
    for (unsigned i = 0; i < 108; ++i) {
        Live bad = start;
        bad.seasonal.wheel[i] ^= 1;
        deny_start(c, bad);
        bad = mid;
        bad.seasonal.wheel[i] ^= 1;
        deny_resume(c, bad);
    }
    for (unsigned i = 0; i < 10; ++i) {
        for (unsigned bank = 0; bank < 2; ++bank) {
            if (bank == 1 && i >= 7) continue;
            for (unsigned j = 0; j < 44; ++j) {
                Live bad = mid;
                bad.page.rows[bank][i][j] ^= 1;
                deny_resume(c, bad);
            }
            for (unsigned j = 0; j < 12; ++j) {
                Live bad = mid;
                bad.mass.total(bank)[c.in.names[i].key][j] ^= 1;
                deny_resume(c, bad);
                bad = mid;
                bad.mass.young(bank)[c.in.names[i].key][j] ^= 1;
                deny_resume(c, bad);
            }
        }
        if (i >= 7) continue;
        Live bad = mid;
        ++bad.effects[1][i].taken[0];
        deny_resume(c, bad);
        bad = mid;
        ++bad.effects[1][i].ceiling;
        deny_resume(c, bad);
    }
    Live busy = start;
    busy.readers = 2;
    deny_start(c, busy);
    Checkpoint blocked{busy, {}};
    require(!suspend<Method::single>(blocked, c.in, c.opening) &&
            same(busy, blocked.live) && blocked.frozen == Inputs{}, "suspend despite held bank");
    busy = mid;
    busy.readers = 2;
    deny_resume(c, busy);
    for (const auto n : {0, 11, 255}) {
        Case bad = c;
        Live invalid = start;
        invalid.stamp.count = bad.in.expected.count = u8(n);
        deny_start(bad, invalid);
    }
    Live stale = mid;
    ++stale.stamp.revision;
    deny_resume(c, stale);
    stale = mid;
    ++stale.stamp.generation;
    deny_resume(c, stale);
    Case last = c;
    last.in.expected.due = last_second - 100;
    last.in.expected.season = 65534;
    for (auto& p : last.opening) write<2>(&p.row[40], 65534);
    check_cycle(last, mid, end);
    require(end.stamp.due == last_second && end.stamp.season == 65535, "terminal crossing");
    last.in.expected = end.stamp;
    for (unsigned i = 0; i < 10; ++i)
        last.opening[i] = end.get(end.stamp.bank, i, last.in.names[i].key);
    deny_start(last, end);
    last.in.crossing = 0;
    check_cycle(last, mid, end);
    require(end.stamp.due == last_second && end.stamp.season == 65535, "ordinary terminal census");
    last.in.expected.due = 1;
    last.in.crossing = 1;
    deny_start(last, initial(last));
}

inline void check_forecast(const Case& c, u32 steps, u64 barrier, Projection& out,
                           const Installed* installed = nullptr) {
    const Live state = initial(c, installed);
    Projection direct{};
    require(forecast<true>(state, c.in, c.opening, steps, barrier, out) &&
            forecast<false>(state, c.in, c.opening, steps, barrier, direct) &&
            out.generation == direct.generation && out.season == direct.season &&
            out.due == direct.due && out.row == direct.row &&
            direct.evaluations == steps * state.stamp.count &&
            out.evaluations <= survey_limit(state.stamp.season, steps) * state.stamp.count, "forecast trajectory");
}
inline void forecast_checks() {
    Case c = example(1, true, false);
    Projection out{};
    auto denied = [&](u32 steps, u64 barrier) {
        const auto prev = out;
        require(!forecast<true>(initial(c), c.in, c.opening, steps, barrier, out) &&
                out.row == prev.row && out.season == prev.season && out.generation == prev.generation &&
                out.due == prev.due && out.evaluations == prev.evaluations, "forecast barrier");
    };
    const u64 at = c.in.expected.due + 200;
    check_forecast(c, 3, at + 1, out);
    denied(3, at);
    denied(3, at - 1);
    denied(65534, last_second);
    denied(0xffffffff, last_second);
    c.in.actions[9].stock = 1;
    denied(1, last_second);
    c.in.actions[9].stock = 0;
    c.in.actions[9].disturbed = 1;
    denied(1, last_second);
    c.in.actions[9].disturbed = 0;
    c.in.expected.due = last_second - 100;
    check_forecast(c, 1, last_second, out);
    denied(2, last_second);
    c.in.expected.generation = last_second;
    denied(1, last_second);
    check_forecast(c, 0, 0, out);
    c = example(0, false, false);
    c.in.expected.count = 1;
    c.in.expected.season = 1;
    c.in.selected = 0;
    c.in.ready = 1;
    auto& p = c.opening[0];
    write<2>(&p.row[40], 1);
    pack(p, 0, {0, 0, 4 * Q, 0});
    pack(p, 1, {0, 0, 1, 0});
    check_forecast(c, 65534, last_second, out);
    require(out.evaluations == 27 && out.row[0].first_success == 40, "longest forecast witness");
}
inline void checks() {
    golden();
    growth_checks();
    rejection_checks();
    forecast_checks();
    for (unsigned i = 0; i < 256; ++i) {
        Live staged{}, closed{};
        check_cycle(example(i, i % 4 != 0, i % 5 != 0), staged, closed);
        Projection out{};
        check_forecast(example(i, i % 3 != 0, false), 256, last_second, out);
    }
}
} // namespace orchard::test
