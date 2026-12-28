#include "abi.h"
/* A shop that follows demand: 16 goods, running mean and price in the blackboard, up to 4 price commands. */
typedef struct { u16 mean, price; } Good;
static const u16 floor_price[16] = {5,8,12,20,25,30,40,55,60,75,90,120,150,200,300,500};
typedef struct { u32 id; i32 stock, sold, want; } Row;
EXPORT i32 tick(i32 n, i32 rev) {
  (void)rev; if (!n) return 0;
  Good* g = (Good*)BB; Row rows[8]; Cmd out[4]; i32 count = 0;
  u32 half = (u32)(HEAD->tick & 1) * 8;
  Req r = { 192 + half * 16, sizeof rows }; abi_read_view(&r, 8, rows);
  for (u32 i = 0; i < 8; i++) {
    Good* it = &g[half + i]; Row* w = &rows[i];
    it->mean = (u16)((it->mean * 7 + (u32)w->want) >> 3);
    u32 p = floor_price[half + i] + ((it->mean * 16u) / (u32)((w->stock > 0 ? w->stock : 0) + 4));
    if (p > 60000) p = 60000;
    if (p != it->price && count < 4) {
      it->price = (u16)p; Cmd* c = &out[count++];
      c->op = 0x31; c->flags = 0; c->target = w->id; c->a = p; c->b = (u64)w->sold;
    }
  }
  return count ? abi_emit_batch(out, count) : 0;
}
