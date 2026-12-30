# A table among the code, which its symbol calls data, in an image that still has its symbols: `llvm-objdump` prints it
# as bytes and not as instructions. What `table.bin` was made from:
#
#   clang --target=x86_64-linux-gnu -c table.s -o table.o
#   ld.lld table.o --build-id=sha1 -z noseparate-code -o table.bin
.text
.globl _start
.type _start,@function
_start: ret
.size _start,.-_start
.type table,@object
table: .long 0x06060606,0x06060606
.size table,.-table
.globl sim_step
.type sim_step,@function
sim_step:
 vfmadd231ss %xmm1,%xmm2,%xmm0
 ret
.size sim_step,.-sim_step
