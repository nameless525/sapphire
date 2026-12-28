#include "abi.h"
/* A quest line: 8 event kinds move 12 objectives, with counters, timers and rewards. */
typedef struct { u8 state, count, need, next; u32 due; } Obj;
static const u8 need[12] = {1,3,5,1,10,2,4,1,1,6,8,1};
static const u8 watch[12] = {0,1,2,3,1,4,5,6,7,2,3,0};
static const u32 reward[12] = {10,25,40,15,90,30,45,10,10,60,80,500};
static void finish(Obj* o, u32 i, Cmd* c, const Event* e) {
  o->state = 2; o->next = (u8)(i + 1); c->op = 0x52; c->flags = (u16)i; c->target = e->seq; c->a = e->subject; c->b = reward[i];
}
EXPORT i32 tick(i32 n, i32 rev) {
  Event ev[4]; Cmd out[8]; i32 count = 0; Obj* o = (Obj*)BB;
  if (n > 4) n = 4;
  Req r = { 192, (u32)n * sizeof(Event) }; abi_read_view(&r, 8, ev);
  for (i32 k = 0; k < n; k++) {
    const Event* e = &ev[k];
    switch (e->kind & 7) {
      case 0: o[0].due = (u32)rev + 3600; o[0].state = 1; break;
      case 3: if (e->args[0] < 0) { for (u32 i = 0; i < 12; i++) if (o[i].state == 1 && watch[i] == 3) o[i].count = 0; continue; } break;
      case 5: if (e->flags & 1) continue; break;
      case 6: if (e->args[1] > e->args[2]) { o[7].state = 3; continue; } break;
      default: break;
    }
    for (u32 i = 0; i < 12; i++) {
      if (o[i].state != 1 || watch[i] != (e->kind & 7)) continue;
      if (++o[i].count >= need[i] && count < 8) { finish(&o[i], i, &out[count++], e); if (i < 11) { o[i + 1].state = 1; o[i + 1].count = 0; o[i + 1].due = (u32)rev + 600; } }
    }
  }
  for (u32 i = 0; i < 12; i++) if (o[i].state == 1 && o[i].due && o[i].due < (u32)rev) o[i].state = 3;
  return count ? abi_emit_batch(out, count) : 0;
}
