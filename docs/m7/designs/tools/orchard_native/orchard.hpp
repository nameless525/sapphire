// D44 orchard_bloom_v1, ten detailed habitats in one synchronized domain-7 bucket.
// BS1 owns total and juvenile biomass. This experiment writes only the selected detail cells.
#pragma once

#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdint>
#include <limits>

namespace orchard {
using u8 = std::uint8_t;
using u16 = std::uint16_t;
using u32 = std::uint32_t;
using u64 = std::uint64_t;
using i64 = std::int64_t;
constexpr u32 Q = 65536, capacity = 8 * Q, max_slots = 10;
constexpr unsigned OA = 0, OY = 1, FA = 2, FY = 3;
constexpr u8 no_ceiling = 255;
constexpr u64 last_second = std::numeric_limits<u64>::max();
template<class T> using Slots = std::array<T, max_slots>;
using Row = std::array<u8, 44>;
using Prefix = std::array<u8, 108>;
using Four = std::array<u32, 4>;
using Cell = std::array<u8, 12>; // Four species. Plane offset 3 * (4 * habitat + species).
using Plane = std::array<Cell, 256>;
enum class Method { scalar, paired, single };

// Read exact little-endian widths. No unaligned native references or fourth byte
// of a u24 word. Every narrowed write below follows validation or a mass bound.
template<unsigned Bytes> inline auto read(const u8* src) {
    static_assert(Bytes >= 1 && Bytes <= 8);
    u64 x = 0;
    for (unsigned j = 0; j < Bytes; ++j) x |= u64(src[j]) << (8 * j);
    if constexpr (Bytes == 1) return u8(x);
    else if constexpr (Bytes == 2) return u16(x);
    else if constexpr (Bytes <= 4) return u32(x);
    else return x;
}
template<unsigned Bytes> inline void write(u8* dst, u64 x) {
    static_assert(Bytes <= 8);
    for (unsigned j = 0; j < Bytes; ++j) dst[j] = u8(x >> (8 * j));
}

struct Page {
    std::array<u8, 32> owner_header;
    std::array<Slots<Row>, 2> rows;
};
struct Seasonal {
    Prefix wheel;
    std::array<u8, 916> other;
};
struct alignas(64) Slab {
    Plane young_a, total_b, young_b;
    std::array<u8, 256> blight_b;
};
struct Biomass {
    Plane total_a;
    std::array<u8, 1024> controls;
    Slab slab;

    const Plane& total(unsigned bank) const { return bank ? slab.total_b : total_a; }
    const Plane& young(unsigned bank) const { return bank ? slab.young_b : slab.young_a; }
    Plane& total(unsigned bank) { return bank ? slab.total_b : total_a; }
    Plane& young(unsigned bank) { return bank ? slab.young_b : slab.young_a; }
    bool operator==(const Biomass& rhs) const {
        return total_a == rhs.total_a && controls == rhs.controls && slab.young_a == rhs.slab.young_a &&
               slab.total_b == rhs.slab.total_b && slab.young_b == rhs.slab.young_b &&
               slab.blight_b == rhs.slab.blight_b;
    }
};
static_assert(sizeof(Row) == 44 && sizeof(Page) == 912 && offsetof(Page, rows) == 32);
static_assert(sizeof(Seasonal) == 1024 && sizeof(Plane) == 3072 && sizeof(Cell) == 12);
static_assert(sizeof(Slab) == 9472 && offsetof(Slab, total_b) == 3072 &&
              offsetof(Slab, young_b) == 6144 && offsetof(Slab, blight_b) == 9216);
static_assert(offsetof(Biomass, slab) == 4096 && sizeof(Biomass) == 4096 + 9472);
struct Point {
    Row row;
    Four total;
    u32 young(unsigned i) const { return read<3>(&row[9 * i]) + read<3>(&row[9 * i + 3]); }
    bool operator==(const Point& rhs) const { return row == rhs.row && total == rhs.total; }
};

// The caller holds one immutable owner revision, including the roster, claims,
// calendar occurrence and all publication rights. A new input needs a new revision.
struct Stamp {
    u64 generation, revision, due;
    u32 balance; // Reserved bellreed account. One unit buys one raw unit of FA.
    u16 season;
    u8 bank, count;
    bool operator==(const Stamp& rhs) const {
        return generation == rhs.generation && revision == rhs.revision && due == rhs.due &&
               balance == rhs.balance && season == rhs.season && bank == rhs.bank && count == rhs.count;
    }
};
struct Name {
    u16 realm;
    u8 key;
    bool operator==(const Name& rhs) const { return realm == rhs.realm && key == rhs.key; }
};
struct Order {
    u64 id;
    u32 amount;
    u8 species, adult;
    bool operator==(const Order& rhs) const {
        return id == rhs.id && amount == rhs.amount && species == rhs.species && adult == rhs.adult;
    }
};
struct Actions {
    std::array<Order, 2> debits;
    u32 stock;
    u8 count, disturbed;
    bool operator==(const Actions& rhs) const {
        return debits == rhs.debits && stock == rhs.stock && count == rhs.count && disturbed == rhs.disturbed;
    }
};
struct Inputs {
    Stamp expected;
    Slots<Name> names;
    Slots<Actions> actions;
    u16 selected, ready;
    u8 crossing;
    bool operator==(const Inputs& rhs) const {
        return expected == rhs.expected && names == rhs.names && actions == rhs.actions &&
               selected == rhs.selected && ready == rhs.ready && crossing == rhs.crossing;
    }
};
struct Effect {
    std::array<u32, 2> taken; // Index in the frozen, ascending order list.
    u32 paid;
    u8 ceiling;
    bool operator==(const Effect& rhs) const {
        return taken == rhs.taken && paid == rhs.paid && ceiling == rhs.ceiling;
    }
};
struct Live {
    Biomass mass;
    Page page;
    Seasonal seasonal;
    std::array<Slots<Effect>, 2> effects;
    Stamp stamp;
    u8 readers, suspended;

    Point get(unsigned bank, unsigned slot, u8 key) const {
        Point p{page.rows[bank][slot], {}};
        for (unsigned i = 0; i < 4; ++i) p.total[i] = read<3>(&mass.total(bank)[key][3 * i]);
        return p;
    }
    bool matches(unsigned bank, unsigned slot, u8 key, const Point& p) const {
        if (!(get(bank, slot, key) == p)) return false;
        for (unsigned i = 0; i < 4; ++i)
            if (read<3>(&mass.young(bank)[key][3 * i]) != p.young(i)) return false;
        return true;
    }
    void set(unsigned bank, unsigned slot, u8 key, const Point& p) {
        page.rows[bank][slot] = p.row;
        for (unsigned i = 0; i < 4; ++i) {
            write<3>(&mass.total(bank)[key][3 * i], p.total[i]);
            write<3>(&mass.young(bank)[key][3 * i], p.young(i));
        }
    }
};

// Cold restore carries the actual frozen commands. Compare them against a separate
// owner witness even at a cut where no row has run. Never infer inputs from effects.
struct Checkpoint {
    Live live;
    Inputs frozen;
};

inline Prefix wheel(const Stamp& s, u16 selected, u16 ready) {
    Prefix bytes{};
    write<2>(&bytes[0], selected);
    write<2>(&bytes[2], ready);
    for (unsigned i = 0; i < max_slots; ++i) {
        write<8>(&bytes[8 + i * 8], i < s.count ? s.due : 0);
        write<2>(&bytes[88 + i * 2], i >= s.count ? 0xfffe : i + 1 == s.count ? 0xffff : 0x7001 + i);
    }
    return bytes;
}

inline bool valid_point(const Point& p, Name name, unsigned slot, u16 season) {
    const Row& b = p.row;
    if (slot >= max_slots || name.realm == 65535 || read<2>(&b[36]) != name.realm ||
        b[38] != name.key || (b[39] & 127) > 2 || read<2>(&b[40]) != season ||
        read<2>(&b[42]) != slot) return false;
    for (unsigned i = 0; i < 4; ++i) {
        const u8* lane = &b[i * 9];
        if (p.total[i] > capacity ||
            read<3>(lane) + read<3>(lane + 3) + read<3>(lane + 6) > p.total[i]) return false;
    }
    return true;
}

inline Four unpack(const Point& p, unsigned i) {
    const u8* lane = &p.row[9 * i];
    const u32 oy = read<3>(lane), fy = read<3>(lane + 3), fa = read<3>(lane + 6);
    return {p.total[i] - oy - fy - fa, oy, fa, fy};
}
inline void pack(Point& p, unsigned i, const Four& lane) {
    u8* dst = &p.row[i * 9];
    write<3>(dst, lane[OY]);
    write<3>(dst + 3, lane[FY]);
    write<3>(dst + 6, lane[FA]);
    p.total[i] = lane[OA] + lane[OY] + lane[FA] + lane[FY];
}

namespace detail {
inline bool valid_actions(const Actions& a, unsigned veto) {
    if (a.count > 2 || a.disturbed > 1 || a.stock > 0x7fffffff || veto >= (1u << a.count)) return false;
    u64 prev = 0;
    for (unsigned i = 0; i < a.count; ++i) {
        auto& d = a.debits[i];
        if (d.id <= prev || !d.amount || d.amount > 0x7fffffff || d.species >= 4 ||
            (d.adult != OA && d.adult != FA)) return false;
        prev = d.id;
    }
    return true;
}

// A complete immutable opening is supplied independently. Charge its bytes.
// This also rejects a changed BS1 total that still gives a plausible OA value.
inline bool validate(const Live& state, const Inputs& in, const Slots<Point>& opening,
                     bool suspended, const Slots<u8>& veto, u32 entries, u32 generations) {
    const Stamp& s = in.expected;
    if (!(state.stamp == s) || !s.revision || !s.due || s.bank > 1 || s.count > max_slots ||
        !s.count || state.suspended != unsigned(suspended) || state.readers > 3 ||
        in.crossing > 1 || entries > 65535u - s.season ||
        u64(entries) * 100 > last_second - s.due || generations > last_second - s.generation ||
        state.seasonal.wheel != wheel(s, suspended ? in.selected : 0, suspended ? in.ready : 0))
        return false;
    unsigned first = 0;
    u64 reserved = 0;
    for (unsigned i = 0; i < s.count; ++i) {
        const Name name = in.names[i];
        if ((i && name.key <= in.names[i - 1].key) || !valid_actions(in.actions[i], veto[i]) ||
            !valid_point(opening[i], name, i, s.season) ||
            !state.matches(s.bank, i, name.key, opening[i])) return false;
        first += name.key < 128;
        reserved += in.actions[i].stock;
    }
    for (unsigned i = s.count; i < max_slots; ++i) {
        if (veto[i] || in.actions[i].count || in.actions[i].stock || in.actions[i].disturbed) return false;
    }
    // Both masks are prefixes after adjoining all mandatory first-half slots.
    const unsigned low = (1u << first) - 1;
    const unsigned chosen = low | in.selected;
    return reserved <= s.balance && !(low & in.selected) && !(chosen & (chosen + 1)) &&
           chosen < (1u << s.count) && !(in.ready & (in.ready + 1)) &&
           in.ready >= low && in.ready <= chosen;
}
inline bool admit(const Live& live, const Inputs& in, const Slots<Point>& opening,
                  bool suspended, const Slots<u8>& veto) {
    return validate(live, in, opening, suspended, veto, in.crossing, 1) &&
           !(live.readers & (1u << (1 - in.expected.bank)));
}

// Scalar control uses the signed explicit reciprocal and the literal Hamilton order.
inline u32 scalar_next(u32 x, int rate) {
    const i64 r = i64(rate) * Q;
    const i64 occ = i64(x) * ((i64(Q) * Q) / capacity) / Q;
    const i64 product = i64(x) * (r - r * occ / Q);
    const i64 delta = product / Q - (product % Q < 0);
    return u32(std::clamp<i64>(x + delta, 0, capacity));
}
template<unsigned N> inline Four distribute(u32 amount, const Four& weights, u16 season) {
    u32 total = 0;
    for (unsigned j = 0; j < N; ++j) total += weights[j];
    Four base{}, remainder{}, order{};
    u32 left = amount;
    for (unsigned j = 0; j < N; ++j) {
        const u64 product = u64(amount) * weights[j];
        base[j] = u32(product / total);
        remainder[j] = u32(product % total);
        left -= base[j];
        order[j] = (j + season) % N;
    }
    for (unsigned j = 0; j < left; ++j) {
        unsigned winner = j;
        for (unsigned k = j + 1; k < N; ++k)
            if (remainder[order[k]] > remainder[order[winner]]) winner = k;
        ++base[order[winner]];
        for (unsigned k = winner; k > j; --k) order[k] = order[k - 1];
    }
    return base;
}
inline void scalar_fold(Point& p, u16 season) {
    const int rates[] = {int(p.row[39] >> 7), unpack(p, 0)[FA] < 4 * Q ? -1 :
                         unpack(p, 1)[FA] < 3 * Q ? 1 : 0, 0, 0};
    for (unsigned i = 0; i < 4; ++i) {
        Four lane = unpack(p, i);
        const u32 x = p.total[i], y = scalar_next(x, rates[i]);
        if (x > y) {
            const Four loss = distribute<4>(x - y, lane, season);
            for (unsigned j = 0; j < 4; ++j) lane[j] -= loss[j];
        } else if (y > x) {
            const Four gain = distribute<2>(y - x, {lane[OA], lane[FA], 0, 0}, season);
            lane[OY] += gain[0];
            lane[FY] += gain[1];
        }
        pack(p, i, lane);
    }
}

inline u32 next(u32 x, int rate) {
    const u32 occ = x / 8;
    if (rate < 0) return u32(u64(x) * occ / Q);
    if (rate > 0) return std::min(capacity, x + u32(u64(x) * (Q - occ) / Q));
    return x;
}

// At bloom only adults remain. Nonzero remainders of their two shares sum to x.
// Rounding the featured share to nearest, with the exact rotating half-unit
// preference, leaves the ordinary share by subtraction. Loss uses ranks 0 and 2.
template<Method M>
inline u32 featured(u32 amount, u32 fa, u32 x, bool loss, u16 season) {
    if (fa == x) return amount;
    if (!fa) return 0;
    const bool wins = loss ? ((season + 1u) & 2u) != 0 : (season & 1u) != 0;
    if constexpr (M == Method::paired) {
        // Stronger control. Port the two divisions from locked_census/bloom.cpp
        // to exactly the same wire, specialization, guards and publication work.
        const u64 a = u64(amount) * (x - fa), b = u64(amount) * fa;
        const u32 ordinary = u32(a / x), result = u32(b / x);
        return result + (ordinary + result < amount && (b % x > a % x || (wins && b % x == a % x)));
    }
    return u32((u64(amount) * fa + (x - unsigned(!wins)) / 2) / x);
}
template<Method M>
inline void compact_fold(Point& p, u16 season) {
    // A successful pollination freezes moths. Failure freezes the plant.
    const unsigned i = (p.row[39] & 128) ? 0 : 1;
    const bool loss = read<3>(&p.row[6]) < 4 * Q;
    const u32 x = p.total[i], y = next(x, loss ? -1 : 1);
    if (x == y) return;
    u8* lane = &p.row[9 * i];
    const u32 fa = read<3>(lane + 6);
    if (loss) write<3>(lane + 6, fa - featured<M>(x - y, fa, x, true, season));
    else {
        const u32 fy = featured<M>(y - x, fa, x, false, season);
        write<3>(lane, y - x - fy);
        write<3>(lane + 3, fy);
    }
    p.total[i] = y;
}

inline Effect prepare(Point& p, const Actions& actions, unsigned veto, bool crossing, u16 season) {
    const bool bloom = crossing && !(season & 1);
    if (bloom) {
        for (unsigned i = 0; i < 4; ++i) {
            u8* lane = &p.row[9 * i];
            write<3>(lane + 6, read<3>(lane + 6) + read<3>(lane + 3));
            write<6>(lane, 0);
        }
    }
    Effect result{{}, 0, no_ceiling};
    for (unsigned j = 0; j < actions.count; ++j) {
        const auto& d = actions.debits[j];
        if (veto & (1u << j)) continue;
        Four lane = unpack(p, d.species);
        if (lane[d.adult] >= d.amount) {
            result.taken[j] = d.amount;
            lane[d.adult] -= d.amount;
            pack(p, d.species, lane);
        }
    }
    if (crossing) {
        const Four plant = unpack(p, 0);
        const bool enough = plant[OA] + plant[FA] >= 4 * Q;
        const bool healthy = bloom && plant[FA] >= 4 * Q && read<3>(&p.row[15]) >= 3 * Q;
        const int cover = std::clamp(int(p.row[39] & 3) + (enough ? 1 : -1), 0, 2);
        p.row[39] = u8(cover | (int(healthy) << 7));
        result.ceiling = healthy ? u8(plant[FA] / (2 * Q)) : 0;
        write<2>(&p.row[40], season + 1u);
    }
    if (actions.disturbed) p.row[39] &= 128;
    return result;
}

template<Method M> inline void fold(Point& p, bool crossing, u16 season) {
    if (crossing && !(season & 1)) {
        if constexpr (M == Method::scalar) scalar_fold(p, season);
        else compact_fold<M>(p, season);
    }
}

// A save stops after phase 4. Re-open against the independently pinned opening,
// validating prepared second-half rows without applying their growth early.
template<Method M, bool Verify>
inline bool phase4(Live& live, const Inputs& in, const Slots<Point>& opening) {
    const Stamp& s = in.expected;
    const unsigned dst = 1 - s.bank;
    for (unsigned i = 0; i < s.count && (in.ready & (1u << i)); ++i) {
        Point p = opening[i];
        const u8 key = in.names[i].key;
        const Effect e = prepare(p, in.actions[i], 0, in.crossing, s.season);
        if (key < 128) fold<M>(p, in.crossing, s.season);
        if constexpr (Verify) {
            if (!live.matches(dst, i, key, p) || !(live.effects[dst][i] == e)) return false;
        } else {
            live.set(dst, i, key, p);
            live.effects[dst][i] = e;
        }
    }
    if constexpr (!Verify) {
        write<2>(&live.seasonal.wheel[0], in.selected);
        write<2>(&live.seasonal.wheel[2], in.ready);
        live.suspended = 1;
    }
    return true;
}

// The entire closing pass is exclusive. No callback, observable intermediate
// wheel, allocation or failure after admission. Vetoes index frozen order IDs.
template<Method M>
inline void phase12(Live& live, const Inputs& in, const Slots<Point>& opening, const Slots<u8>& veto) {
    Stamp next_stamp = in.expected;
    next_stamp.bank ^= 1;
    const unsigned dst = next_stamp.bank;
    for (unsigned i = 0; i < next_stamp.count; ++i) {
        const u8 key = in.names[i].key;
        const auto& a = in.actions[i];
        const bool use_private = (in.ready & (1u << i)) && !veto[i];
        if (use_private && key < 128 && !a.stock) continue;
        Point p = use_private ? live.get(dst, i, key) : opening[i];
        Effect& e = live.effects[dst][i];
        if (!use_private) e = prepare(p, a, veto[i], in.crossing, next_stamp.season);
        if (!use_private || key >= 128) fold<M>(p, in.crossing, next_stamp.season);
        if (a.stock) {
            // No routes, all territory limits equal capacity. Settle accepted stock last.
            e.paid = std::min(a.stock, capacity - p.total[0]);
            next_stamp.balance -= e.paid;
            p.total[0] += e.paid;
            write<3>(&p.row[6], read<3>(&p.row[6]) + e.paid);
        }
        live.set(dst, i, key, p);
    }
    ++next_stamp.generation;
    next_stamp.due += 100u * in.crossing;
    next_stamp.season += in.crossing;
    live.seasonal.wheel = wheel(next_stamp, 0, 0);
    live.stamp = next_stamp;
    live.suspended = 0;
}
} // namespace detail

template<Method M>
bool suspend(Checkpoint& save, const Inputs& in, const Slots<Point>& opening) {
    if (&save.frozen == &in || !detail::admit(save.live, in, opening, false, {})) return false;
    save.frozen = in;
    return detail::phase4<M, false>(save.live, in, opening);
}
template<Method M>
bool resume(Checkpoint& save, const Inputs& in, const Slots<Point>& opening, const Slots<u8>& veto) {
    Live& live = save.live;
    if (&save.frozen == &in || !(save.frozen == in) ||
        !detail::admit(live, in, opening, true, veto) ||
        !detail::phase4<M, true>(live, in, opening)) return false;
    detail::phase12<M>(live, in, opening, veto);
    return true;
}
template<Method M>
bool cycle(Live& live, const Inputs& in, const Slots<Point>& opening, const Slots<u8>& veto) {
    if (!detail::admit(live, in, opening, false, veto)) return false;
    detail::phase4<M, false>(live, in, opening);
    detail::phase12<M>(live, in, opening, veto);
    return true;
}

// Read-only forecast of an authorized, autonomous span. Every live crossing
// still uses the two-phase transaction above, including a repeated steady bloom.
struct Survey {
    Point end;
    u32 sum_ceilings;
    u16 first_success, first_extinction, successes;
    bool operator==(const Survey& rhs) const {
        return end == rhs.end && sum_ceilings == rhs.sum_ceilings && first_success == rhs.first_success &&
               first_extinction == rhs.first_extinction && successes == rhs.successes;
    }
};
struct Projection {
    Slots<Survey> row;
    u64 generation, due;
    u32 evaluations;
    u16 season;
};

// For this synchronized recipe only. growth_checks proves 19 + 6 changing
// blooms at most on the longest branch. One more certifies the steady tail.
inline u32 survey_limit(u16 season, u32 steps) {
    const u32 leading = steps && (season & 1);
    const u32 rest = steps - leading;
    return leading + std::min(26u, rest / 2 + rest % 2);
}

template<bool Tail>
bool forecast(const Live& state, const Inputs& in, const Slots<Point>& opening,
              u32 steps, u64 first_blocked_second, Projection& out) {
    const Stamp& s = in.expected;
    if (!in.crossing || !detail::validate(state, in, opening, false, {}, steps, steps) ||
        (steps && s.due + 100u * (steps - 1) >= first_blocked_second)) return false;
    for (unsigned i = 0; i < s.count; ++i) {
        const auto& a = in.actions[i];
        if (a.count || a.stock || a.disturbed) return false;
    }
    out = {};
    out.generation = s.generation + steps;
    out.season = u16(s.season + steps);
    out.due = s.due + steps * 100u;
    for (unsigned i = 0; i < s.count; ++i) {
        Survey& report = out.row[i];
        Point& p = report.end;
        p = opening[i];
        for (u32 t = 1; t <= steps; ++t) {
            const Four before = p.total;
            const u16 ordinal = u16(s.season + t - 1);
            const Effect e = detail::prepare(p, {}, 0, true, ordinal);
            detail::fold<Method::single>(p, true, ordinal);
            ++out.evaluations;
            if (before[1] && !p.total[1]) report.first_extinction = u16(t);
            if (e.ceiling) {
                if (!report.first_success) report.first_success = u16(t);
                ++report.successes;
                report.sum_ceilings += e.ceiling;
            }
            if constexpr (Tail) {
                if (!(ordinal & 1) && t < steps) {
                    // The following non-bloom takes the second step in the same
                    // direction. Producers gain only when already above threshold.
                    const u8 saturated = p.total[0] >= 4 * Q ? 2 : 0;
                    const u32 rest = steps - t;
                    if (before == p.total) {
                        // No young remain after an unchanged bloom. The same
                        // adults fix all later decisions, with alternating flags.
                        if (e.ceiling) {
                            report.successes += u16(rest / 2);
                            report.sum_ceilings += e.ceiling * (rest / 2);
                        }
                        p.row[39] = u8(saturated | ((rest & 1) ? 0 : p.row[39] & 128));
                        write<2>(&p.row[40], out.season);
                        break;
                    }
                    p.row[39] = saturated;
                    ++t;
                    write<2>(&p.row[40], s.season + t);
                }
            }
        }
    }
    return true;
}
} // namespace orchard
