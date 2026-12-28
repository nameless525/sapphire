#include "abi.h"
EXPORT i32 tick(i32 n, i32 rev) { if (n != 1 || HEAD->snap_rev != (u32)rev) return 0; BB[0]++; return 0; }
