# Data before a function, which a sweep through x86-64's code takes the function's first bytes for: `movabsq` has eight
# bytes of its own after the two at `blob_end`'s end, so `sim_step` is passed over. What `desync.bin` was made from:
#
#   clang --target=x86_64-linux-gnu -c desync.s -o desync.o
#   ld.lld desync.o --build-id=sha1 -z noseparate-code --strip-all -o desync.bin
.text
.globl _start
.type _start,@function
_start: ret
.size _start,.-_start
.globl blob_end
.type blob_end,@function
blob_end: ret
.byte 0x48,0xb8
.size blob_end,1
.globl sim_step
.type sim_step,@function
sim_step:
 vfmadd231ss %xmm1,%xmm2,%xmm0
 nop
 nop
 ret
.size sim_step,.-sim_step
