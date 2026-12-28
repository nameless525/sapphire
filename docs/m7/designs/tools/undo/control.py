"""Generate trusted inputs, check native results against the scalar model, summarize batches."""
import argparse
import csv
import hashlib
import io
from pathlib import Path
import random
import statistics
import struct
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from test_m7_dirty_writer import RING, STRIPE, reference

U = struct.Struct('<I').pack
BATCH = 48
GROUPS = ('sparse4', 'sparse8', 'dense8', 'interleaved8', 'wrapped8', 'mixed9',
          'byte_map8', 'small_words8', 'reverted8')


def blob(data):
    return U(len(data)) + data


def trace(before, stores, tail):
    after = bytearray(before)
    ids = []
    valid = True
    for start, data in stores:
        stop = start + len(data)
        if stop > len(before):
            valid = False
            break
        if data:
            for key in range(start // STRIPE, (stop-1) // STRIPE + 1):
                if key not in ids:
                    ids.append(key)
            after[start:stop] = data
    swaps = 0
    for i in range(len(ids)):
        j = ids.index(min(ids[i:]))
        if j != i:
            ids[i], ids[j] = ids[j], ids[i]
            swaps += 1
    frame = reference(before, after) if valid else b''
    return (U(RING-tail) + U(len(ids)) + U(swaps) + blob(before) + blob(frame)
            + U(len(stores)) + b''.join(U(p) + blob(d) for p, d in stores))


def tests():
    rng = random.Random(25)
    yield trace(b'', [(0, b'')], 1)
    yield trace(b'abc', [(0, b'X'), (2, b'yz')], 18)
    yield trace(b'abc', [(0, b'X'), (0xffffffff, b'xx')], 21)
    # Each pair of modes tied at the shortest length, including raw ties.
    full, high, three = b'\xff'*4, b'\0\0\0\x80', b'\xff\xff\xff\0'
    ties = [b'\0\xff\xff\xff'*64 + full*64, full*124, three*48 + full*80, high*16,
            high*14 + b'\0\1\0\0' + b'\1\0\0\0'*5, three + full*3]
    for delta, winner in zip(ties, (0, 0, 0, 1, 1, 2)):
        delta = delta.ljust(STRIPE, b'\0')
        assert reference(bytes(STRIPE), delta)[21] >> 6 == winner
        yield trace(bytes(STRIPE), [(0, delta)], 57)
    # One-byte compaction gap, omitted zero, all modes, final partial stripe.
    mix = [full*128, b'\0\xff\xff\xff'*65 + full*63, full*128, bytes(512), high*128,
           full*4 + bytes(496), b'\1\0\0\0'*128, ties[5].ljust(512,b'\0'), b'\7']
    for count in (9, 18, 19):
        delta = b''.join((mix[:-1]*3)[:count-1] + mix[-1:])
        before = rng.randbytes(len(delta))
        after = bytes(a ^ b for a, b in zip(before,delta))
        stores = []
        for i in reversed(range(0, len(after), STRIPE)):
            stores.extend([(i,b'X'),(i,after[i:i+STRIPE])])
        for tail in (RING, 1, 18, 21, 277, 1053, 2055, 4679, 9345, 9861, 9879):
            yield trace(before, stores, tail)
        size = count * STRIPE
        yield trace(b'\xff'*size, [(0,bytes(size))], 213)
        yield trace(b'\xff'*(size+1), [(0,bytes(size-STRIPE)), (size-1,b'ab')], 67)
    # Probe the exact literal shortcut threshold and nearby word-mode winners.
    for same in range(9):
        yield trace(bytes(512), [(0, bytes(same) + b'\xff'*(512-same))], RING)
        yield trace(bytes(512), [(0, b'\0\xff\xff\xff'*same + b'\xff'*(512-4*same))], 9)
    for i in range(256):
        size = rng.randrange(1,20*STRIPE)
        before = rng.randbytes(size)
        stores = []
        for p in range(0, size, STRIPE):
            density = rng.random() if i % 9 else 0
            data = bytes(rng.randrange(256) if rng.random() < density else b
                         for b in before[p:p+STRIPE])
            stores.append((p,data))
        rng.shuffle(stores)
        yield trace(before, stores, rng.randrange(1,10241))


def bench(group):
    rng = random.Random(40 if group in ('wrapped8','interleaved8') else 40+GROUPS.index(group))
    for _ in range(BATCH):
        before = rng.randbytes(65536)
        keys = rng.sample(range(128),int(group[-1]))
        stores = []
        for j,k in enumerate(keys):
            base = k * STRIPE
            if group.startswith('sparse'):
                stores.append((base+4*rng.randrange(128),rng.randbytes(4)))
            elif group == 'dense8':
                stores.append((base,rng.randbytes(512)))
            elif group in ('byte_map8','small_words8'):
                lane = 3 if group == 'byte_map8' else 0
                block = bytearray(before[base:base+512])
                for p in range(lane, 512, 4):
                    block[p] ^= rng.randrange(1,256)
                stores.append((base, block))
            elif group == 'reverted8':
                stores.extend([(base,rng.randbytes(8)),(base,before[base:base+8])])
            elif group == 'mixed9':
                size = (512,128,8)[j%3]
                stores.append((base+rng.randrange(513-size),rng.randbytes(size)))
            else:
                for _ in range(8):
                    size = rng.choice((1,4,8,16))
                    stores.append((base+rng.randrange(513-size),rng.randbytes(size)))
        if group in ('interleaved8','wrapped8'):
            rng.shuffle(stores)
        split = rng.randrange(1,4096)
        linear = rng.randrange(10240,RING+1)
        yield trace(before, stores, split if group == 'wrapped8' else linear)


def summarize(text):
    rows = list(csv.reader(io.StringIO(text)))
    paths = (0, 512, 64, -64, 4)
    n_paths = len(paths)
    assert len(rows) == len(GROUPS)*40*n_paths
    print('group,layout,write_median_ns,write_p95_ns,restore_median_ns,'
          'ratio_to_disjoint,wins_over_disjoint,ratio_to_plain64,wins_over_plain64')
    for g,group in enumerate(GROUPS):
        write, restore = {}, {}
        for r in range(40):
            for i in range(n_paths):
                a,b,c,k,w,u = map(int, rows[(g*40+r)*n_paths+i])
                assert (a,b,c) == (g,r,i) and w > 0 and u >= 0
                assert k == paths[(r//2 + (n_paths-1-i if r%2 else i)) % n_paths]
                write.setdefault(k,[]).append(w/BATCH)
                restore.setdefault(k,[]).append(u/BATCH)
        def paired(k, baseline):
            ratios = [a / b for a, b in zip(write[k], write[baseline])]
            return round(statistics.median(ratios), 3), sum(x < 1 for x in ratios)

        for k in paths:
            assert len(write[k]) == 40
            print(group, k, round(statistics.median(write[k])), round(sorted(write[k])[37]),
                  round(statistics.median(restore[k])), *paired(k, 0), *paired(k, -64), sep=',')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary')
    parser.add_argument('--samples',type=Path,help='also run timings and save raw CSV')
    args = parser.parse_args()
    cases = list(tests())
    payload = U(len(cases)) + b''.join(cases)
    groups = GROUPS if args.samples else ()
    batches = {g: list(bench(g)) for g in groups}
    if args.samples:
        for a, b in zip(batches['wrapped8'], batches['interleaved8']):
            assert a[4:] == b[4:]  # only the physical ring start may differ
    payload += U(len(groups)) + b''.join(U(BATCH) + b''.join(batch) for batch in batches.values())
    print('Input SHA-256', hashlib.sha256(payload).hexdigest(), file=sys.stderr)
    result = subprocess.run([args.binary], input=payload, stdout=subprocess.PIPE, check=True)
    if args.samples:
        args.samples.write_bytes(b'group,round,order,scratch,write_batch_ns,restore_batch_ns\n' + result.stdout)
        summarize(result.stdout.decode())
