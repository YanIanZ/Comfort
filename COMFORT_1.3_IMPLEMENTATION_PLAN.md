# Local execution plan

1. M0 freeze main and preserve historical reports. Reproduce baseline while QA checks WAL and LoadLab separately.
2. M1 profile existing benches. Compare six or more warm samples and separate cold samples. M2 and M4 target measured allocation/copy costs. Require byte equivalence, bounded memory and unchanged errors. M3 requires serial equivalence and measured fairness before changing workers.
3. M5 run NEON review in parallel. Preserve protocol, admission, replay and absolute deadlines. Test injected failures and resource bounds.
4. M6 rehearse reviewed patches on a disposable source copy. M7 apply docs/roadmap/RELEASE_GATES.md, including minimal, MSRV, all features and independent platform checks. Retain failures. Use 100/250/500/1000/2500/5000 socket tiers then 10k where practical. 20k experimental and 50k optional.
5. M8 hold version change and candidate until mandatory checks, independent review and owner consent. Each implementation needs its own reviewed PR. No merge or publication in this run.
