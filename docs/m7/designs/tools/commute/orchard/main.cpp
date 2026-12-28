#include "controls.hpp"
#include <charconv>
#include <iostream>
#include <string_view>

static commute::u32 number(std::string_view arg) {
    commute::u32 value = 0;
    const char* end = arg.data() + arg.size();
    const auto result = std::from_chars(arg.data(), end, value);
    commute::require(result.ec == std::errc{} && result.ptr == end, "expected unsigned integer");
    return value;
}

int main(int argc, char** argv) {
    using namespace commute;
    std::ios_base::sync_with_stdio(false);
    try {
        if (argc <= 1) {
            paired();
            adverse();
            recovery_controls();
            std::cout << "M7 orchard: 24192 paired crossings, 196608 raw cut, day-5 ceilings 4/0.\n";
        } else if (argc == 5 && std::string_view(argv[1]) == "plan") {
            const auto offer = plan(number(argv[2]), number(argv[3]), number(argv[4]));
            if (!offer) std::cout << "unreachable\n";
            else std::cout << "first_bloom=" << offer->first_bloom
                           << " exact_raw=" << offer->dose.exact
                           << " safe_raw=" << offer->dose.safe
                           << " nodes=" << offer->dose.nodes << '\n';
        } else {
            const std::string_view mode(argv[1]);
            require(argc == 2 && (mode == "protect" || mode == "cut"), "expected protect, cut or plan AT TARGET CEILING");
            Orchard trial;
            for (u32 n = 1; n <= length; ++n) {
                const auto row = encode(trial.step(n == 1 ? sale : 0, n == 1 && mode == "protect"));
                std::cout.write(reinterpret_cast<const char*>(row.data()), row.size());
            }
        }
        std::cout.flush();
        require(bool(std::cout), "output failed");
    } catch (const std::exception& e) {
        std::cerr << e.what() << '\n';
        return 1;
    }
}
