"""Reproduce borrowed reset only in a disposable, unmodified M6 export."""
from hashlib import sha256
from io import BytesIO
from pathlib import Path
import os
import tarfile

CHECKSUM = "7a7ae6b65bf54b7fdd4cf5b6f44f60862350ebf3fe3779b3a9cc005e7fa14f81"


def prepare_borrowed(source):
    """Require the pinned crate from Cargo's cache. Do not edit the cache."""
    cache = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")) / "registry/cache"
    for candidate in sorted(cache.glob("*/mlua-0.12.2.crate")):
        crate = candidate.read_bytes()
        if sha256(crate).hexdigest() == CHECKSUM:
            break
    else:
        raise ValueError("expected cached mlua-0.12.2.crate matching the pinned Cargo.lock")
    lib = source.parent / "mlua"
    lib.mkdir()
    with tarfile.open(fileobj=BytesIO(crate), mode="r:gz") as package:
        for entry in package:
            path = lib / Path(entry.name).relative_to("mlua-0.12.2")
            if not entry.isfile() or not path.resolve().is_relative_to(lib.resolve()):
                raise ValueError("unexpected mlua source member")
            path.parent.mkdir(parents=True, exist_ok=True)
            with package.extractfile(entry) as src, path.open("xb") as dst:
                dst.write(src.read())

    def replace(path, old, new, count=1):
        data = path.read_bytes()
        if data.count(old) != count:
            raise ValueError(f"unexpected borrowed-reset source in {path.name}")
        path.write_bytes(data.replace(old, new))

    sig = b"pub fn reset(&self, func: Function) -> Result<()> {"
    replace(lib / "src/thread.rs", sig, sig + b"""
        self.reset_ref(&func)
    }

    /// Same reset path, using an existing function handle without cloning it.
    pub fn reset_ref(&self, func: &Function) -> Result<()> {""")
    replace(source / "crates/sapphire_script/src/vm.rs", b"thread.reset(hook.clone())",
            b"thread.reset_ref(hook)", 2)
    replace(source / "crates/sapphire_script/src/vm.rs", b"self.thread.reset(condition.function.clone())",
            b"self.thread.reset_ref(&condition.function)", 2)
    # The transient lock changes only the verified dependency's source from
    # crates.io to the local patch. All other entries and versions stay fixed.
    name = b'name = "mlua"\nversion = "0.12.2"'
    locked = name + b'\nsource = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "' + CHECKSUM.encode() + b'"'
    replace(source / "Cargo.lock", locked, name)
    with (source / "Cargo.toml").open("ab") as out:
        out.write(b'\n[patch.crates-io]\nmlua = { path = "../mlua" }\n')
