"""D41 §7 offline admission model. Real metadata I/O, synthetic masters and costs."""
from contextlib import contextmanager
from dataclasses import dataclass
try:
    import fcntl
except ImportError:  # pragma: no cover - non-POSIX fallback
    fcntl = None
try:
    import msvcrt
except ImportError:  # pragma: no cover - POSIX
    msvcrt = None
from hashlib import sha256
from itertools import zip_longest
import os
from pathlib import Path
from random import Random
from struct import Struct
import sys
from tempfile import TemporaryDirectory, TemporaryFile
import unittest

if not __package__ and sys.flags.isolated:
    sys.path.append(str(Path(__file__).resolve().parent))


MIB = 1 << 20
PAGE = 16 << 10
SHARED = (256 + 16 + 16) * MIB
LIMIT = 512 * MIB
DISK_LIMIT = 16 * MIB
MAX_JOBS = 4
# Locale, unit, line, recording variant, samples, labels, synthetic revision.
ROW = Struct(">2sBIBIHH")


def pages(size):
    return (size + PAGE - 1) // PAGE * PAGE


def reserve(samples, labels):
    if not (type(samples) is int and 0 < samples <= 300 * 48000
            and type(labels) is int and 0 < labels <= 1024):
        raise ValueError("unqualified extent")
    pcm = pages(4 * samples)
    frames = (samples + 959) // 960
    history = pages(2 * frames * (2 * labels + 1))
    return pcm, pcm + history + (32 + 8 + 8) * MIB


def reserve_streaming(samples, labels):
    """Canonical D41 streaming 16 kHz i16 + 24 MiB CTC + Q8.8 u16 32-frame Block-Viterbi."""
    if not (type(samples) is int and 0 < samples <= 300 * 48000
            and type(labels) is int and 0 < labels <= 1024):
        raise ValueError("unqualified extent")
    samples_16k = (samples + 2) // 3
    pcm = pages(2 * samples_16k)
    frames = (samples + 959) // 960
    checkpoints = (frames + 31) // 32
    # Checkpoint rows, a 32-row window at the 1,024-label limit and one u64 minimum per checkpoint.
    viterbi_q88 = pages(2 * checkpoints * (2 * labels + 1) + 131_136 + 8 * checkpoints)
    return pcm, pcm + viterbi_q88 + 24 * MIB


# D41 alignment, 20 ms frames. Costs are negative log probabilities in Q8.8.
UNREACHABLE = 0xFFFF
BLOCK = 32
WINDOW, STRIDE, CROP = 1500, 1000, 250  # 30 s, 20 s and 5 s


def windows(frames):
    """(start, keep_from, keep_to) per CTC window. The last one is padded with silence."""
    if type(frames) is not int or frames <= 0:
        raise ValueError("unqualified extent")
    count = 1 + max(0, frames - WINDOW + STRIDE - 1) // STRIDE
    return [(i * STRIDE, i * STRIDE + CROP if i else 0,
             (i + 1) * STRIDE + CROP if i < count - 1 else frames) for i in range(count)]


def quantize(cost):
    """Round one emission to Q8.8 first, so that a rebuilt row equals the original row."""
    return min(round(cost * 256), UNREACHABLE)


def _best(row, state, labels):
    """Best CTC predecessor of a state: stay, then one back, then over a blank."""
    choices = [state]
    if state:
        choices.append(state - 1)
    if state > 2 and state & 1 and labels[state >> 1] != labels[(state >> 1) - 1]:
        choices.append(state - 2)
    return min(choices, key=lambda s: (row[s] is None, row[s]))


def _advance(row, labels, emit):
    out = []
    for state in range(len(row)):
        cost, before = emit(state), row[_best(row, state, labels)]
        out.append(None if before is None or cost == UNREACHABLE else before + cost)
    return out


def _first(size, emit):
    return [emit(s) if s < 2 and emit(s) != UNREACHABLE else None for s in range(size)]


def _last(row):
    end = min((len(row) - 1, len(row) - 2), key=lambda s: (row[s] is None, row[s]))
    if row[end] is None:
        raise ValueError("no alignment")
    return end


def align_control(costs, labels):
    """Every row at full width. costs[frame][0] is the blank, then one column per label."""
    size = 2 * len(labels) + 1
    emit = [lambda s, c=c: c[1 + (s >> 1)] if s & 1 else c[0] for c in costs]
    rows = [_first(size, emit[0])]
    for frame in range(1, len(costs)):
        rows.append(_advance(rows[-1], labels, emit[frame]))
    path = [_last(rows[-1])]
    for row in rows[-2::-1]:
        path.append(_best(row, path[-1], labels))
    return path[::-1], rows[-1][path[0]]


def align_blocks(costs, labels):
    """Keep one u16 row for each 32 frames and rebuild one block at a time.

    The active row holds checked u32 Q24.8 totals. A stored row is relative to the
    checkpoint minimum, a u64. A path through a state that does not fit in u16 fails.
    """
    size = 2 * len(labels) + 1
    emit = [lambda s, c=c: c[1 + (s >> 1)] if s & 1 else c[0] for c in costs]
    stored = Struct(f"<{size}H")

    def pack(row, base):
        return stored.pack(*(UNREACHABLE if v is None else min(v - base, UNREACHABLE) for v in row))

    def unpack(data):
        return [None if v == UNREACHABLE else v for v in stored.unpack(data)]

    row, checkpoints = _first(size, emit[0]), []
    for frame in range(len(costs)):
        if frame:
            row = _advance(row, labels, emit[frame])
        live = [v for v in row if v is not None]
        if not live:
            raise ValueError("no alignment")
        if max(live) >= 1 << 32:
            raise OverflowError("Q24.8 total")
        if frame % BLOCK == 0:
            checkpoints.append((min(live), pack(row, min(live))))
    state = _last(row)
    total, path = row[state], [state]
    want = total  # exact total that the next visited state must have
    for block in range(len(checkpoints) - 1, -1, -1):
        first = block * BLOCK
        base, data = checkpoints[block]
        window = [data]
        for frame in range(first + 1, min(first + BLOCK, len(costs))):
            window.append(pack(_advance(unpack(window[-1]), labels, emit[frame]), 0))
        for i in range(len(window) - 1, -1, -1):
            values = unpack(window[i])
            if first + i + 1 < len(costs):
                state = _best(values, path[-1], labels)
                path.append(state)
            if values[state] is None or values[state] + base != want:
                raise ValueError("path needs a saturated state")
            want -= emit[first + i](state)
    if want or path[-1] > 1:
        raise ValueError("path needs a saturated state")
    bytes_used = len(checkpoints) * (stored.size + 8) + BLOCK * stored.size
    return path[::-1], total, bytes_used


@contextmanager
def _exclusive_commit_lock(directory):
    """Fail-closed cross-platform exclusive lock on the publish directory."""
    if fcntl is not None and hasattr(os, "O_RDONLY"):
        dir_fd = os.open(directory, os.O_RDONLY)
        try:
            fcntl.flock(dir_fd, fcntl.LOCK_EX)
            try:
                yield dir_fd
            finally:
                fcntl.flock(dir_fd, fcntl.LOCK_UN)
        finally:
            os.close(dir_fd)
        return
    if msvcrt is not None:
        # Keep .publish.lock persistent across commits (never unlink while waiters may hold/open it).
        lock_path = Path(directory) / ".publish.lock"
        fd = os.open(lock_path, os.O_CREAT | os.O_RDWR, 0o600)
        try:
            msvcrt.locking(fd, msvcrt.LK_LOCK, 1)
            try:
                yield None
            finally:
                os.lseek(fd, 0, os.SEEK_SET)
                msvcrt.locking(fd, msvcrt.LK_UNLCK, 1)
        finally:
            os.close(fd)
        return
    raise RuntimeError("no OS file lock")


@dataclass
class Peak:
    jobs: int = 0
    pcm: int = 0
    total: int = SHARED
    records: int = 0
    shards: int = 0


def root_digest(root):
    # Keep the old and replacement directories out of the importer's peak.
    # The serialized publisher compares both complete contents with one page.
    digest = sha256()
    page = bytearray(PAGE)
    with root.open("rb", buffering=0) as stream:
        while True:
            count = stream.readinto(page)
            if not count:
                return digest.digest()
            digest.update(memoryview(page)[:count])


def trial(root, approved, incoming, *, workers=4, cap=LIMIT, reopen=lambda row: row,
          reverse=True, disk=DISK_LIMIT, streaming=False):
    """One serialized publisher. Disk quota covers only fixture index and directory.

    The caller supplies a trusted ordered manifest including every required English
    recording for each approved utterance. Variant IDs can differ across locales.
    Check exact manifest coverage and require English in every represented unit.
    """
    if not (type(workers) is int and 1 <= workers <= MAX_JOBS
            and type(cap) is int and SHARED <= cap <= LIMIT
            and type(disk) is int and 0 < disk <= DISK_LIMIT):
        raise ValueError("pool")
    prior = root_digest(root)
    peak = Peak()
    with TemporaryDirectory(dir=root.parent) as tmp, TemporaryFile(dir=tmp) as index:
        previous = None
        units = english = 0  # Two 256-bit masks for the fixture's u8 unit IDs.
        for key, raw in zip_longest(approved, incoming):
            if raw is None or key is None:
                raise ValueError("coverage")
            if type(raw) not in (bytes, bytearray) or len(raw) != ROW.size:
                raise ValueError("invalid metadata extent")
            locale, unit, line, variant, samples, labels, _ = ROW.unpack(raw)
            if key != (locale, unit, line, variant) or (previous and key <= previous):
                raise ValueError("coverage or order")
            units |= 1 << unit
            if locale == b"en":
                english |= 1 << unit
            budget_fn = reserve_streaming if streaming else reserve
            if SHARED + budget_fn(samples, labels)[1] > cap:
                raise ValueError("cannot fit alone")
            if disk < ROW.size:
                raise OSError("index full")
            disk -= ROW.size
            index.write(raw)
            previous = key
        if previous is None:
            raise ValueError("empty manifest")
        if english != units:
            raise ValueError("missing English coverage")
        index.seek(0)
        stage = Path(tmp) / "release"
        with stage.open("wb") as output:
            locale = None
            shard = sha256()
            count = 0

            def seal():
                nonlocal disk
                if disk < shard.digest_size:
                    raise OSError("stage full")
                disk -= shard.digest_size
                output.write(shard.digest())
                peak.shards += 1

            pending = index.read(ROW.size)
            while pending:
                batch = []
                total, pcm = SHARED, 0
                while pending and len(batch) < workers:
                    if batch and pending[:2] != batch[0][:2]:
                        break  # Only one locale's alignment model is resident.
                    samples, labels = ROW.unpack(pending)[4:6]
                    decoded, cost = (reserve_streaming if streaming else reserve)(samples, labels)
                    if total + cost > cap:
                        break
                    total += cost
                    pcm += decoded
                    batch.append(pending)
                    pending = index.read(ROW.size)
                if not batch:
                    raise ValueError("no progress")
                peak.jobs = max(peak.jobs, len(batch))
                peak.pcm = max(peak.pcm, pcm)
                peak.total = max(peak.total, total)

                # Reserve the entire wave through ordered drain. Only descriptors
                # return from workers. Completion order never selects file order.
                ready = [None] * len(batch)
                order = range(len(batch))
                for slot in reversed(order) if reverse else order:
                    raw = reopen(batch[slot])
                    if raw != batch[slot]:
                        raise ValueError("master drift")
                    # The reader may reuse its scratch on the very next call.
                    ready[slot] = batch[slot]
                for raw in ready:
                    if count and (locale != raw[:2] or count == 4096):
                        seal()
                        shard, count = sha256(), 0
                    locale = raw[:2]
                    shard.update(raw)
                    count += 1
                    peak.records += 1
            seal()
            output.flush()
            os.fsync(output.fileno())
        # Serialize digest re-check, atomic replace, and parent directory fsync
        # under a fail-closed cross-platform exclusive lock to eliminate TOCTOU.
        with _exclusive_commit_lock(root.parent) as dir_fd:
            if root_digest(root) != prior:
                raise ValueError("stale generation")
            stage.replace(root)
            if dir_fd is not None:
                os.fsync(dir_fd)
    return peak


def keys(lines, locales=(b"en",)):
    for locale in locales:
        for line in range(1, lines + 1):
            yield locale, 1, line, line % 2


def masters(approved, samples=168000, labels=64):
    for key in approved:
        yield ROW.pack(*key, samples, labels, 1)


class VoiceImport(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name) / "current"
        self.root.write_bytes(b"prior")

    def test_four_locale_disk_cursor_reverse_completion(self):
        languages = (b"en", b"ja", b"ko", b"zh")
        result = trial(self.root, keys(170000, languages), masters(keys(170000, languages)))
        self.assertEqual(result, Peak(4, 2752512, 506265600, 680000, 168))
        self.assertEqual(680000 * 168000 * 4, 456960000000)
        # Independent serial oracle in D37 key order. Each locale ends with 2,064.
        with self.root.open("rb") as directory:
            for locale in languages:
                rows = masters(keys(170000, (locale,)))
                for length in [4096] * 41 + [2064]:
                    digest = sha256(b"".join(next(rows) for _ in range(length)))
                    self.assertEqual(directory.read(32), digest.digest())
            self.assertEqual(directory.read(), b"")

    def test_byte_and_job_limits_and_canonical_output(self):
        def run(**limits):
            return trial(self.root, keys(9), masters(keys(9)), **limits)
        self.assertEqual(run(workers=1, reverse=False).jobs, 1)
        serial = self.root.read_bytes()
        self.assertEqual(run().jobs, 4)
        self.assertEqual(self.root.read_bytes(), serial)
        exact = SHARED + 2 * 51068928
        self.assertEqual(run(cap=exact).jobs, 2)
        self.assertEqual(run(cap=exact - 1).jobs, 1)
        self.assertEqual(self.root.read_bytes(), serial)

    def test_strict_integer_controls(self):
        for name, invalid in (
            ("workers", (True, 0, 1.5, 2.0, 5)),
            ("cap", (True, SHARED - 1, float(LIMIT), LIMIT + 1)),
            ("disk", (True, 0, -1, 100.5, float("nan"), DISK_LIMIT + 1)),
        ):
            for value in invalid:
                with self.subTest(name=name, value=value), self.assertRaisesRegex(ValueError, "pool"):
                    trial(self.root, keys(1), masters(keys(1)), **{name: value})
        for samples, labels in ((True, 1), (1, False), (1.5, 1), (1, 2.0)):
            with self.assertRaisesRegex(ValueError, "extent"):
                reserve(samples, labels)
        self.assertEqual(self.root.read_bytes(), b"prior")

    def test_english_required_before_dispatch_per_install_unit(self):
        en = (b"en", 1, 1, 1)
        ja = (b"ja", 1, 1, 2)
        for approved in ((ja,), (en, ja, (b"ja", 2, 1, 1))):
            with self.assertRaisesRegex(ValueError, "English"):
                trial(self.root, approved, masters(approved), reopen=self.fail)
            self.assertEqual(self.root.read_bytes(), b"prior")
        with self.assertRaisesRegex(ValueError, "coverage"):
            trial(self.root, (en, ja), masters((ja,)))
        self.assertEqual(trial(self.root, (en, ja), masters((en, ja))).records, 2)

    def test_single_model_and_distinct_variants(self):
        approved = ((b"en", 1, 1, 1), (b"en", 1, 1, 2), (b"ja", 1, 1, 1))
        peak = trial(self.root, approved, masters(approved))
        self.assertEqual((peak.jobs, peak.records, peak.shards), (2, 3, 2))
        with self.assertRaisesRegex(ValueError, "coverage"):
            trial(self.root, approved, masters((approved[0], approved[0], approved[2])))

    def test_reused_reader_scratch_preserves_each_verified_row(self):
        scratch = bytearray(ROW.size)

        def reopen(row):
            scratch[:] = row
            return scratch

        expected = sha256(b"".join(masters(keys(9)))).digest()
        for reverse in (False, True):
            trial(self.root, keys(9), masters(keys(9)), reopen=reopen, reverse=reverse)
            self.assertEqual(self.root.read_bytes(), expected)

    def test_long_takes_keep_all_samples_and_alignment(self):
        def run(**options):
            return trial(self.root, keys(5), masters(keys(5), 14400000, 1024), **options)
        self.assertEqual(run(), Peak(1, 57606144, 471400448, 5, 1))
        self.assertEqual(run(cap=471400448).records, 5)
        prior = self.root.read_bytes()
        with self.assertRaisesRegex(ValueError, "alone"):
            run(cap=471400447)
        self.assertEqual(self.root.read_bytes(), prior)
        for samples, labels in ((0, 1), (14400001, 1), (1, 0), (1, 1025)):
            with self.assertRaisesRegex(ValueError, "extent"):
                trial(self.root, keys(1), masters(keys(1), samples, labels))
            self.assertEqual(self.root.read_bytes(), prior)

    def test_streaming_16khz_block_viterbi_four_300s_takes_fit_512mib(self):
        # D41 streaming 48->16 kHz i16 decimation (-83.3% PCM) + 30 s overlapped CTC
        # (24 MiB scratch) + 32-frame checkpointed Block-Viterbi (1.97 MiB <= 2.10 MiB) keeps all 4 x 300 s takes <= 512 MiB.
        d41 = (Path(__file__).resolve().parents[1] / "subsystems" / "05-ux-studio-and-liveops"
               / "m7-d41-aaa-studio-pipeline-debugger-accessibility.md").read_text(encoding="utf-8")
        pcm_legacy = 300 * 48000 * 4
        pcm_stream = 300 * 16000 * 2
        self.assertEqual((pcm_legacy, pcm_stream), (57_600_000, 9_600_000))
        self.assertAlmostEqual(1 - pcm_stream / pcm_legacy, 5 / 6, places=6)
        pcm_mib = round(pcm_stream / MIB, 2)
        self.assertEqual(pcm_mib, 9.16)
        worker_mib = 24.0 + pcm_mib + 2.10
        peak_4_workers = round(288.0 + 4 * worker_mib, 2)
        self.assertEqual(peak_4_workers, 429.04)
        self.assertLessEqual(peak_4_workers, 512.0)
        self.assertIn("429.04 MiB", d41)
        # InputRemapProfileCompact expanded 64 -> 160 overrides inside locked 2,048 B L5 budget.
        self.assertEqual(160 * 8 + 32 * 12 + 256 + 128, 2048)
        self.assertIn("160 × 8 B", d41)
        # Verify reserve_streaming u16 Q8.8 Block-Viterbi vs f32 binary MiB budget and end-to-end 4x300s trial().
        frames = (14_400_000 + 959) // 960
        checkpoints = (frames + 31) // 32
        self.assertEqual(131_136, 2 * BLOCK * (2 * 1024 + 1))
        exact_u16 = 2 * checkpoints * (2 * 1024 + 1) + 131_136 + 8 * checkpoints
        self.assertEqual((checkpoints, exact_u16), (469, 2_056_850))
        viterbi_u16 = pages(exact_u16)
        viterbi_f32 = pages(4 * checkpoints * (2 * 1024 + 1) + 131_136 + 8 * checkpoints)
        self.assertEqual(viterbi_u16, 2_064_384)  # 1.97 MiB binary vs 3.80 MiB f32
        self.assertEqual(viterbi_f32, 3_981_312)
        self.assertAlmostEqual(viterbi_u16 / MIB, 1.97, places=2)
        self.assertAlmostEqual(viterbi_f32 / MIB, 3.80, places=2)
        pcm_s, worker_s = reserve_streaming(14_400_000, 1024)
        self.assertEqual((pcm_s, worker_s), (9_601_024, 36_831_232))
        peak = trial(self.root, keys(5), masters(keys(5), 14_400_000, 1024), streaming=True)
        self.assertEqual(peak.jobs, 4)
        self.assertEqual(peak.total, SHARED + 4 * worker_s)
        self.assertEqual(peak.total, 449_314_816)  # 428.50 MiB <= 429.04 MiB <= 512 MiB
        self.assertAlmostEqual(peak.total / MIB, 428.50, places=2)
        self.assertLessEqual(peak.total, LIMIT)

    def test_checkpointed_alignment_equals_the_full_width_control(self):
        rng = Random(41)
        crossed = 0
        for frames in (1, 2, 31, 32, 33, 64, 65, 97, 400):
            for labels in ((1,), (1, 1), (1, 2, 1, 1, 3), tuple(rng.randrange(4) for _ in range(12))):
                needed = len(labels) + sum(a == b for a, b in zip(labels, labels[1:]))
                for scale in (0.05, 3.0, 40.0):
                    costs = [[quantize(rng.random() * scale) for _ in range(1 + len(labels))]
                             for _ in range(frames)]
                    if frames < needed:
                        self.assertRaisesRegex(ValueError, "no alignment", align_control, costs, labels)
                        self.assertRaisesRegex(ValueError, "no alignment", align_blocks, costs, labels)
                        continue
                    want = align_control(costs, labels)
                    try:
                        path, total, _ = align_blocks(costs, labels)
                    except ValueError as error:  # only expensive takes may saturate
                        self.assertIn("saturated", str(error))
                        self.assertEqual(scale, 40.0)
                        continue
                    self.assertEqual((path, total), want)
                    crossed += total > UNREACHABLE
        self.assertGreater(crossed, 0)  # totals above 255.996 nats, too large for one u16

    def test_long_alignment_storage_and_saturated_path(self):
        labels = tuple(range(8))
        rng = Random(300)
        costs = [[quantize(rng.random() * 0.1) for _ in range(9)] for _ in range(15_000)]
        path, total, used = align_blocks(costs, labels)
        self.assertEqual((path, total), align_control(costs, labels))
        self.assertGreater(total, UNREACHABLE)
        self.assertEqual(used, 469 * (17 * 2 + 8) + 32 * 17 * 2)
        # Both labels are cheaper in the first block, but the pair costs 280 nats there.
        # Its state is 280 above the all-blank state at the checkpoint and does not fit.
        costs = [[0, quantize(140 if f < 32 else 200), quantize(140 if f < 32 else 200)]
                 for f in range(64)]
        self.assertEqual(align_control(costs, (1, 2))[1], 280 * 256)
        self.assertRaisesRegex(ValueError, "saturated", align_blocks, costs, (1, 2))
        self.assertRaisesRegex(ValueError, "no alignment", align_blocks, [[0, UNREACHABLE]] * 40, (1,))

    def test_overlapped_windows_keep_each_frame_once(self):
        for frames in (*range(1, 3 * STRIDE + 2 * CROP + 2), *range(600, 3051, 7), 14_999, 15_000):
            kept = windows(frames)
            self.assertEqual((kept[0][1], kept[-1][2]), (0, frames))
            for (_, _, end), (_, begin, _) in zip(kept, kept[1:]):
                self.assertEqual(end, begin)
            for i, (start, begin, end) in enumerate(kept):
                self.assertEqual(start, i * STRIDE)
                self.assertTrue(start <= begin < end <= start + WINDOW)
                self.assertTrue(begin == 0 or begin - start == CROP)
                self.assertTrue(end == frames or start + WINDOW - end == CROP)
            self.assertGreaterEqual(kept[-1][0] + WINDOW, frames)
            self.assertTrue(len(kept) == 1 or kept[-2][0] + WINDOW < frames)
        self.assertEqual(windows(61 * 50), [(0, 0, 1250), (1000, 1250, 2250), (2000, 2250, 3050)])

    def test_commit_lock_fails_closed_when_no_os_lock_available(self):
        from unittest.mock import patch
        with patch.object(sys.modules[__name__], "fcntl", None), \
                patch.object(sys.modules[__name__], "msvcrt", None):
            with self.assertRaisesRegex(RuntimeError, "no OS file lock"):
                trial(self.root, keys(1), masters(keys(1)))
            self.assertEqual(self.root.read_bytes(), b"prior")

    def test_no_partial_release(self):
        a, b = keys(2)
        for source in ([a], [a, a], [b, a], [a, b, b]):
            with self.assertRaisesRegex(ValueError, "coverage"):
                trial(self.root, (a, b), masters(source))
        for quota in (ROW.size - 1, 4097 * ROW.size + 63):
            with self.assertRaises(OSError):
                trial(self.root, keys(4097), masters(keys(4097)), disk=quota)
            self.assertEqual(self.root.read_bytes(), b"prior")

        def changed(raw):
            return raw[:-1] + b"\x02" if ROW.unpack(raw)[2] == 4101 else raw
        with self.assertRaisesRegex(ValueError, "drift"):
            trial(self.root, keys(4101), masters(keys(4101)), reopen=changed)
        self.assertEqual(self.root.read_bytes(), b"prior")
        self.assertEqual(list(self.root.parent.iterdir()), [self.root])

        def supersede(raw):
            self.root.write_bytes(b"newer")
            return raw
        with self.assertRaisesRegex(ValueError, "stale"):
            trial(self.root, keys(1), masters(keys(1)), reopen=supersede)
        self.assertEqual(self.root.read_bytes(), b"newer")

    def test_short_row_and_replaced_directory_tail(self):
        old = b"a" * PAGE + b"x"
        self.root.write_bytes(old)
        for row in (bytes(ROW.size - 1), bytes(ROW.size + 1)):
            with self.assertRaisesRegex(ValueError, "metadata extent"):
                trial(self.root, keys(1), [row], reopen=self.fail)
            self.assertEqual(self.root.read_bytes(), old)

        def advance(row):
            self.root.write_bytes(old[:-1] + b"y")
            return row

        with self.assertRaisesRegex(ValueError, "stale"):
            trial(self.root, keys(1), masters(keys(1)), reopen=advance)
        self.assertEqual(self.root.read_bytes(), old[:-1] + b"y")

    def test_exclusive_directory_flock_serializes_commit(self):
        if fcntl is None:
            self.skipTest("requires POSIX fcntl.flock")
        # Holding an exclusive flock on root.parent blocks commit until released,
        # without leaving any extra lock files in root.parent.
        import threading
        import time
        holder_fd = os.open(self.root.parent, os.O_RDONLY)
        committed = []
        errors = []
        try:
            fcntl.flock(holder_fd, fcntl.LOCK_EX)

            def publisher():
                try:
                    trial(self.root, keys(2), masters(keys(2)))
                    committed.append(time.monotonic())
                except BaseException as exc:  # pragma: no cover
                    errors.append(exc)

            worker = threading.Thread(target=publisher)
            worker.start()
            time.sleep(0.05)
            # Publisher must not have committed while exclusive lock is held.
            self.assertEqual(committed, [])
            released_at = time.monotonic()
            fcntl.flock(holder_fd, fcntl.LOCK_UN)
            worker.join(timeout=5)
            self.assertFalse(worker.is_alive())
            self.assertEqual(errors, [])
            self.assertEqual(len(committed), 1)
            self.assertGreaterEqual(committed[0], released_at)
            self.assertEqual(list(self.root.parent.iterdir()), [self.root])
        finally:
            os.close(holder_fd)


if __name__ == "__main__":
    unittest.main()
