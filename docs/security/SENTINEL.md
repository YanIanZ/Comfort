# Sentinel v1

Prometheus security event kind numbers follow the SecurityEvent discriminants.
In order from zero they are auth denial, pressure, recovery, Guardian, conflict,
storage, script, automatic override, normal override, shed override and TLS reload.
Labels contain no subject data. Engine ticks emit pressure edges and classify
frame handler errors. HTTP management emits denials and applied changes.
Direct database, script and Guardian consumers must call record_security
themselves. Avoid counting one event at multiple layers.

Use a registry per clock domain. Consecutive events of a kind within one second
of the first share a process-local ID. Retention defaults to 64 groups, maximum
256. Set zero to purge and disable retention. Counter writes continue during
contention. A missed evidence write increments the dropped counter. incidents
requires a fresh AdminMetricsRead check against the operator vault. Never expose
that vault to guests. This volatile history cannot replace durable audit storage.
