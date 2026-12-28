#include "abi.h"
/* An encounter director: weighted choice from a table, cooldowns, a budget and up to 3 spawns. */
typedef struct { u16 id, weight, cost, cool; } Pick;
static const Pick table[24] = {{1,40,2,60},{2,35,3,60},{3,30,3,90},{4,25,4,90},{5,20,5,120},{6,18,5,120},{7,16,6,150},{8,14,6,150},{9,12,7,180},{10,12,7,180},{11,10,8,210},{12,10,8,210},{13,8,9,240},{14,8,9,240},{15,6,10,300},{16,6,10,300},{17,5,12,360},{18,5,12,360},{19,4,14,420},{20,4,14,420},{21,3,16,600},{22,2,20,900},{23,1,30,1200},{24,1,40,1800}};
static inline i32 i16_ok(u16 now, u16 at) { return (short)(now - at) >= 0; }
typedef struct { u64 rng; i32 budget; u32 last; u16 ready[24]; } State;
static u32 next(State* s) { u64 x = s->rng | 1; x ^= x >> 12; x ^= x << 25; x ^= x >> 27; s->rng = x; return (u32)((x * 0x2545f4914f6cdd1dull) >> 32); }
EXPORT i32 tick(i32 n, i32 rev) {
  State* s = (State*)BB; Cmd out[3]; i32 count = 0; u16 now = (u16)((u32)rev / 6);
  if ((u32)rev - s->last < 30 && !n) return 0;
  s->last = (u32)rev; s->budget += 3; if (s->budget > 60) s->budget = 60;
  for (i32 tries = 0; tries < 3; tries++) {
    u32 total = 0; for (u32 i = 0; i < 24; i++) if ((i16_ok(now, s->ready[i])) && table[i].cost <= s->budget) total += table[i].weight;
    if (!total) break;
    u32 roll = next(s) % total;
    for (u32 i = 0; i < 24; i++) {
      if (!(i16_ok(now, s->ready[i])) || table[i].cost > s->budget) continue;
      if (roll < table[i].weight) {
        s->budget -= table[i].cost; s->ready[i] = (u16)(now + table[i].cool / 6);
        Cmd* c = &out[count++]; c->op = 0x71; c->flags = table[i].id; c->target = roll; c->a = next(s); c->b = (u64)(u32)rev; break;
      }
      roll -= table[i].weight;
    }
  }
  return count ? abi_emit_batch(out, count) : 0;
}
