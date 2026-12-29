/* Calls inlined into a function side by side, one inside another, and two that leave no code (`fence`), in a PDB.
   What `inlined.exe` and `inlined.pdb` were made from:

     clang --target=x86_64-pc-windows-msvc -O2 -g -gcodeview -gno-codeview-command-line -fno-ident \
       -fdebug-compilation-dir=. -c inlined.c -o inlined.obj
     lld-link inlined.obj /nodefaultlib /entry:start /subsystem:console /debug /Brepro '/pdbsourcepath:c:\src' \
       /pdbaltpath:inlined.pdb /out:inlined.exe */
#define INLINED static inline __attribute__((always_inline))

INLINED float root(float x) {
    return x * x * 3.0f;
}

INLINED void fence(void) {
    __asm__ volatile("" ::: "memory");
}

INLINED float mix(float x) {
    float y = root(x);
    fence();
    return y * 5.0f;
}

INLINED float last(float x) {
    return x / 7.0f;
}

__attribute__((noinline)) float outer(float x) {
    float y = mix(x) + 1.0f;
    float z = last(y);
    fence();
    return z - 1.0f;
}

int _fltused;

float start(void) {
    return outer(2.0f);
}
