"""Run the pooled codec probe on macOS. Pass baseline and candidate binaries."""

import csv
import os
import statistics
import subprocess
import sys
import time


def sample(binary, frames):
    start = time.monotonic_ns()
    with subprocess.Popen(
        [binary, "--pooled", str(frames)], stdout=subprocess.PIPE, text=True
    ) as proc:
        _, status, usage = os.wait4(proc.pid, 0)
        elapsed = time.monotonic_ns() - start
        proc.returncode = os.waitstatus_to_exitcode(status)
        if proc.returncode:
            raise SystemExit(f"{binary} failed with status {proc.returncode}")
        count, duration = map(int, proc.stdout.readline(128).split(","))
        if count != frames:
            raise ValueError("probe returned wrong frame count")
    cpu = usage.ru_utime + usage.ru_stime
    return duration, elapsed, cpu, 100 * cpu * 1e9 / elapsed, usage.ru_maxrss


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.platform != "darwin":
        raise SystemExit("macOS only: python3 scripts/codec-pairs.py BEFORE AFTER")
    writer = csv.writer(sys.stdout, lineterminator="\n")
    metrics = ["loop_ns", "process_ns", "cpu_s", "cpu_pct", "peak_rss_bytes"]
    writer.writerow(["trial", "variant", "frames", *metrics])
    variants = [("before", sys.argv[1]), ("after", sys.argv[2])]
    for size in (1, 4):
        warm = {"before": [], "after": []}
        for trial in range(7):
            for label, path in (variants if trial % 2 == 0 else reversed(variants)):
                row = sample(path, size)
                writer.writerow([trial, label, size, *row])
                if trial:
                    warm[label].append(row)
        for label, values in warm.items():
            for name, series in zip(metrics, zip(*values)):
                print(size, label, name, statistics.median(series),
                      statistics.variance(series), file=sys.stderr)
