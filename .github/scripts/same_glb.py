#!/usr/bin/env python3
"""Fail unless two glTF binaries hold the same thing, their floats within a rounding's reach.

Blender rounds a float's last bits differently on Linux and on a Mac, so an export can't be held to a file from
the other byte for byte. Integers, material IDs, names, counts and order must match exactly. Every number is read
as its accessor gives it, sparse ones filled in, so where the bytes lie doesn't matter.
"""

import json
import math
import struct
import sys

FORMATS = {5120: "b", 5121: "B", 5122: "h", 5123: "H", 5125: "I", 5126: "f"}
WIDTHS = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}
# How far apart two floats may lie, against the largest value of their vector or matrix, or against 1: a matrix's
# near-zero entries carry the error of its large ones. Linux and an M5 came out 1.2e-7 apart in positions and
# normals, and 2.4e-5 in bind matrices with entries over 100.
NEAR = 1e-6
# Where the bytes lie: what they say is compared instead.
LAYOUT = ("bufferView", "byteOffset", "sparse")


def close(one, other):
    """Whether two vectors, matrices or lone numbers are the same but for rounding."""
    reach = NEAR * max(1, *map(abs, one))
    return all(math.isclose(a, b, rel_tol=0, abs_tol=reach) for a, b in zip(one, other))


def read(path):
    """The document without its layout, and each accessor's elements with whether they must match exactly."""
    with open(path, "rb") as file:
        data = file.read()
    length = struct.unpack_from("<I", data, 12)[0]
    document = json.loads(data[20 : 20 + length])
    binary = 20 + length + 8
    if any("bufferView" in image for image in document.get("images", [])):
        sys.exit(f"{path}: embeds an image, which isn't compared")
    views = document.pop("bufferViews", [])
    document.pop("buffers", None)

    def numbers(where, count, component):
        view = views[where["bufferView"]]
        if "byteStride" in view:
            sys.exit(f"{path}: interleaves its data, which isn't read")
        start = binary + view.get("byteOffset", 0) + where.get("byteOffset", 0)
        return struct.unpack_from(f"<{count}{FORMATS[component]}", data, start)

    primitives = [primitive for mesh in document.get("meshes", []) for primitive in mesh["primitives"]]
    # Floats in the file, but the importer takes whole numbers alone.
    whole = {primitive["attributes"].get("_MATERIAL_ID") for primitive in primitives}
    accessors = []
    for number, accessor in enumerate(document.get("accessors", [])):
        component, width = accessor["componentType"], WIDTHS[accessor["type"]]
        size = accessor["count"] * width
        values = list(numbers(accessor, size, component)) if "bufferView" in accessor else [0] * size
        if sparse := accessor.get("sparse"):
            changed = numbers(sparse["values"], sparse["count"] * width, component)
            indices = numbers(sparse["indices"], sparse["count"], sparse["indices"]["componentType"])
            for place, index in enumerate(indices):
                values[index * width : (index + 1) * width] = changed[place * width : (place + 1) * width]
        elements = [tuple(values[at : at + width]) for at in range(0, size, width)]
        accessors.append((elements, component != 5126 or number in whole))
        for key in LAYOUT:
            accessor.pop(key, None)
    return document, accessors


def differences(one, other, path=""):
    """Each place where two parts of the documents differ."""
    if isinstance(one, dict) and isinstance(other, dict) and one.keys() == other.keys():
        for key in one:
            a, b = one[key], other[key]
            # A rotation and its negative turn the same way.
            if key == "rotation" and sum(x * y for x, y in zip(a, b)) < 0:
                b = [-x for x in b]
            yield from differences(a, b, f"{path}/{key}")
    elif isinstance(one, list) and isinstance(other, list) and len(one) == len(other):
        for index, (a, b) in enumerate(zip(one, other)):
            yield from differences(a, b, f"{path}/{index}")
    elif float in (type(one), type(other)) and {type(one), type(other)} <= {int, float}:
        if not close((one,), (other,)):
            yield f"{path}: {one} and {other}"
    elif one != other:
        yield f"{path}: {one} and {other}"


def compare(one, other):
    """What differs between two files, a line each."""
    (first, ours), (second, theirs) = read(one), read(other)
    found = list(differences(first, second))
    for index, ((a, exact), (b, _)) in enumerate(zip(ours, theirs)):
        apart = [(x, y) for x, y in zip(a, b) if not (x == y if exact else close(x, y))]
        if apart:
            found.append(f"accessor {index}: {len(apart)} of {len(a)} elements, first {apart[0][0]} and {apart[0][1]}")
    return found


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit("usage: same_glb.py <file> <file>")
    if found := compare(*sys.argv[1:]):
        print("\n".join(found[:40]))
        sys.exit(f"{sys.argv[1]} and {sys.argv[2]} differ in {len(found)} places")
    print(f"{sys.argv[1]} and {sys.argv[2]} hold the same")
