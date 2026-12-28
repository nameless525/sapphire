typedef unsigned char u8; typedef unsigned short u16; typedef unsigned int u32; typedef unsigned long long u64; typedef int i32; typedef long long i64;
#define HOST(n) __attribute__((import_module("SAPPHIRE_MOD_HOST"), import_name(n)))
HOST("abi_read_view") void abi_read_view(const void* req, i32 len, void* out);
HOST("abi_emit_batch") i32 abi_emit_batch(const void* cmd, i32 count);
#define EXPORT __attribute__((export_name("sapphire_tick_batch")))
typedef struct { u64 tick, ev_mask; u32 bb_rev, fuel_grant; u16 cap, mod_id; u32 epoch, snap_rev, rsv; } Head;
#define HEAD ((const volatile Head*)0x1000)
#define BB ((u8*)0x1080)
typedef struct { u16 op, flags; u32 target; u64 a, b; } Cmd;   /* 24 B */
typedef struct { u16 kind, flags; u32 seq; u64 subject; i32 args[4]; } Event; /* 32 B */
typedef struct { u32 from, count; } Req;
