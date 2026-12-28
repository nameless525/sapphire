"""Emit the three D19 synthetic screens for transfer/src/bin/hud.rs on stdout.

Each record contains a mapped range, the diagnostic target and the final XZ
atlas. This generator only supplies test bytes. It grants no runtime lease.
"""
from hashlib import sha256
from pathlib import Path
import sys

if __package__:
    from . import test_m7_ui_direct as direct
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_ui_direct as direct


FIXTURES = (
    "830edba5622e8242efa9b2c351da5cb35000bcdeb03cf90c52f8124cb0d85696",
    "8c67659857a51f0c49e3e1d62f8aadae3b7d27d36d6e7e9f9750309a5a32e921",
    "b05929019d6abef934f8dedb84370d0b0da3135992e64d61b049b6a8d5a563d0",
)
WIDTH = 64 * 24
HEIGHT = 35 * 25


def fixture(index):
    ui = direct.ui
    original, expanded, masks, source = direct.compact.cook(index)
    ring = source[:direct.SIZE]
    if sha256(ring).hexdigest() != direct.DIRECT[index]:
        raise ValueError("changed mapped range")
    # The reference is the original three-run atlas, independent of the
    # candidate's post-pass copy rectangles and its relocated buffer spans.
    atlas = bytearray(original[:ui.IMAGE])
    for start in (ui.STREAM, 2*ui.STREAM):
        ui.ui.refill(atlas, masks[start:start+ui.STREAM], ui.STREAM)
    if sha256(atlas).hexdigest() != direct.paid.FINAL[index]:
        raise ValueError("changed final atlas")

    # Rows 0..23 of each cell hold four independently clamped neighbors.
    # Leave these rows blank for the synthetic 200 widgets and one book.
    pins = b"".join(ui.ui.mask(k) for k in range(2000, 2035))
    taps = ui.taps(pins+masks)
    output = bytearray(WIDTH*HEIGHT*4)
    for page, (base, count) in enumerate(zip(ui.BASES, (903, 667, 666))):
        for local in range(count):
            q = base+local
            cell = (q//64*25*WIDTH+q%64*24)*4
            if q >= 201:
                first = (q-201)*24*24*4
                for y in range(24):
                    start = first+96*y
                    off = cell+WIDTH*4*y
                    output[off:off+96] = taps[start:start+96]

            # Row 24 checks all six little-endian words, then one 16-byte
            # lane from this page and theme. Only payload A changed at cook.
            off = cell+24*4*WIDTH
            a = ui.RECORDS+q*24
            output[off:off+24] = original[a:a+12]+expanded[a+12:a+16]+original[a+16:a+24]
            if local < 644:
                b = 908544+page*10496+local*16
                output[off+24:off+40] = original[b:b+16]
            if page == 0 and local < 128:
                b = len(original)-2048+local*16
                output[off+40:off+56] = original[b:b+16]

    data = ring+output+atlas
    if len(data) != 6704128 or sha256(data).hexdigest() != FIXTURES[index]:
        raise ValueError("changed diagnostic fixture")
    return data


if __name__ == "__main__":
    for i in range(len(FIXTURES)):
        sys.stdout.buffer.write(fixture(i))
