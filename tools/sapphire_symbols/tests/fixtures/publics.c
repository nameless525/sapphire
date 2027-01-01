/* Names of assembly in a PDB that doesn't say they're functions, beside one it says is and data's. What `publics.exe`
   and `publics.pdb` were made from, with Apple's clang 17.0.0 and LLD 23.1.4:

     clang --target=x86_64-pc-windows-msvc -O2 -g -gcodeview -gno-codeview-command-line -fno-ident \
       -fdebug-compilation-dir=. -c publics.c -o publics.obj
     lld-link publics.obj /nodefaultlib /entry:start /subsystem:console /debug /Brepro '/pdbsourcepath:c:\src' \
       /pdbaltpath:publics.pdb /out:publics.exe

   `a_label` is where `typed` is, and its name comes first in the PDB. */
int start(void) {
    return 1;
}

int in_data = 2;

__asm__(".text\n"
        ".p2align 4\n"
        ".globl by_hand\n"
        "by_hand: ret\n"
        ".p2align 4\n"
        ".globl a_label\n"
        "a_label:\n"
        ".def typed; .scl 2; .type 32; .endef\n"
        ".globl typed\n"
        "typed: ret\n"
        ".section .rdata,\"dr\"\n"
        ".globl in_rdata\n"
        "in_rdata: .long 3\n");
