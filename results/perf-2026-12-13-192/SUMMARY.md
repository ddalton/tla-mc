# The four changes at 192 workers (2026-12-13 and 12-14)

`perf-hash-alloc-view`'s four code commits (a function keeps its hash; functions
built without copying their domain; a field looked for where it last was, and a
VIEW's record hashed from its fields; the hint only for a record of more than
eight fields), measured twice on a spot AWS m8g.48xlarge (192 Graviton4 cores,
742 GB), flint at `cad362d9`. Compiled checkers, 192 workers, one run at a time
on an otherwise idle machine, the two sides alternated, medians. Every run of a
model found the same states on both sides.

## On main as it was (2026-12-13, this directory)

Main was `bb430ff` (tla-mc 0.4.2), the branch `23ca90b`.

| model | distinct | main | the four | |
|---|---:|---:|---:|---:|
| ForgeSync | 89,146,934 | 32.83 | 31.20 | 1.05× |
| LeanCoreHoldsSmall | 49,042,820 | 8.29 | 6.50 | 1.28× |
| ForgeSyncCode | 30,277,694 | 11.45 | 11.09 | 1.03× |
| FlintExtentsCommit | 25,819,382 | 2.74 | 2.64 | 1.04× |
| LeanRemovalCrashHolds | 20,384,119 | 5.60 | 4.92 | 1.14× |
| LeanImmutableHolds | 17,580,288 | 5.70 | 5.00 | 1.14× |
| LeanBarrierLeaseOrphanConverges | 10,398,809 | 24.86 | 25.03 | 0.99× |
| LeanRefineProbe | 1,965,383 | 19.20 | 11.13 | 1.72× |
| LeanBarrierLeaseCollectorOff | 13,044,150 | 4.18 | 3.85 | 1.09× |
| LeanImmutableHitlOverAny | 10,930,849 | 4.23 | 3.67 | 1.15× |
| LeanBarrierLeaseInboxSnapshot | 10,232,060 | 3.42 | 3.09 | 1.11× |
| LeanBarrierLeaseImplHolds | 9,168,100 | 3.10 | 2.79 | 1.11× |
| LeanBarrierLeaseImplThreeWriters | 7,652,617 | 3.06 | 2.62 | 1.17× |
| LeanBarrierLeaseHolds | 6,713,334 | 2.33 | 2.17 | 1.07× |
| FlintTierSession | 10,698,103 | 1.03 | 1.01 | 1.02× |
| FlintReplicationBounceRaceFixed | 7,767,872 | 1.06 | 1.13 | **0.94×** |
| FlintReplicationBounce | 1,822,000 | 4.06 | 4.02 | 1.01× |
| LeanImmutableSyncQueueShippedInvs | 2,522,269 | 1.33 | 1.19 | 1.11× |
| LeanBarrierLeaseSameBytesVerified | 2,400,030 | 1.09 | 1.01 | 1.08× |
| geometric mean | | | | 1.11× |

Three rounds a model (`ab.out`); ten more for FlintTierSession and
FlintReplicationBounceRaceFixed and seven for LeanBarrierLeaseOrphanConverges
(`follow.out`). The large ones: LeanImmutablePendingAdoptionDropped 11.7 M →
14.9 M generated states a second (1.27×) at 77.8 and 78.0 GB;
LeanImmutableRenameHolds 1.14–1.22× at every level through 19, and stopped
after level 18 on both sides 158.6 and 158.9 GB (`mem.out`).

What stood in the way of merging them then:

- **FlintReplicationBounceRaceFixed, 6% slower** (18 runs a side). On the same
  machine the four were 1.12× faster on it at 24 workers, 1.10× at 48, 1.03× at
  96 (`prof.out`). The profile (`prof/frb-report-*.txt`) had less time in
  values and more in the seen set: `FpSet::contains` 17% → 24% of CPU, with
  contended waits on its shards' mutexes (`cg.out`). Sixteen times the shards
  gave both sides 2% on this model and took the context switches down four- to
  fivefold, with the four still 3% behind (`shards.out`, `switches.out`).
- **LeanRefineProbe's peak, 3.58 → 4.15 GB**, growing with the workers: +0.1 GB
  at 48, +0.3 at 96 (`follow.out`).
- LeanBarrierLeaseOrphanConverges is level: it runs at about 20 s or about 25 s
  on either side, with 400–770 CPU seconds in the kernel a run
  (`prof/orph-*.txt`).

## On the lock-free seen set (2026-12-14)

The seen set was made lock-free since (#21), and the four were run on it:
[`../lockfree-seen-set-2026-12-14/`](../lockfree-seen-set-2026-12-14/SUMMARY.md),
the "+ perf" columns, `run-2-held-access/perf-on-top.out` and `follow.out`.

- On the seen-set branch the four are **1.12×** over the 19 models (geometric
  mean), from 0.96× (LeanBarrierLeaseOrphanConverges, as above) to 1.64×.
- **FlintReplicationBounceRaceFixed**: 0.93 s → 0.88 s (1.05×), where main is at
  1.06 s. FlintTierSession 0.78 → 0.75.
- The large ones: LeanImmutableRenameHolds reaches level 19 in 54.0 s against
  main's 65.8 s (1.22×), at the same peak; LeanImmutablePendingAdoptionDropped
  1.37× over main by generated states a second.
- **LeanRefineProbe's peak**: 3.49 → 4.21 GB, +21%; the other 18 within 4%.

## LeanRefineProbe's memory

A generated checker gives each thread its own copy of the constants, built on
the thread's first use and never freed; the workers are started anew for every
level, so there is one copy for each worker of each level. On main too. The
four put more in the pool (a record's field names, constant records, tuples
and sets). Counted on the M1 with a scratch build that printed each copy, at 8
workers: 321 constants and about 32 KB of values a copy on main, 682 and about
59 KB with the four, plus 1,962 field hints. At 192 workers and 36 levels that
is about 0.22 GB left behind on main and 0.45 GB with the four: a third of the
0.72 GB measured. The rest is not accounted for.

A fifth commit freed a thread's copy when the thread ends. At 192 workers it
raised the peak (4.2 → 4.4 GB) and held up the widest levels of a
1.4-billion-state model, and it was dropped:
[`../perf-2026-12-14-192/`](../perf-2026-12-14-192/SUMMARY.md). On the M1 at 64
workers the three builds peak alike (main 2,535 MB, the four 2,533, the four
and the fifth 2,572), so the M1 does not show the growth at all.

Of the generated checker's 682 reads of a constant, 442 borrow it from the
pool; the other 240 are clones written into a successor (`EXCEPT` updates),
which a state has to own. Those are what the copies are for: a clone of the
shared pool's value writes a count every worker shares.

## Measured since

The fifth commit at 192 workers, and the four on main as it is now (0.4.3's
tables and the lock-free seen set after its rebase onto them), against main
and against 0.4.2: [`../perf-2026-12-14-192/`](../perf-2026-12-14-192/SUMMARY.md).

## The files

`ab.out`, `follow.out`, `mem.out`, `prof.out`, `shards.out`, `cg.out` and
`switches.out` are the runs' output as printed, `runs.jsonl` every run with its
levels, `prof/` the profiles and counters, `scripts/` what ran them
(`setup.sh`, `build.py`, `ab192.py`, then `runall.sh`, `follow.sh`, `prof.sh`,
`mem.sh`, `cg.sh` and `shards.sh` in that order). In them A is main and B the
four.
