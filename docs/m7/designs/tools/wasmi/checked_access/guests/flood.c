#include "abi.h"
/* A 16 x 16 flood fill with a queue in scratch memory: many stores to computed addresses. */
static const u16 walls[16] = {0,0x0ff0,0x0810,0x0a50,0x0a50,0x0a50,0x0a10,0x0a10,0x0bf0,0x0800,0x0ffc,0,0x3ffc,0x2004,0x2ff4,0};
static u8 dist[256]; static u8 queue[256];
EXPORT i32 tick(i32 n, i32 rev) {
  (void)n; u32 head = 0, tail = 0, start = (u32)rev & 255; dist[start] = 1; queue[tail++] = (u8)start;
  while (head < tail && tail < 250) {
    u32 at = queue[head++], x = at & 15, y = at >> 4; u8 d = (u8)(dist[at] + 1);
    for (u32 k = 0; k < 4; k++) {
      u32 nx = x + (k == 0) - (k == 1), ny = y + (k == 2) - (k == 3);
      if (nx > 15 || ny > 15 || (walls[ny] >> nx & 1)) continue;
      u32 to = ny << 4 | nx; if (dist[to]) continue; dist[to] = d; queue[tail++] = (u8)to;
    }
  }
  BB[1] = (u8)tail; return 0;
}
