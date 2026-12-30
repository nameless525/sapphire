// Included ahead of every file under GCC. Jolt asks for GCC 12, and Steam Linux Runtime 3.0's SDK, which builds the
// Linux package, compiles with GCC 10. All that Jolt uses and GCC 10 lacks on x86-64 is `__builtin_bit_cast`, which
// came with GCC 11. Any other compiler leaves this alone.
#pragma once

#if defined(__GNUC__) && !defined(__clang__) && __GNUC__ < 11

#include <type_traits>

namespace sapphire_gcc10
{
	// Not `constexpr`, so a constant that `bit_cast` can't make fails to compile.
	inline void not_a_constant() { }

	template <class To, class From>
	__attribute__((always_inline)) inline constexpr To bit_cast(const From &from)
	{
		static_assert(sizeof(To) == sizeof(From));
		static_assert(std::is_trivially_copyable_v<To> && std::is_trivially_copyable_v<From>);
		if (__builtin_is_constant_evaluated())
		{
			// Jolt's one constant, `DVec3::cTrue`: a double with every bit set.
			if constexpr (std::is_same_v<To, double> && std::is_same_v<From, unsigned long>)
				if (from == ~0ul)
					return -__builtin_nan("0x7ffffffffffff");
			not_a_constant();
		}
		To to { };
		__builtin_memcpy(&to, &from, sizeof(To));
		return to;
	}
}

#define __builtin_bit_cast(To, from) ::sapphire_gcc10::bit_cast<To>(from)

#endif
