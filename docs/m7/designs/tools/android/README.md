# Android pack offsets after split generation

This optional [D20 experiment](../../subsystems/05-ux-studio-and-liveops/m7-d20-studio-editor-hotreload-hardening.md#installed-pack)
reproduces a case where every APK passes `zipalign -c -P 16 4` and both packs
still require bounded positional reads under the S38 policy.

From the repository root, use Python 3.9+, Java 17, Android SDK platform 36,
Build Tools 36.0.0 and a trusted local bundletool 1.18.3 installation.

```sh
python3 designs/tools/android/split_alignment.py \
  --sdk "$ANDROID_HOME" --java "$JAVA_HOME/bin/java" \
  --bundletool-jar "$BUNDLETOOL_ALL_JAR"
```

For a thin JAR, replace the last option with `--classpath "$BUNDLETOOL_CP"`.
Supply the reviewed bundletool and dependency JAR paths individually in that
variable, separated by `:` on Unix or `;` on Windows. The probe never scans a
cache or downloads tools. It uses a fresh temporary workspace and Android home,
with no signing key, installation or device connection. Run the local ZIP
controls alone with `python3 -B -m unittest designs.tools.test_m7_android`.

The probe pads the module, builds and validates an AAB, then inspects all four
unsigned APKs. Both master variants and both arm64 variants reproduced these
local data offsets with `uncompressedGlob = ["**.spack"]` and `PAGE_ALIGNMENT_16K`.

| Zero-filled member | Bytes | Module offset | APK offset | APK offset mod 16,384 |
|---|---:|---:|---:|---:|
| `base.spack` | 8,388,608 | 16,384 | 760 | 760 |
| `campaign.spack` | 65,536 | 8,421,376 | 8,389,420 | 812 |
| `libgame_app.so` | 65,536 | 8,503,296 | 16,384 | 0 |

All three members remained `STORED` and byte-identical. A changed split set,
payload, method, offset or failed alignment check stops the run. The exact
offsets depend on the fixture, including manifest formatting. The dummy library
has no ELF headers. S38 still requires installed descriptor ranges and lengths,
direct mapping and unaligned reads on 4 KiB and 16 KiB devices, and independent
store delivery evidence.
