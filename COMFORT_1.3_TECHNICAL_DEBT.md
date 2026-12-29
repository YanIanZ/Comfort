# M0 risk register at 1792ba9

|State|Evidence and action|
|---|---|
|Historical evidence|NEON N-01 stale receipt replay. Repeat eviction and recovery against the merged storage implementation before closure.|
|Partially verified|N-02 gateway accounting and N-05 persistent accept failure need deterministic regression tests against adapters/http.|
|Verified|N-03 adapters/enet queued_challenges limits occupancy only. Test both drains. A time quota needs an explicit policy and compatibility assessment.|
|Verified|N-04 shield.rs uses SessionId. Check rate continuity on address change separately from caller ownership checks.|
|Partially verified|N-06 web sandbox demo identity cannot establish production authentication. Document the trust boundary.|
|Not verified|Reactor fairness under mixed producers, sustained socket reliability, allocation count and fragmentation. Require isolated trials before scheduling or layout changes.|
|Blocked|Cross-platform hosted evidence for unpublished changes and owner review.|
