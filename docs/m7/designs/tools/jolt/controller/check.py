#!/usr/bin/env python3
"""Compare pinned M6 and a static capsule-box substitution, offline on macOS arm64."""
import argparse
import csv
import hashlib
import os
from pathlib import Path
import platform
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
PIN = 'a73ae4fcc6ec799488fe037bdacd6dceb476742e'
REFERENCE = '54cc424c34614f99d5347649d3c2a4033cb9d45f53ffe338d625f1abd3e8473f'


def summarize(data):
    if hashlib.sha256(data).hexdigest() != REFERENCE:
        raise SystemExit('Replay counts differ from the macOS arm64 reference.')
    records = list(csv.DictReader(data.decode('ascii').splitlines()))
    with (HERE.parent / 'poses.csv').open(encoding='ascii', newline='') as stream:
        corpus = [(row['name'], row['ticks']) for row in csv.DictReader(stream)]
    if len(records) != 52 or [(row['name'], row['ticks']) for row in records] != corpus:
        raise SystemExit('Replay names or lengths disagree with the M6 pose census.')
    totals = {k: sum(int(row[k]) for row in records) for k in records[0] if k != 'name'}
    print('replays=52', ' '.join(f'{k}={v}' for k, v in totals.items()))
    print('reused_misses=', totals['reused'] - totals['reused_hits'], sep='')
    print('replays_with_reuse=', sum(int(row['reused']) > 0 for row in records), sep='')
    for label, rows in (
        ('all', records),
        ('ward-whole-walk', [r for r in records if r['name'] == 'ward-whole-walk']),
        ('without-ward-whole-walk', [r for r in records if r['name'] != 'ward-whole-walk']),
        ('nav-chase', [r for r in records if r['name'] == 'nav-chase']),
        ('zero-reuse', [r for r in records if r['reused'] == '0']),
    ):
        eligible = sum(int(row['casts']) for row in rows)
        reused = sum(int(row['reused']) for row in rows)
        print(f'{label} {reused}/{eligible} ({reused / eligible:.2%})')


def patch(path, changes):
    source = path.read_text()
    for old, new in changes:
        if source.count(old) != 1:
            raise ValueError(f'{path} expected a single occurrence of {old!r}')
        source = source.replace(old, new)
    path.write_text(source)


def instrument(root):
    src = root / 'crates/sapphire_physics/src'
    (src / 'probe.rs').write_bytes((HERE / 'probe.rs').read_bytes())
    (src / 'compat.rs').write_text((HERE.parent / 'sharp/compat.rs').read_text()
                                   + (HERE / 'leaf.rs').read_text())
    patch(src / 'lib.rs', [('mod query;', 'mod query;\npub mod probe;\n#[allow(dead_code)] mod compat;')])
    body = 'narrow::sweep(&target, &body.parry_pose, &core, start, direction, reach, separating_passes)'
    static = 'entry.sweep(mover, start, direction, best, separating_passes, &mut count)'
    patch(src / 'query.rs', [
        ('use std::cell::Cell;', 'use std::cell::Cell;\nuse crate::probe;'),
        ('let box_at_start = mover.aabb(start);',
         'probe::start(start, direction, max_distance, separating_passes);\n'
         'let box_at_start = mover.aabb(start);'),
        (static, 'probe::sweep(entry, mover, start, direction, best, separating_passes, || ' + static + ')'),
        (body, 'probe::visit(HitTarget::Body(body.id), reach, ' + body + ')'),
        ('tests.get());\n        best\n', 'tests.get());\n        probe::winner(best);\n        best\n'),
        ('let area = mover.aabb(at);', 'probe::depth(at);\n        let area = mover.aabb(at);'),
        ('|target: HitTarget, contact: Option<Contact>| {',
         '|target: HitTarget, contact: Option<Contact>| {\n            probe::consider(target, contact);'),
        ('consider(target, narrow::contact(&convex.core(), &entry.pose, &core, at, 0.0));',
         'consider(target, probe::contact(entry, mover, at, || '
         'narrow::contact(&convex.core(), &entry.pose, &core, at, 0.0)));'),
        ('tests);\n        deepest\n', 'tests);\n        probe::deepest(deepest);\n        deepest\n'),
    ])
    patch(src / 'mover.rs', [('Ok(outcome)', 'crate::probe::moved(id, &outcome);\n        Ok(outcome)')])


def build(root):
    libs = root / 'target/debug'
    args = ['rustc', '+1.99.0', '--edition', '2024', '-L', f'dependency={libs / "deps"}']
    cargo = ['cargo', '+1.99.0', 'build', '--frozen', '--lib', '-j2', '--target-dir', root / 'target']
    for name in ('sapphire_core', 'sapphire_gameplay', 'sapphire_math', 'sapphire_physics',
                 'sapphire_replay', 'sapphire_time'):
        cargo.extend(['-p', name])
        args.extend(['--extern', f'{name}={libs / ("lib" + name + ".rlib")}'])
    subprocess.run(cargo, cwd=root, check=True)
    subprocess.run([*args, HERE / 'main.rs', '-o', root / 'run'], cwd=root, check=True)


def run(repo, root):
    tar = root / 'source.tar'
    subprocess.run(['git', '--no-replace-objects', '-C', repo, 'archive', '--format=tar', '-o', tar,
                    PIN, 'Cargo.toml', 'Cargo.lock', '.cargo', 'crates', 'apps', 'game', 'xtask', 'tools',
                    'content', 'platform', 'tests/replays'], check=True,
                   env=dict(os.environ, GIT_NO_LAZY_FETCH='1'))
    subprocess.run(['tar', '-xf', tar, '-C', root], check=True)
    subprocess.run([sys.executable, '-ISB', HERE.parent / 'poses.py', '--inputs', root / 'tests/replays'],
                   check=True, stdout=subprocess.DEVNULL)
    instrument(root)
    build(root)
    return subprocess.run([root / 'run'], cwd=root, check=True, stdout=subprocess.PIPE).stdout


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument('engine', nargs='?', type=Path, help='local Git repo for a fresh native check')
    args = parser.parse_args(argv)
    reference = (HERE / 'reference.csv').read_bytes()
    summarize(reference)
    if args.engine is None:
        return
    if sys.platform != 'darwin' or platform.machine() != 'arm64':
        raise SystemExit('Expected native macOS arm64.')
    with tempfile.TemporaryDirectory(prefix='m6-controller-') as tmp:
        if run(args.engine.resolve(), Path(tmp).resolve()) != reference:
            raise SystemExit('New replay counts differ from the ARM64 reference.')
        print('Fresh differential matched all replay rows.')


if __name__ == '__main__':
    main()
