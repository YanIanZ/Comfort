# Independent QA review of the first 1.3 integration

**Scope** — 1792ba9da7a2272ca5f1b455194c168d6529ed8c through 69b35b6788baa430e42042e5c2d64dda2da6f975 only. Source and workflow review, 2026-12-27. No builds during measurement. QA authored the additional storage test, so this review does not sign off on that test independently.

## API and behavior

**Verified by source review.** No changed public signatures, exported types, feature definitions, dependencies, configuration fields, wire constants or storage formats in the diff. The codec example adds a Cargo example target. No new unsafe blocks, unbounded queues or worker loops. No edits to gameplay, persistence implementation, SDK or stream framing. This supports source compatibility within the inspected diff. Rustdoc API comparison, building downstream consumers and cross-platform execution of this revision remain unverified.

| Area | Review and operational implications |
|---|---|
| Datagram decoding | Header prevalidation and exact-length rejection precede the changed code. Advancing the owned handle consumes precisely the header. Empty payloads discard the backing allocation. Both paths still call the same unpacker. The new test checks shared and empty single-frame inputs. Existing fuzz smoke calls both decoders but does not compare decoded results against the previous version. |
| Shield metrics | **Observable change.** Successful authenticated-session checks stop contributing to `ShieldSnapshot::admitted_total`. Rebaseline alerts that previously included authenticated traffic. The remaining increment in `admit_preauth` includes successful connection checks. HTTP can still charge both a direct connection and an individual request. Neither a unique-client count nor a login count can be inferred. Session enforcement and quota ownership remain unchanged. |
| Listener timing | **Observable change.** A failed accept on either HTTP listener or the game TCP listener can delay new connections by 50 ms, including after a transient failure. The delay competes with shutdown. The watch receiver checks the current value before waiting again. Success paths retain their existing checks. The helper test covers suspension and cancellation but leaves repeated operating-system failure and TCP-path injection unverified. |
| ENet and browser demo | The challenge counter resets on drain as before. Its ceiling bounds occupancy only. No temporal rate protection was added. The sandbox still provides connection IDs without account authentication. |

## CI evidence and gaps

**Historical evidence.** GitHub returned successful [baseline checks](https://github.com/YanIanZ/Comfort/commit/1792ba9da7a2272ca5f1b455194c168d6529ed8c/checks), including the four runner labels, four feature profiles, live PostgreSQL, bounded fuzz smoke, SDK, quality and security jobs. **Blocked for 69b35b6.** The full SHA returned HTTP 422, no commit found. No remote result transfers to this local candidate.

**Verified workflow gaps.** Comparing `.github/workflows/ci.yml` against `docs/roadmap/RELEASE_GATES.md` and `PERFORMANCE_BUDGET.md`:

- Stable-toolchain jobs do not enforce Rust 1.89. Run a pinned MSRV check.
- The four feature jobs exercise facade library profiles. Default workspace checks plus selected extended and Luau jobs leave workspace-wide all-feature Clippy, tests, doctests and rustdoc gates unproven.
- CI accepts a minimal executable up to 1,572,864 bytes. The historical 1.2 budget is 500,000 bytes. Report the actual size and explicit budget decision.
- The release benchmark smoke job does not run LoadLab or require repeated paired samples. Require separate socket evidence, public API comparison and runner architecture confirmation before qualification.

## Reproduction

```sh
git diff --check 1792ba9 69b35b6
git diff 1792ba9 69b35b6 -- '*.rs' '*.toml' Cargo.lock .github/workflows
git show 69b35b6:.github/workflows/ci.yml
for rev in 1792ba9 69b35b6; do
  gh api "repos/YanIanZ/Comfort/commits/$(git rev-parse "$rev")/check-runs" --jq '.check_runs[] | [.name,.conclusion] | @tsv'
done
```

The whitespace check passed. No release approval follows from this review.
