# Socket checks on integrated source 69b35b6

Apple M2 macOS ARM64, rustc 1.99.0. Combined server, generator and SQLite.
Concurrent builds and tests on this machine. No isolated server memory or
CPU attribution. No OS packet loss or separate authentication failure
counts available here. Initial baseline in [QA](../qa13/README.md).

Build each revision with cargo build --locked -p comfort-loadlab with
or without --release. Run target/{debug,release}/comfort-loadlab N 5 --single-tier
using default pacing and deadlines. Plain filenames are integrated debug.
Release-prefixed samples are integrated release. After the failed release
100 run, alternate three release pairs at 100 with 1792ba9 first in pairs
one and three. Before denotes main and after denotes integrated. No samples
removed. CPU and RSS are process peaks. KiB/client divides peak by target
for completed runs. Replies/s uses measured responses over hold duration.

|Raw trial|Result|Tick p50/95/99/99.9 µs|Replies/s|CPU %|RSS KiB|KiB/client|Queue drops|Errors|
|---|---|---|---:|---:|---:|---:|---:|---:|
|[100](100.txt)|pass|410/2327/4398/5577|500.0|9.6|7280|72.8|0|0|
|[1000-retry](1000-retry.txt)|fail|—|—|37.4|11536|—|0|1|
|[1000](1000.txt)|fail|—|—|17.2|10224|—|0|1|
|[250](250.txt)|pass|1038/4297/8887/18131|1244.2|14.9|8848|35.39|0|0|
|[500](500.txt)|pass|2172/5853/7860/8339|2497.2|33.6|10144|20.29|0|0|
|[after-100-1](after-100-1.txt)|pass|66/569/1950/4799|500.0|6.5|5856|58.56|0|0|
|[after-100-2](after-100-2.txt)|pass|56/239/475/755|500.0|2.8|5824|58.24|0|0|
|[after-100-3](after-100-3.txt)|pass|73/488/1487/1947|500.0|2.8|5280|52.8|0|0|
|[before-100-1](before-100-1.txt)|fail|62/1752/100100/100100|500.0|5.7|5904|59.04|0|0|
|[before-100-2](before-100-2.txt)|pass|60/260/1206/4244|500.0|2.9|5792|57.92|0|0|
|[before-100-3](before-100-3.txt)|pass|66/200/1842/1996|500.0|3.6|5456|54.56|0|0|
|[release-100](release-100.txt)|fail|—|—|2.3|5408|—|0|1|
|[release-1000](release-1000.txt)|pass|585/4589/11285/15486|5000.0|24.1|12912|12.91|0|0|
|[release-250](release-250.txt)|pass|146/1310/2890/3289|1256.8|5.3|6672|26.69|0|0|
|[release-500](release-500.txt)|pass|306/4101/5637/9805|2500.0|12.1|8832|17.66|0|0|

The two debug 1000 ramps and release 100 ramp stopped on client activity
gaps before hold. The first baseline repeat held all clients but exceeded
the latency gate at 100.1 ms p99. All three integrated repeats passed.
These are different failures. The deadline includes time between replies,
so this harness cannot isolate server stalls from generator delays.
Repeat in separated processes on a quiet host before attributing cause.
No socket improvement or capacity claim. No gate or timeout changed.
