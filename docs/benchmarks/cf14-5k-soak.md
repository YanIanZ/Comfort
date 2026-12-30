# Fortress · 24-hour TCP loopback qualification

**PASS for this workload.** Linux x86-64 on a shared VPS, rustc 1.101.0,
five movements/s per authenticated session, payloads 24/64/256 bytes,
two generators of 2,500 clients. The 30-second fixed and reconnect
preflights passed with 749,971 and 749,976 responses. During 250 reconnects
active sessions briefly fell to 4,842. The 24-hour hold used fixed clients.

The wrapper started 2026-12-29 12:33:04 UTC and exited 0 on 2026-12-30
12:33:33 UTC. It covered 86,400 seconds excluding setup and teardown.
The server and both generators matched the [summary](cf14-5k-soak.json).
Of 2,160,000,000 scheduled movements, 2,159,997,538 received responses
(24,999.97/s). The difference of 2,462 is separate from recorded errors
and drops. Minimum responses per client were 431,998. All 5,000 departed.
Zero invalid frames, admission rejections, authentication errors, reported
drops, listen overflows or remaining players.

|Metric|1.3|1.4|
|---|---:|---:|
|Minimum active|5000|5000|
|Responses|2159994971|2159997538|
|Tick p50 ms|5.606|6.403|
|Tick p95 ms|8.535|9.269|
|Tick p99 ms|10.348|11.671|
|Tick p99.9 ms|14.557|16.712|
|Peak server RSS KiB|29804|30332|
|Peak sampled queue B|768888|695896|

The p99 increase of 1.323 ms exceeds the 1 ms Fortress overhead objective
in this comparison. Shared host conditions prevent causal attribution.
[Hourly means](cf14-5k-hourly.json) show server RSS at 29,498.5 KiB in
hour one and 30,176 KiB in hour 24. Sampled queues averaged 139,183.9
and 140,692.8 bytes respectively. This test does not establish mixed
gameplay capacity, security coverage, storage durability or 15K support.

Tested source identifier 418e75ed4737acd5c3f8c304ab103724640cbf5a.
The release branch carries the tested runtime on public 1.3 history.
Post-run changes include the expired-key diagnostic and regression test,
updated manifests and documentation. No load generator or TCP path changed. The tested binary was built before
release versioning. SHA-256 digests below are for the qualification run.

- Server `09891b7bd080f9e55547ed0bb3849cc8b5f2316cfe73576a4816986350baf6d8`
- Generator `f41492e354091a149aa5655ac904a24e1affd6c4d2aa49550f712de41098371d`
- Summary `d976696120c1c60959ce8ae65965045c97dc43af4b9e1ccc4f39620f49462a67`
