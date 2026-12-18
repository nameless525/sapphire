"""Rebuild the warrior solver's geometry in memory and check it, or write a new archive with --output."""

import argparse
import json
from pathlib import Path
import struct

from guard_clearance import np, rest_frames
from pose import qrot

CONTENT = Path(__file__).resolve().parents[2] / 'content'
RIG = CONTENT / 'combat/enemy/warrior.glb'
BLADE = CONTENT / 'third_party/kaykit_skeletons/assets/Skeleton_Blade.gltf'
ARCHIVE = Path(__file__).with_name('guard-cuff-sdf.npz')
ORIGIN = np.array([-.312, -.296, -.136])
STEP = .008
SHAPE = (79, 89, 35)


def accessor(doc, data, index):
    """Only the dense, single-buffer accessors in the warrior and blade sources."""
    field = doc['accessors'][index]
    view = doc['bufferViews'][field['bufferView']]
    if 'sparse' in field or field.get('normalized') or view.get('buffer', 0) != 0:
        raise ValueError('Expected one dense, unnormalized geometry buffer')
    width = {'SCALAR': 1, 'VEC3': 3, 'VEC4': 4}[field['type']]
    dtype = np.dtype({5126: '<f4', 5123: '<u2', 5125: '<u4', 5121: 'u1'}[field['componentType']])
    return np.ndarray((field['count'], width), dtype=dtype, buffer=data,
                      offset=view.get('byteOffset', 0) + field.get('byteOffset', 0),
                      strides=(view.get('byteStride', width * dtype.itemsize), dtype.itemsize))


def packed(positions):
    """Reproduce the cooked unorm16 position stream and its nine-decimal model-space dump."""
    points = np.asarray(positions, dtype=np.float32)
    lo = points.min(axis=0)
    span = points.max(axis=0) - lo
    if not np.isfinite(points).all() or not (span > 0).all():
        raise ValueError('Expected finite 3D geometry for the warrior and blade')
    # Rust f32::round rounds half-way cases away from zero.
    codes = np.floor(((points - lo) / span * 65535).astype(float) + .5).astype(np.float32)
    return (lo + codes / 65535 * span).astype(float).round(9)


def arm_samples(path):
    data = path.read_bytes()
    size = struct.unpack_from('<I', data, 12)[0]
    doc = json.loads(data[20:20 + size])
    binary = data[28 + size:]
    frames = rest_frames(doc['nodes'])
    bounds = []
    arm = None
    for node in doc['nodes']:
        if 'mesh' not in node:
            continue
        primitive, = doc['meshes'][node['mesh']]['primitives']
        points = accessor(doc, binary, primitive['attributes']['POSITION'])
        if node['name'] == 'Skeleton_Warrior_ArmRight':
            arm = primitive
            palette = [doc['nodes'][i]['name'] for i in doc['skins'][node['skin']]['joints']]
        if 'skin' not in node:
            # The rigid helmet is attached to the head. It contributes to the mesh's bounds.
            center, rotation = frames[node['name']]
            points = np.array([qrot(rotation, p) for p in points * node.get('scale', [1, 1, 1])]) + center
        bounds.append(points)
    if arm is None:
        raise ValueError('Cannot find Skeleton_Warrior_ArmRight')
    points = accessor(doc, binary, arm['attributes']['POSITION'])
    positions = packed(np.vstack([points, *bounds]))[:len(points)]
    joints = accessor(doc, binary, arm['attributes']['JOINTS_0'])
    weights = accessor(doc, binary, arm['attributes']['WEIGHTS_0'])

    def weight(name):
        return np.where(joints == palette.index(name), weights, 0).sum(axis=1)

    hand = positions[weight('hand.r') > .8] - frames['wrist.r'][0]
    upper, lower = weight('upperarm.r'), weight('lowerarm.r')
    triangles = accessor(doc, binary, arm['indices']).reshape(-1, 3)
    # Exclude the wrist seam. Retain only triangles fully supported by this bone pair.
    on_cuff = (lower > .5) & np.isclose(upper + lower, 1.0)
    cuff = triangles[on_cuff[triangles].all(axis=1)]
    if not len(cuff) or not len(hand):
        raise ValueError('The warrior rig needs both a right forearm cuff and rigid hand samples')

    # Pack two normalized influences to bytes before interpolating the weighted local offsets.
    a = np.rint(upper[:, None] * 255).astype(float) / 255
    b = 1 - a
    vertices = np.column_stack(((positions - frames['upperarm.r'][0]) * a, a,
                                (positions - frames['lowerarm.r'][0]) * b, b))
    thirds = np.array([[i, j, 3 - i - j] for i in range(4) for j in range(4 - i)]) / 3
    samples = (thirds @ vertices[cuff]).reshape(-1, 8)
    _, rows = np.unique(samples.round(9), axis=0, return_index=True)
    samples = samples[rows]
    return dict(hand=hand, offset5=samples[:, :3], weight5=samples[:, 3],
                offset6=samples[:, 4:7], weight6=samples[:, 7])


def blade_samples(path):
    doc = json.loads(path.read_text(encoding='utf-8'))
    if doc['buffers'][0]['uri'] != path.with_suffix('.bin').name:
        raise ValueError('Expected the binary alongside the blade glTF')
    raw = path.with_suffix('.bin').read_bytes()
    mesh, = doc['meshes']
    primitive, = mesh['primitives']
    vertices = packed(accessor(doc, raw, primitive['attributes']['POSITION']))
    triangles = accessor(doc, raw, primitive['indices']).reshape(-1, 3)

    # Weld UV seams, then take the largest connected component, the hilt and crossguard.
    _, welded = np.unique(vertices, axis=0, return_inverse=True)
    faces = welded.reshape(-1)[triangles]
    unseen = np.ones(len(faces), dtype=bool)
    components = []
    while unseen.any():
        group = np.unique(faces[np.flatnonzero(unseen)[0]])
        while True:
            connected = np.isin(faces, group).any(axis=1)
            enlarged = np.unique(faces[connected])
            if len(enlarged) == len(group):
                break
            group = enlarged
        unseen[connected] = False
        components.append(triangles[connected])
    triangles = max(components, key=len)
    corners = welded.reshape(-1)[triangles]
    edges = np.concatenate([corners[:, [0, 1]], corners[:, [1, 2]], corners[:, [2, 0]]])
    directed = np.unique(edges, axis=0)
    if len(directed) != len(edges) or not np.array_equal(directed, np.unique(edges[:, ::-1], axis=0)):
        raise ValueError('Expected a closed, consistently wound guard')
    guard = vertices[triangles]
    if (guard.min(axis=(0, 1)) >= 0).any() or (guard.max(axis=(0, 1)) <= 0).any():
        raise ValueError('The largest blade component no longer encloses the grip')
    if (guard < ORIGIN + .024).any() or (guard > ORIGIN + STEP * (np.array(SHAPE) - 1) - .024).any():
        raise ValueError('Expand the guard field to retain its 24 mm outside margin')
    return vertices, guard


def distance_field(guard):
    """Closest point on every triangle, with signs from the winding along +X."""
    x, y, z = [start + np.arange(count) * STEP for start, count in zip(ORIGIN, SHAPE)]
    grid = np.stack(np.meshgrid(x, y, z, indexing='ij'), axis=-1).reshape(-1, 3)
    yy, zz = np.meshgrid(y, z, indexing='ij')
    winding = np.zeros(SHAPE, dtype=int)
    nearest = np.full(len(grid), np.inf)
    for a, b, c in guard:
        u, v = b - a, c - a
        normal = np.cross(u, v)
        if not np.any(normal):
            raise ValueError('A guard triangle collapsed during position packing')
        det = normal[0]
        if det:
            s = ((yy - a[1]) * v[2] - (zz - a[2]) * v[1]) / det
            t = ((zz - a[2]) * u[1] - (yy - a[1]) * u[2]) / det
            hits = (s >= 0) & (t >= 0) & (s + t <= 1)
            crossing = a[0] + u[0] * s[hits] + v[0] * t[hits]
            winding[:, hits] += (x[:, None] < crossing) * int(np.sign(det))

        # A point farther from the triangle's box than the best hit cannot improve it.
        lo = np.minimum(np.minimum(a, b), c)
        hi = np.maximum(np.maximum(a, b), c)
        candidates = np.ones(len(grid), dtype=bool)
        for axis in range(3):
            candidates &= (grid[:, axis] >= lo[axis] - nearest) & (grid[:, axis] <= hi[axis] + nearest)
        points = grid[candidates]
        normal /= np.linalg.norm(normal)
        distance = np.abs(np.einsum('ij,j->i', points - a, normal))
        interior = np.ones(len(points), dtype=bool)
        edge_squared = np.full(len(points), np.inf)
        for start, stop in ((a, b), (b, c), (c, a)):
            edge = stop - start
            delta = points - start
            interior &= np.einsum('ij,j->i', delta, np.cross(normal, edge)) >= 0
            along = np.clip(np.einsum('ij,j->i', delta, edge) / (edge @ edge), 0, 1)
            gap = delta - along[:, None] * edge
            edge_squared = np.minimum(edge_squared, np.einsum('ij,ij->i', gap, gap))
        hit = np.where(interior, distance, np.sqrt(edge_squared))
        nearest[candidates] = np.minimum(nearest[candidates], hit)
    table = nearest.reshape(SHAPE)
    table[winding != 0] *= -1
    return table.astype(np.float32)


def rebuild():
    blade, guard = blade_samples(BLADE)
    return dict(origin=ORIGIN, step=np.asarray(STEP), table=distance_field(guard),
                blade=blade, **arm_samples(RIG))


def check(rebuilt):
    with np.load(ARCHIVE, allow_pickle=False) as held:
        if set(held.files) != set(rebuilt):
            raise ValueError(f'{ARCHIVE.name} needs the same fields as the geometry builder')
        for name, values in rebuilt.items():
            expected = held[name]
            if values.shape != expected.shape or values.dtype != expected.dtype:
                raise ValueError(f'{ARCHIVE.name}: stale {name} layout, run guard_geometry.py --help')
            if name in ('blade', 'hand'):
                # The floor solver takes a minimum. Vertex reorder at cook time is immaterial.
                values = values[np.lexsort(values.T)]
                expected = expected[np.lexsort(expected.T)]
            np.testing.assert_allclose(values, expected, rtol=0, atol=1e-12, equal_nan=False,
                                       err_msg=f'{ARCHIVE.name}: stale {name} samples')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, help='write a new archive for review, refusing to overwrite')
    args = parser.parse_args()
    rebuilt = rebuild()
    if args.output:
        with args.output.open('xb') as file:
            np.savez_compressed(file, **rebuilt)
    else:
        check(rebuilt)


if __name__ == '__main__':
    main()
