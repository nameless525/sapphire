"""Reproduce the unsigned D20 / S38 Android split alignment counterexample."""
import argparse
import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile
from zipfile import ZIP_STORED, ZipFile, ZipInfo


PAGE = 16384
BASE = "assets/base.spack"
CAMPAIGN = "assets/campaign.spack"
LIB = "lib/arm64-v8a/libgame_app.so"
SIZES = {BASE: 8388608, CAMPAIGN: 65536, LIB: 65536}
MODULE = {BASE: 16384, CAMPAIGN: 8421376, LIB: 8503296}
SPLITS = {
    f"splits/base-{kind}{suffix}.apk": expected
    for kind, expected in (("master", {BASE: 760, CAMPAIGN: 8389420}),
                           ("arm64_v8a", {LIB: PAGE}))
    for suffix in ("", "_2")
}
# Preserve the one-line XML. aapt2 encodes source lines in the compiled manifest.
MANIFEST = ('<manifest xmlns:android="http://schemas.android.com/apk/res/android" '
            'package="org.example.zipcheck" android:versionCode="1" android:versionName="1">'
            '<uses-sdk android:minSdkVersion="29" android:targetSdkVersion="36"/>'
            '<application android:hasCode="false" android:extractNativeLibs="false"/></manifest>')


def build_module(proto, module):
    with ZipFile(proto) as resources, module.open("xb") as raw, ZipFile(raw, "w") as archive:
        archive.writestr("manifest/AndroidManifest.xml", resources.read("AndroidManifest.xml"))
        archive.writestr("resources.pb", resources.read("resources.pb"))
        for name, size in SIZES.items():
            info = ZipInfo(name)
            # Fixed header + ASCII name + four-byte extra-field tag and length.
            pad = -(raw.tell() + 30 + len(name) + 4) % PAGE
            info.extra = struct.pack("<HH", 0xFFDE, pad) + bytes(pad)
            archive.writestr(info, bytes(size))


def inspect(path, expected):
    """Measure data starts from local headers. Central extra fields can differ."""
    offsets = {}
    with path.open("rb") as raw, ZipFile(raw) as archive:
        for info in archive.infolist():
            name = info.filename
            if not name.endswith((".spack", ".so")):
                continue
            if name not in expected or name in offsets:
                raise ValueError(f"{path.name} unexpected or duplicate {name}")
            raw.seek(info.header_offset)
            magic, method, n, extra = struct.unpack("<4s4xH16xHH", raw.read(30))
            if magic != b"PK\x03\x04" or raw.read(n) != name.encode("ascii"):
                raise ValueError(f"{name} invalid local header")
            if method != ZIP_STORED or info.compress_type != ZIP_STORED:
                raise ValueError(f"{name} must be STORED")
            offsets[name] = raw.tell() + extra
            if (info.file_size != SIZES[name] or info.compress_size != SIZES[name]
                    or archive.read(info) != bytes(SIZES[name])):
                raise ValueError(f"{name} payload changed")
    if offsets != expected:
        raise ValueError(f"{path.name} measured {offsets}, expected {expected}")
    return offsets


def bundletool_args(jar, classpath):
    if jar:
        return ["-jar", str(jar.resolve(strict=True))]
    paths = [Path(p).resolve(strict=True) for p in classpath.split(os.pathsep)]
    if any(not p.is_file() or p.suffix != ".jar" or os.pathsep in str(p) for p in paths):
        raise ValueError("classpath requires an explicit list of jar files")
    return ["-cp", os.pathsep.join(map(str, paths)),
            "com.android.tools.build.bundletool.BundleToolMain"]


def probe(root, sdk, java, args):
    tools = sdk / "build-tools" / "36.0.0"
    exe = ".exe" if os.name == "nt" else ""
    aapt = tools / ("aapt2" + exe)
    # No inherited Android profile, debug keystore, classpath or JVM options.
    env = {k: os.environ[k] for k in ("PATH", "SystemRoot") if k in os.environ}
    env.update(dict.fromkeys(("HOME", "USERPROFILE", "TMPDIR", "TEMP", "TMP"), str(root)))
    env.update(ANDROID_HOME=str(sdk), ANDROID_USER_HOME=str(root / ".android"))

    def run(*cmd):
        result = subprocess.run(cmd, cwd=root, env=env, text=True, stdout=subprocess.PIPE)
        if result.returncode:
            raise SystemExit(f"{Path(cmd[0]).name} failed ({result.returncode})\n{result.stdout}")
        return result.stdout.strip()

    bundle = [java, f"-Djava.io.tmpdir={root}", f"-Duser.home={root}", *args]
    version = run(*bundle, "version")
    if version != "1.18.3":
        raise ValueError(f"expected bundletool 1.18.3, found {version}")
    (root / "AndroidManifest.xml").write_text(MANIFEST, encoding="utf-8")
    run(aapt, "link", "--proto-format", "-I", sdk / "platforms/android-36/android.jar",
        "--manifest", "AndroidManifest.xml", "-o", "proto.apk")
    build_module(root / "proto.apk", root / "base.zip")
    report = {"base.zip": inspect(root / "base.zip", MODULE)}
    config = {"compression": {"uncompressedGlob": ["**.spack"]},
              "optimizations": {"uncompressNativeLibraries": {
                  "enabled": True, "alignment": "PAGE_ALIGNMENT_16K"}}}
    (root / "config.json").write_text(json.dumps(config), encoding="utf-8")
    run(*bundle, "build-bundle", "--modules=base.zip", "--config=config.json", "--output=app.aab")
    run(*bundle, "validate", "--bundle=app.aab")
    run(*bundle, "build-apks", "--bundle=app.aab", f"--aapt2={aapt}", "--output=device.apks")
    with ZipFile(root / "device.apks") as apks:
        if sorted(n for n in apks.namelist() if n.endswith(".apk")) != sorted(SPLITS):
            raise ValueError("expected two master and two arm64 split APKs")
        for name, expected in SPLITS.items():
            path = root / Path(name).name
            path.write_bytes(apks.read(name))
            run(tools / ("zipalign" + exe), "-c", "-P", "16", "4", path)
            report[path.name] = inspect(path, expected)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sdk", type=Path, required=True, help="SDK with Android 36 and Build Tools 36.0.0")
    parser.add_argument("--java", type=Path, required=True, help="Java 17 executable")
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--bundletool-jar", type=Path, help="standalone bundletool 1.18.3 JAR")
    group.add_argument("--classpath", help="explicit bundletool 1.18.3 runtime JAR list")
    args = parser.parse_args()
    launch = bundletool_args(args.bundletool_jar, args.classpath)
    with tempfile.TemporaryDirectory(prefix="m7-splits-") as tmp:
        report = probe(Path(tmp).resolve(), args.sdk.resolve(), args.java.resolve(), launch)
    print("Unsigned fixture, bundletool 1.18.3. All four APKs passed zipalign -c -P 16 4.")
    print("Archive  STORED member  identical bytes  offset  offset % 16384")
    for archive, entries in report.items():
        for name, offset in entries.items():
            print(archive, name, SIZES[name], offset, offset % PAGE)


if __name__ == "__main__":
    main()
