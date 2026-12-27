"""Compare two separately built shield_ticks executables on macOS or Linux."""
import argparse
import filecmp
import os
from pathlib import Path
from statistics import median
import subprocess
import sys


def sample(pid):
    """Return process CPU seconds and RSS in KiB while the workload waits."""
    if sys.platform.startswith("linux"):
        fields = Path(f"/proc/{pid}/stat").read_text().split()
        cpu = (int(fields[13]) + int(fields[14])) / os.sysconf("SC_CLK_TCK")
        return cpu, int(fields[23]) * os.sysconf("SC_PAGE_SIZE") // 1024
    clock, rss = subprocess.check_output(
        ["ps", "-p", str(pid), "-o", "time=", "-o", "rss="], text=True
    ).split()
    cpu = 0.0
    for part in clock.split(":"):
        cpu = cpu * 60 + float(part)
    return cpu, int(rss)


def run(binary, clients):
    with subprocess.Popen([binary, str(clients), "--paired"], text=True,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
        points = []
        try:
            for _ in range(2):
                if child.stdout.readline(128).strip() != "sample":
                    raise RuntimeError("missing sampling boundary")
                points.append(sample(child.pid))
                child.stdin.write("\n")
                child.stdin.flush()
            line = child.stdout.readline(512)
            if child.wait(timeout=30):
                raise RuntimeError("workload failed")
        finally:
            if child.poll() is None:
                child.kill()
    fields = dict(item.split("=") for item in line.split())
    if int(fields["clients"]) != clients:
        raise RuntimeError("wrong session count")
    cpu = round(1000 * (points[1][0] - points[0][0]))
    stats = [cpu, int(fields["engine_median_ns"]), int(fields["engine_p99_ns"]),
             int(fields["median_ns"]), int(fields["p99_ns"]), max(p[1] for p in points)]
    if min(stats) <= 0:
        raise RuntimeError("missing or invalid sample")
    return stats


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    args = parser.parse_args()
    binaries = (args.baseline.resolve(), args.candidate.resolve())
    if filecmp.cmp(*binaries, shallow=False):
        parser.error("identical executables, check Cargo target and build directories")
    print("clients pair arm cpu_ms engine_p50_ns engine_p99_ns total_p50_ns total_p99_ns rss_kib")
    for clients in (5000, 10000, 20000):
        deltas = []
        for pair in range(11):
            rows = {}
            for index in ((0, 1) if pair % 2 == 0 else (1, 0)):
                rows[index] = run(binaries[index], clients)
                print(clients, pair, ("base", "shield")[index], *rows[index], flush=True)
            base, shield = rows[0], rows[1]
            ratios = [100 * (b / a - 1) for a, b in zip(base[:-1], shield[:-1])]
            deltas.append(ratios + [shield[-1] - base[-1]])
        print("median paired change (% except KiB)", clients,
              *(round(median(column), 2) for column in zip(*deltas)), flush=True)


if __name__ == "__main__":
    main()
