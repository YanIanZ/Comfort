"""Run alternating native integrity trials in a private release build tree."""
import argparse
import os
import shutil
import subprocess
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from statistics import median
from threading import Barrier

ROOT = Path(__file__).resolve().parents[2]
BASE = "14b15264301b8e79d8c22a4cdcb5ae3de5be501f"
TIERS = (5000, 10000, 20000)


def build(stage, guarded, quick=False):
    """Stage engine, replay helper and the movement call in the guarded arm."""
    engine = stage / "crates/comfort-engine"
    fixture = engine / "examples/integrity_qualification.rs"
    fixture.parent.mkdir(exist_ok=True)
    source = Path(__file__).with_name("workload.rs").read_text()
    if quick:
        source = source.replace("WARMUP: usize = 100;", "WARMUP: usize = 20;")
        source = source.replace("TICKS: usize = 2000;", "TICKS: usize = 200;")
    if guarded:
        shutil.rmtree(engine / "src")
        shutil.copytree(ROOT / "crates/comfort-engine/src", engine / "src", copy_function=shutil.copy)
        replay = Path("crates/comfort-security/src/shield.rs")
        shutil.copy(ROOT / replay, stage / replay)
        old = "state.move_player(player, dx, 0.0)?"
        if source.count(old) != 1:
            raise RuntimeError("fixture movement call changed")
        source = source.replace(old, "state.move_intent(session, player, sequence, dx, 0.0)?")
    fixture.write_text(source)
    subprocess.run(
        ["cargo", "build", "--release", "--locked", "-p", "comfort-engine",
         "--example", fixture.stem],
        cwd=stage, env=dict(os.environ, CARGO_TARGET_DIR=str(stage / "target")), check=True,
    )
    binary = stage / ("integrity" if guarded else "baseline")
    shutil.copy2(stage / "target/release/examples" / fixture.stem, binary)
    return binary


def sample(pid):
    """Return process user + system CPU seconds and resident MiB."""
    stat = Path(f"/proc/{pid}/stat")
    if stat.is_file():
        fields = stat.read_text().split()
        cpu = (int(fields[13]) + int(fields[14])) / os.sysconf("SC_CLK_TCK")
        return cpu, int(fields[23]) * os.sysconf("SC_PAGE_SIZE") / 2**20
    clock, rss = subprocess.check_output(
        ["ps", "-p", str(pid), "-o", "time=", "-o", "rss="], text=True
    ).split()
    cpu = 0.0
    for part in clock.split(":"):
        cpu = cpu * 60 + float(part)
    return cpu, int(rss) / 1024


def run(binary, clients, barrier=None):
    with subprocess.Popen([binary, str(clients)], text=True, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as child:
        points = []
        try:
            for _ in range(2):
                if child.stdout.readline().strip() != "sample":
                    raise RuntimeError("fixture failed to reach sampling boundary")
                if barrier and not points:
                    barrier.wait(timeout=600)
                points.append(sample(child.pid))
                child.stdin.write("\n")
                child.stdin.flush()
            fields = child.stdout.readline().split()
            if child.wait() or len(fields) != 5:
                raise RuntimeError("fixture verification failed")
        finally:
            if child.poll() is None:
                child.kill()
    count, rejected = map(int, fields[:2])
    cpu = points[1][0] - points[0][0]
    row = (cpu, *map(float, fields[2:]), max(point[1] for point in points))
    report = [clients, binary.name, count, rejected, *(round(x, 3) for x in row)]
    print(" ".join(map(str, report)), flush=True)
    return row


def shared_window(binaries):
    """Start both arms of each tier together after warmup on a contended host."""
    with ThreadPoolExecutor(max_workers=2 * len(TIERS)) as pool:
        jobs = []
        for clients in TIERS:
            gate = Barrier(2)
            jobs.extend(pool.submit(run, arm, clients, gate) for arm in binaries)
        for job in jobs:
            job.result()


def compare(binaries, pairs):
    for clients in TIERS:
        deltas = []
        for pair in range(pairs):
            order = binaries if pair % 2 == 0 else binaries[::-1]
            results = {arm: run(arm, clients) for arm in order}
            baseline, guarded = (results[arm] for arm in binaries)
            deltas.append([100 * (b / a - 1) for a, b in zip(baseline[:-1], guarded[:-1])]
                          + [guarded[-1] - baseline[-1]])
        print("median paired delta (% except MiB)", clients,
              *(round(median(column), 3) for column in zip(*deltas)), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--quick", action="store_true",
                        help="one screening pair, 20 warmup and 200 measured ticks")
    parser.add_argument("--shared-window", action="store_true",
                        help="one concurrent pair per tier, all tiers in parallel")
    args = parser.parse_args()
    quick = args.quick
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp)
        archive = path / "baseline.tar"
        subprocess.run(["git", "archive", "-o", archive, BASE], cwd=ROOT, check=True)
        subprocess.run(["tar", "-xf", archive], cwd=path, check=True)
        binaries = [build(path, False, quick), build(path, True, quick)]
        print("clients arm intents rejected CPU_s p50_us p95_us p99_us RSS_MiB", flush=True)
        if args.shared_window:
            shared_window(binaries)
        else:
            compare(binaries, 1 if quick else 3)
