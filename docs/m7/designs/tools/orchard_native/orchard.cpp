// Binary differential driver for test_m7_orchard_native.py. All integers are little-endian.
#include "benchmark.hpp"
#include <iostream>
#include <string>

namespace orchard::test {
template<std::size_t N> void receive(std::array<u8, N>& dst) {
    if (!std::cin.read(reinterpret_cast<char*>(dst.data()), N)) throw std::runtime_error("short input");
}
template<unsigned N> auto number() {
    std::array<u8, N> b;
    receive(b);
    return read<N>(b.data());
}
template<std::size_t N> void emit(const std::array<u8, N>& src) {
    std::cout.write(reinterpret_cast<const char*>(src.data()), N);
}
template<unsigned N> void emit(u64 x) {
    std::array<u8, N> b;
    write<N>(b.data(), x);
    emit(b);
}
void emit_point(const Point& p) {
    for (u32 x : p.total) emit<4>(x);
    emit(p.row);
}
Case parse_case(Installed& installed) {
    Case c{};
    Inputs& in = c.in;
    in.expected = {number<8>(), number<8>(), number<8>(), number<4>(), number<2>(), number<1>(), number<1>()};
    in.selected = number<2>();
    in.ready = number<2>();
    in.crossing = number<1>();
    require(in.expected.count <= max_slots, "excess slots");
    for (unsigned i = 0; i < in.expected.count; ++i) {
        in.names[i] = {number<2>(), number<1>()};
        for (auto& x : c.opening[i].total) x = number<4>();
        receive(c.opening[i].row);
        receive(installed.total[i]);
        receive(installed.young[i]);
        auto& a = in.actions[i];
        a.stock = number<4>();
        a.count = number<1>();
        a.disturbed = number<1>();
        c.veto[i] = number<1>();
        require(a.count <= 2, "excess claims");
        for (unsigned j = 0; j < a.count; ++j)
            a.debits[j] = {number<8>(), number<4>(), number<1>(), number<1>()};
    }
    return c;
}
void emit_cut(const Case& c, const Live& l) {
    const Stamp& s = l.stamp;
    emit<8>(s.generation);
    emit<8>(s.revision);
    emit<8>(s.due);
    emit<4>(s.balance);
    emit<2>(s.season);
    emit<1>(s.bank);
    emit<1>(s.count);
    emit(l.seasonal.wheel);
    const unsigned dst = 1 - c.in.expected.bank;
    for (unsigned i = 0; i < s.count; ++i) {
        if (l.suspended && !(c.in.ready & (1u << i))) continue;
        const u8 key = c.in.names[i].key;
        emit_point(l.get(dst, i, key));
        emit(l.mass.total(dst)[key]);
        emit(l.mass.young(dst)[key]);
        auto& e = l.effects[dst][i];
        for (u32 value : e.taken) emit<4>(value);
        emit<4>(e.paid);
        emit<1>(e.ceiling);
    }
}
void compare(bool survey) {
    const u32 count = number<4>();
    require(count > 0 && count <= 4096, "case count");
    for (unsigned test = 0; test < count; ++test) {
        Installed installed{};
        const Case c = parse_case(installed);
        const u32 steps = survey ? u32(number<4>()) : 0;
        const u64 barrier = survey ? number<8>() : 0;
        if (test + 1 == count) require(std::cin.peek() == EOF, "trailing input");
        if (!survey) {
            Live staged{}, closed{};
            check_cycle(c, staged, closed, &installed);
            emit_cut(c, staged);
            emit_cut(c, closed);
        } else {
            for (auto v : c.veto) require(!v, "unbound veto");
            Projection out{};
            check_forecast(c, steps, barrier, out, &installed);
            emit<8>(out.generation);
            emit<8>(out.due);
            emit<2>(out.season);
            emit<4>(out.evaluations);
            for (unsigned i = 0; i < c.in.expected.count; ++i) {
                const auto& r = out.row[i];
                emit_point(r.end);
                emit<4>(r.sum_ceilings);
                emit<2>(r.first_success);
                emit<2>(r.first_extinction);
                emit<2>(r.successes);
            }
        }
    }
}
} // namespace orchard::test

int main(int argc, char** argv) {
    using namespace orchard;
    using namespace orchard::test;
    std::ios_base::sync_with_stdio(false);
    std::cin.tie(nullptr);
    try {
        const std::string mode = argc == 2 ? argv[1] : "";
        if (mode == "--check") {
            checks();
            std::cout << "D44 checked 1572867 growth cases and both banks. Bounds 20 23 6.\n";
        } else if (mode == "--cuts" || mode == "--forecasts") {
            compare(mode == "--forecasts");
        } else if (mode == "--growth") {
            for (u32 x = 0; x <= capacity; ++x)
                for (int r = -1; r <= 1; ++r) emit<4>(detail::next(x, r));
        } else if (mode == "--bench") {
            checks();
            benchmark();
        } else throw std::runtime_error("expected --check, --cuts, --forecasts, --growth or --bench");
        std::cout.flush();
        require(bool(std::cout), "output error");
    } catch (const std::exception& e) {
        std::cerr << e.what() << '\n';
        return 1;
    }
}
