# A PE that calls a helper by its import's thunk, as code that isn't told where a function comes from does, and one
# function that jumps through the import's slot itself. What `thunk.exe` was made from:
#
#   printf 'LIBRARY ucrtbase.dll\nEXPORTS\nfmaf\n' > ucrt.def
#   lld-link /lib /def:ucrt.def /machine:x64 /out:ucrt.lib
#   clang --target=x86_64-pc-windows-msvc -c thunk.s -o thunk.obj
#   lld-link thunk.obj ucrt.lib /entry:entry /subsystem:console /nodefaultlib /debug /pdbaltpath:thunk.pdb \
#     /Brepro /out:thunk.exe
.text
.globl entry
entry:
 callq calls_it
 callq forwards
 retq
.p2align 4
.globl calls_it
calls_it:
 jmp fmaf
.p2align 4
.globl forwards
forwards:
 jmpq *__imp_fmaf(%rip)
