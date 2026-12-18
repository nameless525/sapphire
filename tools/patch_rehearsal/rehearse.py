"""Exit test 8's timed step (docs/m6-exit-run.md): how long a small patch holds the game's boot screen.

It serves what prepare.py made with `cargo xtask patch serve` on 127.0.0.1 and takes the patch twice: through
`sapphire_patch`'s API phase by phase (its example `patch_phases`), then by the game's own boot, a `dev` game_app with
no window (`--capture`) over release 1 as an app ships it. Then the game launches again on the installed patch. Each
game's log, its lines stamped, is in `<out>/logs/`, and everything read in `<out>/results.json`, which is there only
after a run that took the patch. The game starts on what it has after any failed update, with a short hold and an exit
of 0, so a run ends with the reason and an exit of 1 unless the patched boot says it stands on the update, fetched
blocks, was refused nothing and installed what the API's phases did, and the relaunch stands on the installed patch and
fetched exactly one nonempty manifest:

- `patched.booted.update_ms`: the hold, exit test 8's figure, read in a quiet window only;
- `patched.served.total`: the bytes the boot fetched; `patched.installed`: the packs it wrote; `phases`: what each
  phase moved and cost; `relaunched`: the same launch with nothing to fetch;
- `patched.order`: when the boot's update reached each step, in seconds by the log's stamps (the download done, the
  install begun and ended, the show stood on the update), and `patched.booted`'s `remake_parts` in `remake_frames`
  (M6 K2b): counts that hold under any load, so a run beside other work still shows the install starting as the
  download ends and the remake's parts sharing frames.

  python3 -I tools/patch_rehearsal/rehearse.py [--out target/patch-rehearsal] [--bin target/tools]
      [--xtask target/debug/xtask]

From a checkout's root on macOS (it reads `/usr/bin/time -l`), after prepare.py and

  cargo build --profile tools --locked -p sapphire_patch --example patch_phases
  cargo build --profile tools --locked -p game_app --features dev
  cargo build --locked -p xtask
"""
import argparse
import json
import os
import re
import shutil
import signal
import socket
import subprocess
import sys
import threading
import time

STOP_LIMIT = 10  # allow the server to drain replies before it exits
RUN_LIMIT = 240  # seconds for any one run
SERVED = re.compile(r"GET /(\S+)(?: bytes=(\d+)-\d+)? (\d+) (\d+) bytes \(total \d+\)")
FIELD = re.compile(r'(\w+)=("[^"]*"|\S+)')
RESIDENT = re.compile(r"(\d+)\s+maximum resident set size")


def load():
    return round(os.getloadavg()[0], 1)


class Host:
    """`xtask patch serve` over `directory` on a free port, with what it served."""

    def __init__(self, xtask, directory):
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = s.getsockname()[1]
        self.url = f"http://127.0.0.1:{port}/"
        self.served = []
        self.ready = threading.Event()
        self.reader = threading.Thread(target=self.read, daemon=True)
        self.process = subprocess.Popen(
            [xtask, "patch", "serve", directory, "--port", str(port), "--stop-on-eof"],
            stdin=subprocess.PIPE,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            text=True,
        )
        try:
            self.reader.start()
            until = time.monotonic() + 60
            while self.reader.is_alive() and time.monotonic() < until:
                if self.ready.wait(0.1):
                    break
            if not self.ready.is_set():
                sys.exit("the host didn't start")
        except BaseException:
            self.stop()
            raise

    def read(self):
        for line in self.process.stderr:
            if line.startswith("serving"):
                self.ready.set()
            found = SERVED.match(line)
            if found:
                path, first, status, sent = found.groups()
                self.served.append((path, first, int(status), int(sent)))

    def take(self):
        """Count retries with the same payload as their original range."""
        served, self.served = self.served, []
        out = {"requests": len(served), "refused": 0, "manifest": 0, "tables": 0, "files": 0, "blocks": 0}
        for path, first, status, sent in served:
            if status not in (200, 206):
                out["refused"] += 1
            elif path == "release.smanifest" and status == 200 and first is None:
                out["manifest"] += sent
            elif path.startswith("files/"):
                out["files"] += sent
            elif path.startswith("packs/"):
                # The patcher asks for the header at 0 and the table at HEADER_LEN.
                out["tables" if first in ("0", "256") else "blocks"] += sent
        out["total"] = out["manifest"] + out["tables"] + out["files"] + out["blocks"]
        return out

    def stop(self):
        self.process.stdin.close()
        try:
            code = self.process.wait(timeout=STOP_LIMIT)
        except subprocess.TimeoutExpired:
            self.process.kill()
            try:
                self.process.wait(timeout=STOP_LIMIT)
            except subprocess.TimeoutExpired:
                sys.exit("the patch host is still running after a forced stop")
            sys.exit("the patch host timed out at shutdown")
        finally:
            if self.reader.ident is not None:
                self.reader.join(timeout=STOP_LIMIT)
                if self.reader.is_alive():
                    sys.exit("the patch host log did not finish")
            self.process.stderr.close()
        if code:
            sys.exit(f"the patch host failed ({code})")


def end_session(process):
    """Kills every program in the session `process` leads, until none is left for 0.1 s: a child being started as the
    signal goes out isn't there to take it."""
    empty, until = 0, time.monotonic() + 10
    while empty < 5 and time.monotonic() < until:
        try:
            os.killpg(process.pid, signal.SIGKILL)
            empty = 0
        except (ProcessLookupError, PermissionError):  # macOS refuses a group of programs that have ended
            empty += 1
        process.poll()
        time.sleep(0.02)


def timed(cmd, log, env=None):
    """Runs `cmd`, its lines stamped into `log`: the lines, its seconds and its most resident bytes."""
    start = time.monotonic()
    # A session of its own, so the limit ends the program and not only the `time` over it.
    process = subprocess.Popen(
        ["/usr/bin/time", "-l", *cmd],
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        start_new_session=True,
    )
    outran = threading.Event()

    def end():
        outran.set()
        end_session(process)

    limit = threading.Timer(RUN_LIMIT, end)
    lines = []
    try:
        limit.start()
        with open(log, "w", encoding="utf-8") as f:
            for line in process.stdout:
                f.write(f"[{time.monotonic() - start:9.3f}] {line}")
                lines.append(line.rstrip())
        code = process.wait()
    finally:
        # Ctrl-C reaches this script alone, the session being the program's own, so nothing else ends it.
        limit.cancel()
        if process.poll() is None:
            end_session(process)
    if outran.is_set():
        sys.exit(f"{cmd[0]} ran past {RUN_LIMIT} s and was killed: see {log}")
    if code != 0:
        said = next((line for line in lines if line.startswith("Error:")), "no error line")
        sys.exit(f"{cmd[0]} failed ({code}): {said}; see {log}")
    resident = next((int(found.group(1)) for line in lines if (found := RESIDENT.search(line))), None)
    return lines, {"wall_s": round(time.monotonic() - start, 2), "peak_resident": resident, "load": load()}


# What the boot's update logs at each step, in order (M6 K2b), and the key each is kept under.
ORDER = (
    ("download_done", "download done"),
    ("install_began", "installing a release"),
    ("installed", "release installed"),
    ("stood", "the game's content is the update's"),
)


def order(log):
    """When the boot's update reached each of ORDER's steps, in seconds from the game's start by the log's stamps."""
    found = {}
    with open(log, encoding="utf-8") as f:
        for line in f:
            stamp, _, text = line.partition("] ")
            for key, said in ORDER:
                if key not in found and said in text:
                    found[key] = float(stamp.lstrip("[ "))
    return found


def fields(line):
    return {key: value.strip('"') for key, value in FIELD.findall(line)}


def installed(patch):
    """The packs an installation holds under the patch directory `patch`: how many and their bytes."""
    packs = os.path.join(patch, "installed", "packs")
    sizes = [entry.stat().st_size for entry in os.scandir(packs)] if os.path.isdir(packs) else []
    return {"packs": len(sizes), "bytes": sum(sizes)}


def faults(phases, patched, again):
    """Why the two boots don't show the patch taken, as the API took it, and then kept, a line each: none if they do."""
    booted, served, wrote = patched["booted"], patched["served"], patched["installed"]
    by_api = {"packs": int(phases["installed_packs"]), "bytes": int(phases["installed_bytes"])}
    first = {
        f"updated={booted.get('updated')}, so the game isn't on the update": booted.get("updated") == "true",
        "it fetched no block": served["blocks"] > 0,
        f"the host refused {served['refused']} of its requests": served["refused"] == 0,
        "it installed no pack": wrote["packs"] > 0,
        f"it installed {wrote}, and the API {by_api}": wrote == by_api,
    }
    booted, served = again["booted"], again["served"]
    second = {
        f"updated={booted.get('updated')}, so it took an update again": booted.get("updated") == "false",
        "it didn't start on an installed patch": again["content"].get("patched") == "true",
        "it didn't fetch exactly one manifest": served["requests"] == 1 and served["manifest"] > 0,
        f"the host refused {served['refused']} of its requests": served["refused"] == 0,
    }
    found = []
    for name, run, rules in (("patched", patched, first), ("relaunched", again, second)):
        broken = [f"{name}: {what}" for what, held in rules.items() if not held]
        found += broken
        if broken and run["warnings"]:
            found.append(f"{name} logged last: {run['warnings'][-1]}")
    return found


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument("--out", default="target/patch-rehearsal", help="what prepare.py made")
    args.add_argument("--bin", default="target/tools", help="where cargo built the tools profile")
    args.add_argument("--xtask", default="target/debug/xtask")
    args = args.parse_args()
    out = args.out
    marker = os.path.join(out, ".patch-rehearsal")
    if os.path.islink(marker) or not os.path.isfile(marker):
        sys.exit(f"{out} wasn't prepared by prepare.py")
    # First of all, so however this run ends an earlier one's figures never pass for its own.
    kept = os.path.join(out, "results.json")
    if os.path.lexists(kept):
        os.remove(kept)
    # A signal ends it as an error does, through every `finally`, so no game outlives it.
    for number in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(number, lambda number, _: sys.exit(f"ended by signal {number}"))
    app, logs = os.path.join(out, "app"), os.path.join(out, "logs")
    game, phases = os.path.join(args.bin, "game_app"), os.path.join(args.bin, "examples", "patch_phases")
    for path in (app, game, phases, args.xtask):
        if not os.path.exists(path):
            sys.exit(f"{path} isn't there: see this script's head")
    by_api, by_game = os.path.join(out, "patch-api"), os.path.join(out, "patch-game")
    for folder in (by_api, by_game):
        # It raises if it can't: blocks left in a staging folder would shorten the hold.
        if os.path.lexists(folder):
            shutil.rmtree(folder)

    def run(name, cmd, env=None, check=True):
        # Give each launch a separate log. A slow stderr reader must never
        # attribute the previous game's last request to the relaunch.
        host = Host(args.xtask, os.path.join(out, "host"))
        try:
            if check:
                cmd += [host.url]
            lines, result = timed(cmd, os.path.join(logs, f"{name}.log"), env)
        finally:
            host.stop()
        return lines, result | {"served": host.take()}

    def boot(name, *patching):
        capture = ["--capture", os.path.join(out, f"{name}.png"), "--size", "640x360", "--ticks", "60"]
        env = dict(os.environ, SAPPHIRE_CONTENT_DIR=os.path.abspath(app) + "/", RUST_LOG="info")
        lines, result = run(name, [game, *capture, *patching], env, check=bool(patching))
        booted = next((line for line in lines if "update_ms=" in line), None)
        if booted is None:
            sys.exit(f"{name} logged no `booted` line with its update_ms: see its log in {logs}")
        content = next((fields(line) for line in lines if "the game's content version=" in line), {})
        warnings = [line for line in lines if " WARN game::flow: " in line or " WARN sapphire::patch: " in line]
        return result | {
            "booted": fields(booted),
            "order": order(os.path.join(logs, f"{name}.log")),
            "content": content,
            "warnings": warnings,
            "installed": installed(by_game),
        }

    results = {"load_start": load()}
    # Warm Metal's cache for this binary and the page cache for release 1.
    results["warm"] = boot("warm")
    lines, result = run("phases", [phases, app, by_api])
    read = {}
    for line in lines:
        read |= fields(line)
    expected = ("installed_packs", "installed_bytes", "held_peak_sampled", "sample_interval_ms", "held_before_clear")
    unsaid = [key for key in expected if key not in read]
    if unsaid:
        sys.exit(f"{phases} printed no {', '.join(unsaid)}: see its log in {logs}")
    results["phases"] = read | result
    patching = ("--patch-dir", by_game, "--update-host")
    results["patched"] = boot("patched", *patching)
    results["relaunched"] = boot("relaunched", *patching)
    results["load_end"] = load()
    patched, again = results["patched"], results["relaunched"]
    wrong = faults(read, patched, again)
    if wrong:
        sys.exit("\n".join(["the patch wasn't taken, so no hold is read:", *wrong, f"see the logs in {logs}"]))
    print(f"hold: {patched['booted']['update_ms']} ms (patched.booted.update_ms), load {results['load_start']} "
          f"to {results['load_end']}")
    print(f"updated: {patched['booted']['updated']}; fetched: {patched['served']['total']} bytes; the game installed: "
          f"{patched['installed']['packs']} pack files, {patched['installed']['bytes']} bytes")
    print(f"largest sampled sum of file lengths: {read['held_peak_sampled']} bytes "
          f"({read['sample_interval_ms']} ms interval), {read['held_before_clear']} bytes before clearing staging")
    steps, booted = patched["order"], patched["booted"]
    if all(key in steps for key, _ in ORDER):
        after = {key: round((steps[key] - steps["download_done"]) * 1e3, 1) for key, _ in ORDER[1:]}
        print(f"order: from the download's end, the install began at +{after['install_began']} ms, ended at "
              f"+{after['installed']} ms, and the show stood on the update at +{after['stood']} ms; "
              f"{booted.get('remake_parts')} remake parts in {booted.get('remake_frames')} frames")
    print(f"relaunched: {again['booted']['update_ms']} ms, {again['served']['total']} bytes fetched")
    # Last, and whole or not there.
    with open(kept + ".part", "w", encoding="utf-8") as f:
        json.dump(results, f, indent=1)
    os.replace(kept + ".part", kept)


if __name__ == "__main__":
    main()
