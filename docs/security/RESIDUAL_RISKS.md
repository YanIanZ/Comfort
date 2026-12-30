# Fortress open qualification gates

The internal branch is not an RC. No stable capacity or abuse-prevention
guarantee is implied. Continue the [prior gates](../qualification/RELEASE_READINESS.md).

| Area | Remaining action before claiming coverage |
|---|---|
| M1 | Validate per-source fairness under CGNAT, transient overload and representative reconnects. Measure ENet and UDP amplification separately. Upstream saturation requires infrastructure mitigation. |
| M2 and M7 | Each adapter must bound fragmented and compressed input before reconstruction. No common decompression layer was added. Reject unsupported encodings. Authorization of outbound requests, templates and filesystem actions remains with hosts. |
| M3 | Session state and ticket redemption use one process. Distributed logout, lease fencing and rotation across replicas require independent integration. Review QUIC and DTLS libraries against replay, cancellation, MTU and certificate policy before enabling any adapter. |
| M4 and M5 | Validate signals with legitimate representative traffic. No false-positive rate measured. Physics, combat, permissions, loadouts, rewards and interaction context require authoritative host rules. |
| M6 | Measure retention, missing backup history, power-loss recovery and externally managed encryption. Do not assume atomicity between an in-memory inventory and an external ledger. |
| M8 | Native hooks require process isolation. Luau interrupt accounting and the subprocess deadline are different controls. Review reload, failure handling and capability revocation for each executor. |
| M9 and M10 | Audit export and durable retention remain operator responsibilities. Validate management access, certificate rotation, hardware isolation and shutdown under load. |
| M11 | Execute downstream compatibility suites with pinned dependency versions in their own release pipelines. |
| M12 | Repeat paired 5,000-client trials and a six-hour soak on isolated hardware. Record every failure. Twenty-four hours is extended evidence. Independent security review, platform CI and final artifacts remain open. |

Target overhead is at most 5% CPU, 8 KiB additional memory per player and
1 ms additional p99. Require zero security panics, unauthorized mutations and
duplicate effects in qualification. Measure false positives per legitimate
session against 0.1%. Larger cohorts are research only.
