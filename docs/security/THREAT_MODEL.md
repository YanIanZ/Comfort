# Fortress threat model delta

The [base model](../src/threat-model.md) defines actors and existing trust
boundaries. A compromised client can choose every input byte, sequence,
timestamp and claimed capability. Service operators supply trusted clocks,
roles, destinations, resource budgets and filesystem paths. A stolen ticket
can be used by the first presenter before expiry. Protect its delivery with TLS.

| Failure | Control | Test |
|---|---|---|
| Shared proxy identity mischarged | Strict trusted ingress before Shield | trusted_ingress_rejects_invalid_identity_before_shield |
| Concurrent ticket redemption | Parent vault lock and single pending digest | scoped_atomic_and_revocable |
| Service without approved certificate | Private roots and required TLS client identity | service_handshake_requires_trusted_client |
| Heuristic punishes legitimate movement | Review-only signals | guardian_signals_are_bounded_and_never_authorize_or_punish |
| Restart duplicates a transfer | Durable keys and ordered recovery | loaded_restore |
| Plugin claims ungranted actions | Runtime manifest grants and disablement | manifest_controls_runtime_and_quarantine |
| Operator history disclosure | Fresh RBAC and fixed categories | bounded_evidence_requires_live_metrics_permission |

Native hooks execute in the host process and require full trust. Do not
expose raw SQL, paths, shell commands, network clients or ledger handles
to scripts. The subprocess worker adds deadlines but needs OS isolation.

The interpreter and optional Luau executor check a default cooperative
deadline of 500 ms. execute_until accepts a host-selected deadline. A guest
cannot extend it. Native callbacks and compilation need a separate process
when a hard limit matters. PluginRegistry::execute_script applies the
requested grants validated against operator policy. Three consecutive errors
disable that interpreter registration. revoke disables dependent plugins and
blocks reactivation. This does not stop arbitrary native host callbacks.
