// Included ahead of every file under MSVC, which has no flag for this: `a * b + c` rounds twice, as everywhere else.
#pragma once
#pragma fp_contract(off)
