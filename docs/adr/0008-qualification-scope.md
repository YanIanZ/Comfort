# ADR 0008 — Comfort 1.2 qualification scope

Accepted on 2026-12-27.

The RC.1 loopback trials consistently reached 5,000 connections for short
holds. Larger cohorts depend on the host and workload. A short peak does
not establish sustained capacity, and CPU microbenchmarks measure a different
workload from authenticated TCP traffic.

Freeze new features for 1.2. Retain correctness and security fixes, testing,
documentation and release engineering. Qualify a fixed cohort of 5,000 with
the [release gates](../roadmap/RELEASE_GATES.md). Keep independent review,
security checks, compatibility checks and recovery evidence mandatory.
Do not advertise a production player count from loopback results.

Move dense spatial interest and replication work to 1.3 (10K), multicore
scheduling to 1.4 (15K) and Linux ARM64 network qualification to 1.5 (20K).
Evaluate distributed simulation at 30K or more in 2.0. These are research
targets. Preserve failed results and require comparable trials before
raising a public claim. This decision changes no runtime limits.
