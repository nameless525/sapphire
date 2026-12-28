#include "probe.h"

using namespace probe;

int main(int argc, char** argv)
{
    setLuauFlagsDefault();
    Probe probe;
    auto& example = probe.example;
    std::string shard = argc == 2 ? argv[1] : "";
    const bool v5 = shard.rfind("v5_", 0) == 0;
    example.mode = v5 ? shard.substr(3) : shard;
    const bool known = example.mode == "sim" || example.mode == "stage";
    if (!known && !(v5 && (example.mode == "cook" || example.mode == "test")))
    {
        std::cerr << "usage: type_probe sim|stage|v5_sim|v5_stage|v5_cook|v5_test < trusted.luau\n";
        return 2;
    }
    std::ostringstream text;
    text << std::cin.rdbuf();
    example.source = text.str();
    const std::string header = "--!strict\n--@" + example.mode + "\n";
    if (example.source.find('\0') != std::string::npos || example.source.rfind(header, 0) != 0)
    {
        std::cerr << "expected --!strict and --@" << example.mode << " header, LF text without NUL\n";
        return 2;
    }

    // The generated v5 files repeat their shared types, so load only the one in use.
    if (v5)
    {
        probe.loadLibrary(v5Library(example.mode == "stage"));
        probe.loadShard(example.mode, PROBE_DIR "/" + shard + ".d.luau", shard + ".d.luau");
    }
    else
        for (std::string mode : {"sim", "stage"})
        {
            std::string file = mode + ".d.luau";
            probe.loadShard(mode, PROBE_DIR "/" + file, file);
        }
    auto& frontend = probe.frontend;
    freeze(frontend.globals.globalTypes);

    auto result = frontend.check("example");
    for (const auto& error : result.errors)
        report("example", error.location, toString(error));
    return result.errors.empty() ? 0 : 1;
}
