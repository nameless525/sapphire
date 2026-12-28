#pragma once
// Offline diagnostic for trusted examples only. Never linked into the game.
#include <Luau/BuiltinDefinitions.h>
#include <Luau/BuiltinTypeFunctions.h>
#include <Luau/ConfigResolver.h>
#include <Luau/Flags.h>
#include <Luau/Frontend.h>
#include <Luau/ToString.h>

#include <cstdlib>
#include <fstream>
#include <iostream>
#include <map>
#include <set>
#include <sstream>
#include <string>

namespace probe
{
using namespace Luau;

// The driver assigns the environment. Neither names in the script nor its
// mode comment can select a file. FileResolver's default resolveModule denies imports.
struct Example final : FileResolver
{
    std::string mode;
    std::string source;

    std::optional<SourceCode> readSource(const ModuleName& name) override
    {
        if (name != "example")
            return std::nullopt;
        return SourceCode{source, SourceCode::Script};
    }

    std::optional<std::string> getEnvironmentForModule(const ModuleName& name) const override
    {
        if (name != "example")
            return std::nullopt;
        return mode;
    }
};

static void report(const std::string& file, Location location, const std::string& message)
{
    std::cerr << file << ':' << location.begin.line + 1 << ':' << location.begin.column + 1 << ": " << message << '\n';
}

static std::string readText(const std::string& file)
{
    std::ifstream input(file);
    std::ostringstream text;
    if (!(text << input.rdbuf()))
    {
        std::cerr << file << ": missing or empty file\n";
        std::exit(2);
    }
    return text.str();
}

// The value globals that open_v5_minimal_stdlib in ../luau_runner.cpp registers. An empty set is a function.
// test_m7_luau_v5_native.py compares these tables with the runner.
using Library = std::map<std::string, std::set<std::string>>;

inline Library v5Library(bool stage)
{
    Library names = {
        {"assert", {}}, {"error", {}}, {"ipairs", {}}, {"print", {}}, {"select", {}}, {"tonumber", {}}, {"tostring", {}},
        {"type", {}}, {"typeof", {}},
        {"bit32", {"band", "bnot", "bor", "btest", "bxor", "lshift", "rshift"}},
        {"buffer", {"copy", "create", "fill", "len", "readf32", "readf64", "readi32", "readu16", "readu32", "readu8",
            "writef32", "writef64", "writei32", "writeu16", "writeu32", "writeu8"}},
        {"math", {"abs", "ceil", "clamp", "floor", "huge", "lerp", "max", "min", "pi", "round", "sign", "sqrt"}},
        {"string", {"byte", "len", "sub"}},
        {"table", {"clear", "create", "freeze", "isfrozen"}},
        {"vector", {"create", "dot", "magnitude", "normalize", "one", "zero"}},
    };
    if (stage)
    {
        for (const char* name : {"next", "pairs", "pcall"})
            names[name] = {};
        names["math"].insert({"cos", "fmod", "sin"});
        names["string"].insert("format");
        names["utf8"] = {"char", "charpattern", "codepoint", "codes", "len", "offset"};
    }
    return names;
}

struct Probe
{
    Example example;
    NullConfigResolver configs;
    Frontend frontend{SolverMode::New, &example, &configs};

    Probe()
    {
        configs.defaultConfig.mode = Mode::Strict;
        // Register type constructors (including setmetatable), never value globals.
        auto& globals = frontend.globals;
        globals.builtinTypes->typeFunctions->addToScope(NotNull{&globals.globalTypes}, NotNull{globals.globalScope.get()});
    }

    // Adds the types of the listed value globals and removes every other one.
    void loadLibrary(const Library& names)
    {
        registerBuiltinGlobals(frontend, frontend.globals);
        auto& bindings = frontend.globals.globalScope->bindings;
        for (auto it = bindings.begin(); it != bindings.end();)
        {
            auto listed = names.find(it->first.c_str());
            if (listed == names.end())
            {
                it = bindings.erase(it);
                continue;
            }
            if (!listed->second.empty())
            {
                auto* library = getMutable<TableType>(follow(it->second.typeId));
                if (!library)
                {
                    std::cerr << listed->first << ": not a library table\n";
                    std::exit(2);
                }
                for (auto prop = library->props.begin(); prop != library->props.end();)
                    prop = listed->second.count(prop->first) ? std::next(prop) : library->props.erase(prop);
            }
            ++it;
        }
    }

    void loadShard(const std::string& mode, const std::string& path, const std::string& file)
    {
        auto shard = frontend.addEnvironment(mode);
        auto result = frontend.loadDefinitionFile(frontend.globals, shard, readText(path), file, false);
        for (const auto& error : result.parseResult.errors)
            report(file, error.getLocation(), error.getMessage());
        if (result.module)
            for (const auto& error : result.module->errors)
                report(file, error.location, toString(error));
        if (!result.success)
            std::exit(2);
    }
};
} // namespace probe
