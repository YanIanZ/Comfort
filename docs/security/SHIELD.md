# Shield admission contract v1

The engine samples active connections, queued frame bytes and tick execution
time as percentages of configured ceilings once per completed tick. Queue
bytes measure charged memory only. Hosts driving Shield independently may
supply process memory and a failing health probe through PressureSample.
The engine does not poll RSS. Use one monotonic sample producer per Shield.

Default low/high watermarks are 70/85. Sentinel reports Normal (0), Elevated
(1, double anonymous cost above 70), High (2, quadruple above 77), Critical
(3, shed at 85), Emergency (4, saturated or unhealthy) and Recovery (5,
shed until two continuous seconds at or below 70). Operator mode controls
effective shedding separately. An operator cannot bypass hard connection caps.
Authenticated session buckets and the separate management listener remain available.

HTTP reserves endpoint ID 1 for upgrades (cost two). Reserve other IDs in
server code. Apply check_action after RBAC, before expensive work. Action
and aggregate account budgets use one and two IP-rate equivalents respectively.
All are bounded TTL tables with eviction, unsuitable as permanent sanctions.
Monitor shared NAT rejection rates. Admission cannot prevent uplink saturation.

Call ComfortEngine::set_host_pressure from a trusted monitor to supply memory
utilization and health before stepping the engine. The last value persists.
A missing update cannot automatically clear a failing health probe.

In Fortress the ENet challenge rate is on by default. The endpoint takes
the default Shield pre-auth rate (500/s) and a two-second burst (1,000).
The queue can fill sooner. This is an endpoint budget, independent of
customized Shield instances. Use with_challenge_rate_limit before serving
and observe challenge_rate_drops. The 1.3 opt-in policy remains historical.
