# Security review of integration 69b35b6

Compared 1792ba9..69b35b6 and 3778500..69b35b6 with Git. This was a source review only. No new builds, benchmarks or test executions. The security engineer independently reviewed the codec and storage test contributions. The same engineer authored the listener and Shield changes, so a separate reviewer must approve those changes.

## Findings

- **Verified by inspection — codec.** No security regression identified in the changed path. In crates/comfort-net/src/codec.rs, decode_datagram checks minimum header length, magic, version, channel, overflow, maximum size and exact packet length before advancing eight bytes. The nonempty view has the same byte range as the old slice. An empty ordinary payload releases its backing storage and an empty batch still returns a validation error. The existing batch parser rejects nested flags, truncation and more than 64 entries. No new queue or allocation by declared packet size. Transport still decodes before admission.
- **Verified by inspection — WAL.** Only test code changed. The new repeated compaction case requires an expired key to count against the 32,769-key limit and verifies unchanged balances upon reopening. Earlier security-branch test evidence does not cover these new assertions. Integrated execution needs separate evidence.
- **Verified by comparison — M5.** Listener, Shield, sandbox and ENet source match the reviewed branch tip 3778500 byte for byte. The metric meaning and 50 ms retry trade-off described in COMFORT_1.3_SECURITY.md still apply. The ENet cap remains per drain. No per-time challenge protection or sandbox account authentication was added.

## Coverage and remaining risk

- **Partially verified.** Normal single and batched frames, shared storage and empty ordinary payloads have unit tests. Add direct rejection tests for empty batches, trailing or missing bytes, nested flags, truncated subframes and the 64/65 boundary. The frame fuzz target invokes decode_datagram but does not assert those rejection outcomes. The owned-buffer benchmark differs from the pooled split buffer used by UDP.
- **Not verified.** The injected HTTP error test confirms suspension and interruptible shutdown. It does not measure the retry interval or inject repeated errors into the TCP game listener. Check timer expiry, recovery after a successful accept and shutdown under repeated failures with deterministic time. UDP receive errors still immediately continue in transport.rs, an unchanged path outside the TCP fix. Assess persistent UDP errors separately before expanding the fix.
- **Open.** Independent approval of the security author's changes, integrated CI and platform qualification remain release gates.
