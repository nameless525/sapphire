# ML one-shot frame probe

The [arm64 run](arm64.txt) uses Apple clang 17 and the cached C sources from `zstd-sys 2.1.2+zstd.1.5.7`. Run from this directory on macOS or Linux with a C11 compiler and one matching Cargo source tree. The temporary executable stays outside the checkout.

```sh
set -eu
set -- "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/zstd-sys-2.1.2+zstd.1.5.7/zstd/lib
test "$#" -eq 1
lib=$1
work=$(mktemp -d)
cc -std=c11 -O2 -I "$lib" -I "$lib/common" -DZSTD_DISABLE_ASM -DXXH_PRIVATE_API \
  -DZSTD_LIB_DEPRECATED=0 probe.c "$lib"/common/[!x]*.c "$lib"/compress/*.c \
  "$lib"/decompress/*.c "$lib"/dictBuilder/*.c -o "$work/probe"
"$work/probe"
```

- **Backing.** Synthetic level-3 dictionaries occupy the D20 slots at 33,024 and 49,408 in a read-only 64 KiB mapping. The probe checks both trained IDs, compares heap by-reference and static sizes, then retains both static tables while reusing one static decoder. All three static constructors reject a workspace one byte short. Keep the [lease](../test_m7_stream_leases.py) caps of 64 KiB each and 128 KiB respectively.
- **Cook.** The probe checks every positive source length through 65,250 against `ZSTD_compressBound`. At 65,251 the bound exceeds 64 KiB by one. Use 65,248 for a guaranteed four-byte-aligned cut. An actual 65,536-byte noise input overflows the slot. A separate hand-framed raw block plus final RLE block tests exactly 65,536 bytes on both sides.
- **Decode.** Check one exact frame, declared window, content length and ID. Reject a wrong selector, length mismatch, truncation and trailing data. Decode from a read-only gather slot into readable host memory, compare every byte, then copy into test staging at offset zero. Only that isolated copy zero-pads to four bytes. The unaligned lengths exercise the codec only. The lease still requires aligned decoded sizes.
- **Scope.** The encoder, training and readback are fixture costs. The C size queries exclude allocator rounding, stack, OS and driver costs. This checks one-shot decode only. Shipping Rust linkage, real dictionary hashes, authenticated pack reads, remount overlap, full memory traces, GPU copies and device timings remain unverified.
