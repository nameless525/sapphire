// One D44 habitat on the commute calendar. Only a phase-12 close yields a record.
#pragma once
#include "../../orchard_native/checks.hpp"

namespace commute {
using namespace orchard;
using test::require;

constexpr Name plot{1, 128}; // Slot 0 is staged in the second half, folded on close.
constexpr u64 day = 86400, epoch = 49708 * day, interval = 100;
constexpr u32 length = 28 * day / interval, job = (4 * day + 1500) / interval;
constexpr u32 sale = 3 * Q, last_season = std::numeric_limits<u16>::max();
static_assert(epoch == 4294771200ULL && length == 24192 && job == 3471);

struct Close {
    Point point;
    u64 at, next;
    u16 season;
    Effect effect;

    bool pollinated() const { return (point.row[39] & 128) != 0; }
    // This is a time-specific public opportunity. No inventory field exists here.
    bool work(u64 now) const { return at <= now && now < next && pollinated(); }
};

using Record = std::array<u8, 83>;
inline Record encode(const Close& c) {
    Record bytes{};
    std::copy(c.point.row.begin(), c.point.row.end(), bytes.begin());
    for (unsigned i = 0; i < 4; ++i) write<4>(&bytes[44 + 4 * i], c.point.total[i]);
    write<8>(&bytes[60], c.at);
    write<8>(&bytes[68], c.next);
    write<2>(&bytes[76], c.season);
    write<4>(&bytes[78], c.effect.taken[0]);
    bytes[82] = c.effect.ceiling;
    return bytes;
}

inline test::Case founding(u32 funds) {
    test::Case owner{};
    auto& in = owner.in;
    in.expected = {0, 1, epoch + interval, funds, 0, 0, 1};
    in.names[0] = plot;
    in.ready = in.selected = in.crossing = 1;
    Point& p = owner.opening[0];
    write<2>(&p.row[36], plot.realm);
    p.row[38] = plot.key;
    p.row[39] = 1; // Verge.
    pack(p, 0, {0, 0, 6 * Q, 0});
    pack(p, 1, {0, 0, 3 * Q, 0});
    return owner;
}

// Single writer. The caller supplies one immutable command per opening.
// The owner retains the exact opening separately from the private checkpoint.
template<Method M>
struct Trial {
    test::Case owner;
    Checkpoint save;

    explicit Trial(u32 funds = 0) : owner(founding(funds)), save{test::initial(owner), {}} {}

    void stage(u32 order, u32 stock = 0) {
        auto in = owner.in;
        auto& a = in.actions[0];
        a = {};
        if (order) {
            a.count = 1;
            a.debits[0] = {in.expected.revision, order, 0, FA};
        }
        a.stock = stock;
        require(suspend<M>(save, in, owner.opening), "phase 4 denied");
        owner.in = in;
        const Live& bank = save.live;
        const Stamp& s = in.expected;
        require(bank.suspended && bank.stamp == s && bank.matches(s.bank, 0, plot.key, owner.opening[0]) &&
                bank.seasonal.wheel == wheel(s, 1, 1), "phase 4 exposed private changes");
    }

    Close commit(bool withdraw) {
        auto& in = owner.in;
        require(resume<M>(save, in, owner.opening, {u8(withdraw)}), "phase 12 denied");
        Live& bank = save.live;
        const Stamp& s = bank.stamp;
        Close c{bank.get(s.bank, 0, plot.key), in.expected.due, read<8>(&bank.seasonal.wheel[8]),
                s.season, bank.effects[s.bank][0]};
        const u64 n = in.expected.generation + 1;
        const auto& a = in.actions[0];
        const auto& e = c.effect;
        require(!bank.suspended && s.generation == n && s.season == n && s.bank == (n & 1) &&
                s.revision == n && s.count == 1 && c.at == epoch + interval * n &&
                s.due == c.next && c.next == c.at + interval && bank.seasonal.wheel == wheel(s, 0, 0) &&
                valid_point(c.point, plot, 0, s.season) && bank.matches(s.bank, 0, plot.key, c.point),
                "invalid committed row or clock");
        require((!e.taken[0] || (a.count && !withdraw && e.taken[0] == a.debits[0].amount)) &&
                !e.taken[1] && e.paid <= a.stock && u64(s.balance) + e.paid == in.expected.balance &&
                e.ceiling <= 4 && c.pollinated() == (e.ceiling != 0) && ((n & 1) || !c.pollinated()),
                "invalid committed effect");
        // Freeze the next owner revision only after successful publication.
        ++bank.stamp.revision;
        in.expected = bank.stamp;
        in.actions[0] = {};
        owner.opening[0] = c.point;
        return c;
    }

    Close step(u32 order = 0, bool withdraw = false, u32 stock = 0) {
        stage(order, stock);
        return commit(withdraw);
    }
};

using Orchard = Trial<Method::single>;
using Scalar = Trial<Method::scalar>;
} // namespace commute
