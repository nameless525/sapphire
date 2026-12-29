// Forced in ahead of every Luau source MSVC compiles (`/FI`, from build/precise_math.rs), and read by nothing else.
//
// Luau's luaconf.h turns `/fp:fast` on for MSVC round `%`, `//` and four of `math`'s builtins, so a script's
// numbers could differ on Windows alone. It's included here first, its `#pragma once` keeps it from coming again,
// and both macros are then nothing, as they are for every other compiler.
#pragma once

#if defined(_MSC_VER) && !defined(__clang__)

// A product and a sum round twice, whatever the flags say.
#pragma fp_contract(off)

// Only what takes the VM's headers finds it. The parser and the compiler don't, and never use the macros.
#if __has_include("luaconf.h")
#include "luaconf.h"

#if !defined(LUAU_FASTMATH_BEGIN) || !defined(LUAU_FASTMATH_END)
#error "this Luau asks for fast maths under other names: see third_party/mlua-sys/SOURCE.md"
#endif
#undef LUAU_FASTMATH_BEGIN
#undef LUAU_FASTMATH_END
#define LUAU_FASTMATH_BEGIN
#define LUAU_FASTMATH_END

// `mlua_sys::sapphire_luau_math_is_precise`: a build this header wasn't forced into has none. Only `sapphire_script`'s
// `arithmetic` test names it, so that's what doesn't link then: a package would.
extern "C"
{
extern __declspec(selectany) const int sapphire_luau_math_is_precise = 1;
}
#endif

#endif
