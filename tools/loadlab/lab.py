#!/usr/bin/env python3
"""Run a bounded local TCP cohort. No third-party modules or daemon required."""
import argparse
import csv
import json
import os
import platform
import subprocess
import tempfile
import time
from pathlib import Path

LINUX = platform.system() == "Linux"


def counters():
    if not LINUX:
        return {}
    lines = Path("/proc/net/netstat").read_text().splitlines()
    data = dict(zip(lines[0].split(), lines[1].split()))
    return {k: int(data[k]) for k in ("ListenDrops", "ListenOverflows", "TCPReqQFullDrop")}


def snapshot(processes, stream, start):
    if not LINUX:
        return
    record = {"elapsed": round(time.monotonic()-start, 3), "tasks": {}, "core": {}}
    for line in Path("/proc/stat").read_text().splitlines():
        fields = line.split()
        if fields and fields[0].startswith("cpu") and fields[0] != "cpu":
            times = list(map(int, fields[1:9]))
            record["core"][fields[0]] = [sum(times), times[3] + times[4]]
    for role, proc in processes.items():
        for task in Path(f"/proc/{proc.pid}/task").glob("[0-9]*"):
            try:
                row = (task/"stat").read_text().rsplit(")", 1)[1].split()
                wait = (task/"schedstat").read_text().split()
                record["tasks"][role+"/"+task.name] = [int(row[11])+int(row[12]), int(row[36]),
                                                        int(wait[1]), int(row[21])]
            except (FileNotFoundError, ProcessLookupError):
                continue
    print(json.dumps(record, separators=(",", ":")), file=stream, flush=True)


def report(path):
    # These children emit at most two lines on stdout.
    lines = path.read_text().splitlines()
    return json.loads(lines[-1]) if lines else {}


def launch(args, work, dest, procs):
    tickets = str(work / "tickets")
    suffix = ".exe" if os.name == "nt" else ""
    deadline = int(args.total * args.spacing_us / 1_000_000) + 30
    common = [str(args.total), str(args.seconds), tickets, "--timeout", str(deadline)]
    def spawn(role, binary, options):
        exe = (args.bin_dir / ("loadlab-" + binary + suffix)).resolve()
        with (dest / (role+".jsonl")).open("x") as out, (dest / (role+".log")).open("x") as err:
            procs[role] = subprocess.Popen([str(exe), *options], stdout=out, stderr=err)
    start = time.monotonic()
    before = counters()
    spawn("server", "server", ["127.0.0.1:0", *common])
    path = dest / "server.jsonl"
    while not path.stat().st_size:
        if procs["server"].poll() is not None or time.monotonic()-start > 30:
            raise RuntimeError("server startup failed, see server.log")
        time.sleep(.02)
    address = report(path)["ready"]
    for index in range(args.generators):
        lo = index * args.total // args.generators
        hi = (index+1) * args.total // args.generators
        opts = [address, *common, "--offset", str(lo), "--count", str(hi-lo),
                "--rate", str(args.rate), "--spacing-us", str(args.spacing_us),
                "--sizes", args.sizes, "--burst", str(args.burst),
                "--reject-every", str(args.reject_every), "--slow-every", str(args.slow_every),
                "--reconnect-every", str(args.reconnect_every)]
        if LINUX:
            opts.append("--aliases")
        spawn("generator"+str(index), "generator", opts)
    with (dest / "samples.jsonl").open("x") as stream:
        while any(proc.poll() is None for proc in procs.values()):
            snapshot(procs, stream, start)
            if time.monotonic()-start > deadline+args.seconds+40:
                raise TimeoutError("cohort failed to stop")
            time.sleep(1)
    after = counters()
    records = [report(dest/(name+".jsonl")) for name in procs]
    server, clients = records[0], records[1:]
    if any("pass" not in r for r in records):
        raise RuntimeError("incomplete report, see process logs")
    total = lambda field: sum(c[field] for c in clients)
    result = dict(server)
    result.update({"generators":len(clients), "rate":args.rate, "spacing_us":args.spacing_us,
                   "burst":args.burst, "sizes":args.sizes, "slow_every":args.slow_every,
                   "reject_every":args.reject_every, "reconnect_every":args.reconnect_every,
                   "response_p99_max_us":max(c["p99_us"] for c in clients),
                   "lag_p99_max_us":max(c["schedule_lag_p99_us"] for c in clients),
                   "responses_s":total("responses")/args.seconds,
                   "bytes_s":total("bytes")/args.seconds,
                   "joins_s":1000*server["peak"]/max(1,server["ready_ms"]),
                   "rss_bytes_per_connection":1024*server["peak_rss_kib"]/max(1,server["peak"]),
                   "generator_peak_rss_kib":total("peak_rss_kib"),
                   "generator_cpu_peak_sum":total("peak_cpu_pct")})
    for field in ("completed","responses","reconnections","expected_rejections","errors","offered"):
        result[field] = total(field)
    result.update({k: after[k]-before[k] for k in before})
    result["pass"] = (all(r["pass"] for r in records) and all(p.returncode == 0 for p in procs.values())
                      and server["moves"] + server["invalid"] == result["responses"]
                      and server["invalid"] == result["expected_rejections"]
                      and server["connected"] == args.total + result["reconnections"]
                      and (args.reconnect_every or server["min_active"] == args.total))
    result["pass"] = bool(result["pass"])
    if args.compare:
        prev = json.loads(args.compare.read_text())
        for field in ("sessions","rate","sizes","seconds","generators","burst","spacing_us",
                      "slow_every","reject_every","reconnect_every"):
            if prev[field] != result[field]:
                raise ValueError("incompatible comparison field " + field)
        for field in ("p99_us","peak_rss_kib","peak_cpu_pct","responses_s","response_p99_max_us"):
            if prev[field]:
                result["delta_pct_"+field] = round(100*(result[field]/prev[field]-1), 2)
    (dest/"summary.json").write_text(json.dumps(result, indent=2)+"\n")
    with (dest/"summary.csv").open("w",newline="") as f:
        writer = csv.DictWriter(f,fieldnames=list(result))
        writer.writeheader()
        writer.writerow(result)
    print(json.dumps(result), flush=True)
    return result["pass"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("total",type=int)
    parser.add_argument("seconds",type=int)
    parser.add_argument("out",type=Path)
    parser.add_argument("--bin-dir",type=Path,default=Path("target/release"))
    parser.add_argument("--compare",type=Path)
    parser.add_argument("--sizes",default="24,64,256")
    for key, default in [("generators",1),("rate",5),("spacing-us",5000),("burst",1),
                         ("reject-every",0),("slow-every",0),("reconnect-every",0)]:
        parser.add_argument("--"+key,type=int,default=default)
    a=parser.parse_args()
    if not (1 <= a.total <= 25000 and 1 <= a.generators <= min(a.total,16)
            and 1 <= a.seconds <= 86400 and 0 <= a.spacing_us <= 1000000
            and a.spacing_us*a.total <= 3570*1000000 and 1 <= a.burst <= 500 and 0 <= a.rate <= 10
            and min(a.slow_every,a.reject_every,a.reconnect_every)>=0):
        parser.error("invalid cohort or timing")
    if not LINUX and a.total>16:
        parser.error("loopback tiers above 16 require Linux source aliases")
    a.out.mkdir(parents=True,exist_ok=False)
    procs={}
    with tempfile.TemporaryDirectory() as tmp:
        try:
            ok=launch(a,Path(tmp),a.out,procs)
        finally:
            for proc in procs.values():
                if proc.poll() is None:
                    proc.terminate()
                    try:
                        proc.wait(timeout=3)
                    except subprocess.TimeoutExpired:
                        proc.kill()
                        proc.wait()
    return 0 if ok else 1


if __name__=="__main__":
    raise SystemExit(main())
