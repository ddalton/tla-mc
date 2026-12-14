# The four changes on main as it is now, at 192 workers (2026-12-14)

Two runs on a spot AWS m8g.48xlarge (192 Graviton4 cores, 742 GB), flint at
`cad362d9`. Compiled checkers, 192 workers, one run at a time on an otherwise
idle machine, the sides alternated, medians of three rounds unless said. Every
run of a model found the same states on every side.

| side | what |
|---|---|
| A | `bb430ff`, the code of tla-mc 0.4.2 |
| M | main `90cb4b0`: 0.4.3's tables (#20) and the lock-free seen set (#21) |
| P | `4aad2dd`: M and the four commits (`bcb68de`, `6bb4f6d`, `4d0e9b1`, `4aad2dd`) |
| F | `bcd1d0e`: P and a fifth commit, a thread's copy of the constants freed when the thread ends (`df59c40`, since dropped) |
| C1–C4 | M and the first one, two, three, four of the commits |
| K | P and each worker calling the allocator's forced collect as it ends a level (`run-1-memory/mi_collect-per-worker.diff`) |
| R | P and the search thread calling it between two levels, at most once in 200 ms (`run-2-release/release-between-levels.diff`) |

`run-1-memory/` is 04:25–06:02 UTC, `run-2-release/` 14:32–16:08 UTC.

## The four against main and against 0.4.2

19 of flint's gate models that run to the end (`run-2-release/out/ab19.out`,
`ab19a.out`, `fec.out`). Seconds; peak resident memory in GB.

| model | distinct | 0.4.2 | main | the four | main → four | 0.4.2 → four | peak: 0.4.2 | main | four |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| ForgeSync | 89,146,934 | 33.18 | 32.26 | 30.43 | 1.06× | 1.09× | 9.7 | 9.6 | 9.7 |
| LeanCoreHoldsSmall | 49,042,820 | 8.18 | 8.04 | 6.25 | 1.29× | 1.31× | 13.7 | 13.6 | 13.4 |
| ForgeSyncCode | 30,277,694 | 11.43 | 11.16 | 10.70 | 1.04× | 1.07× | 4.9 | 5.2 | 5.0 |
| FlintExtentsCommit | 25,819,382 | 2.79 | 2.20 | 2.02 | 1.09× | 1.38× | 4.7 | 4.8 | 4.8 |
| LeanRemovalCrashHolds | 20,384,119 | 5.62 | 5.55 | 4.80 | 1.15× | 1.17× | 15.6 | 15.6 | 15.7 |
| LeanImmutableHolds | 17,580,288 | 5.71 | 5.63 | 5.05 | 1.12× | 1.14× | 11.7 | 11.5 | 11.4 |
| LeanBarrierLeaseOrphanConverges | 10,398,809 | 23.99 | 25.13 | 24.57 | 1.02× | 0.96× | 7.0 | 6.8 | 7.2 |
| LeanRefineProbe | 1,965,383 | 19.61 | 19.31 | 11.12 | 1.74× | 1.77× | 3.7 | 3.5 | 4.2 |
| LeanBarrierLeaseCollectorOff | 13,044,150 | 4.19 | 4.19 | 3.79 | 1.11× | 1.10× | 9.1 | 9.2 | 9.2 |
| LeanImmutableHitlOverAny | 10,930,849 | 4.13 | 4.09 | 3.65 | 1.12× | 1.13× | 9.2 | 9.2 | 9.1 |
| LeanBarrierLeaseInboxSnapshot | 10,232,060 | 3.46 | 3.41 | 3.08 | 1.11× | 1.13× | 8.6 | 8.7 | 8.9 |
| LeanBarrierLeaseImplHolds | 9,168,100 | 3.11 | 3.11 | 2.73 | 1.14× | 1.14× | 8.5 | 8.4 | 8.5 |
| LeanBarrierLeaseImplThreeWriters | 7,652,617 | 3.04 | 3.00 | 2.62 | 1.14× | 1.17× | 7.2 | 7.2 | 7.3 |
| LeanBarrierLeaseHolds | 6,713,334 | 2.32 | 2.31 | 2.13 | 1.09× | 1.11× | 7.1 | 7.0 | 6.9 |
| FlintTierSession | 10,698,103 | 1.02 | 0.78 | 0.75 | 1.05× | 1.36× | 3.0 | 3.0 | 3.2 |
| FlintReplicationBounceRaceFixed | 7,767,872 | 1.05 | 0.93 | 0.88 | 1.06× | 1.20× | 2.6 | 2.6 | 2.7 |
| FlintReplicationBounce | 1,822,000 | 4.25 | 4.10 | 4.13 | 0.99× | 1.04× | 1.7 | 1.7 | 1.9 |
| LeanImmutableSyncQueueShippedInvs | 2,522,269 | 1.34 | 1.34 | 1.19 | 1.13× | 1.13× | 3.5 | 3.5 | 3.4 |
| LeanBarrierLeaseSameBytesVerified | 2,400,030 | 1.11 | 1.10 | 0.99 | 1.11× | 1.12× | 4.1 | 4.1 | 4.0 |
| geometric mean | | | | | **1.13×** | **1.17×** | | | |

- M and P were alternated with each other, and so were A and P, forty minutes
  later; a ratio is of two sides run together, so it is not always the quotient
  of the columns. P's own times in the two sessions are within 1.5% of each
  other on 18 models.
- **FlintExtentsCommit is the other one**: P took 1.97 s beside M and 2.29 s
  beside A, every level slower alike, which I have not explained. Its row is
  from A, M and P alternated together afterwards, five rounds (`fec.out`).
- **0.4.2 → main** by these figures is 1.04×: FlintTierSession 1.30×,
  FlintExtentsCommit 1.27×, FlintReplicationBounceRaceFixed 1.13×, the others
  0.94–1.05×.
- **LeanBarrierLeaseOrphanConverges is level.** It runs at about 20 s or about
  25 s on every side from one run to the next (A 19.68, 23.99, 25.12; P 24.76,
  24.57, 19.86), with 480 to 1,100 CPU seconds in the kernel a run.
- **FlintReplicationBounce** is the liveness model whose check of the graph
  takes 2.7 to 3.0 s on any side; best rounds 3.99 s (M) and 3.94 s (P).
- **Peak memory**: P is within 0.2 GB of main on 17 of the 19. LeanRefineProbe
  3.5 → 4.2 GB, LeanBarrierLeaseOrphanConverges 6.8 → 7.2 GB. The 19 peaks sum
  to 135.5 GB (A), 135.4 (M) and 136.6 (P).

## A model of 1.4 billion states

`LeanP1` with three writers (`scripts/LeanP1Size3L3W3.cfg` in either run: flint's
`LeanP1Holds1p3b.cfg` with `Writers = {A, B, C}`, `MaxMint = 3`, `MaxUI = 1`,
`MaxBarriers = 2`, `MaxRestarts = 0`, `MaxSyncs = 0`, `MaxCopies = 1`):
1,417,691,709 distinct states, 6,269,062,255 generated, depth 44, no error. Run
with `-queue-mem 450000`: with the default the queue goes to the disk and the
disk sets the pace (`run-1-memory/out/big-disk-bound.out`).

| side | wall | peak |
|---|---:|---:|
| A (0.4.2) | 406.6, 406.6 s | 414.0, 414.3 GB |
| M (main) | 391.3, 396.8, 396.0 s | 413.3–413.7 GB |
| P (the four) | 304.4, 305.0, 306.9 s | 413.6–413.7 GB |
| F (the four and the fifth) | 362.4, 344.2 s | 413.5–413.7 GB |
| K | 311.7 s | 412.1 GB |
| R | 315.4 s | 412.0 GB |

**The four are 1.30× over main and 1.33× over 0.4.2**, at the same peak
(`run-2-release/out/big1.out`, `big2.out`, `big3.out`; `run-1-memory/out/big.out`,
`big2.out`, `k.out`).

## The fifth commit, dropped

F lost its lead at the widest levels. From level 24 to 26, 26 to 28 and 28 to
30:

| side | 24 → 26 | 26 → 28 | 28 → 30 |
|---|---:|---:|---:|
| M | 52 s | 63–64 s | 71–72 s |
| F, two runs | 54, 57 s | 68, 50 s | 76, 77 s |
| P, three runs | 40, 40, 40 s | 50, 50, 50 s | 57, 56, 57 s |
| K | 40 s | 50 s | 57 s |

While F was held up, twice for about 25 s in its second run, the machine did
about 105,000 context switches and 72,000 interrupts a second, against 2,000
and 20,000, and its cores were 35 to 40% busy (`run-1-memory/out/vmstat-M.txt`,
from 05:19:32 and from 05:21:32). The fifth commit also raised
LeanRefineProbe's peak, which it was written to lower: 4.2 GB with the four,
4.4 with the fifth (`run-1-memory/out/mem-bisect.out`). It is not in the branch.
What a thread's freed copy of the constants costs the next level I did not
find out; after the first run I had put the stalls down to the allocator
returning memory during a level, since K had none, and K is simply without the
fifth commit.

## LeanRefineProbe's memory, and the releases tried

The four leave this model 0.7 GB over main at its peak (3.5 → 4.2 GB), and
1.74× faster.

- **Which commit** (`run-1-memory/out/mem-bisect.out`): C1 3.4 GB, C2 4.0, C3
  4.2, C4 4.2. The second, functions built without copying their domain, adds
  most of the memory and most of the speed (18.9 → 11.6 s).
- **It is not data the run holds.** Counted on an M1 with an allocator that
  counts, at 64 workers: 1,290 MB live at the peak on main, 1,232 MB with the
  four.
- **The allocator's own counts** (`MIMALLOC_SHOW_STATS`, `run-2-release/out/mistats-*.txt`):
  M and P take 5.1 and 5.3 GiB from the system at most. M gives 15.9 GiB back
  over the run in 58,100 purges, P 7.4 GiB in 24,900; M allocates 14.6 M pages,
  P 8.0 M. M spends 510 CPU seconds in the kernel (126 in the first run's
  count), P 6.
- **Every free given back at once** (`MIMALLOC_PURGE_DELAY=0`): 2.1 GB on M at
  50.6 s for 18.9, 1.9 GB on F at 16.0 s for 11.1.
  `MIMALLOC_ABANDONED_PAGE_PURGE=1`, with and without
  `MIMALLOC_ABANDONED_RECLAIM_ON_FREE=1`, changes nothing (`out/abandon.out`).

Ways of having mimalloc collect, on LeanRefineProbe (`run-2-release/out/sweep.out`,
from a build that takes the way from the environment,
`release-modes-experiment.diff`):

| who collects, when | wall | peak |
|---|---:|---:|
| nobody (P) | 11.15 s | 4.2 GB |
| the search thread between levels, forced, at most once in 200 ms (R) | 11.98 s | 3.2 GB |
| the same, once in 1 s | 11.55 s | 3.0 GB |
| the search thread between levels, not forced | 11.13 s | 4.2 GB |
| each worker as it ends a level, not forced | 11.16 s | 4.2 GB |
| each worker as it ends a level, forced, at most once in 200 ms | 11.29 s | 2.7 GB |
| the same, once in 1 s | 11.29 s | 3.0 GB |

- R's 19 calls take 45 ms each on one thread while the workers wait
  (`out/rx-refine.txt`). On the 1.4-billion-state model R is 3.6% behind P and
  saves nothing.
- A collect that is not forced costs nothing and returns nothing: the memory
  is not what the allocator was already due to give back.
- **On the 19 models every forced collect costs more than it saves**
  (`run-2-release/out/ab19-summary.out`, sides W2 and W10; `run-1-memory/out/ab19.out`,
  K). Each worker at every level (K) is 0.885× of main over the 19, down to
  0.67× on a model of short levels. At most once in 200 ms it is 1.16× slower
  than P (2.6% behind main), for 0.1 to 1.5 GB; once in 1 s 1.04× slower than
  P, FlintExtentsCommit 10% behind main, for memory about as P's.

So the four go in with no collect. What the 0.7 GB is, is not explained. One
thing not tried: workers kept alive from level to level, so that a level reuses
what the last one freed in the same threads.

## The files

In each run, `out/` is what the runs printed, `out-*/runs.jsonl` every run with
its levels (and in the second run its CPU seconds at each level), `out-*/logs/`
each run's own output, `scripts/` what ran them. First run: `setup.sh`,
`runall.sh`, `memtest.sh`, `big2.sh`, `abandon.sh`, `ktest.sh`, `ab19.sh`.
Second: `setup.sh`, `runall.sh` as far as the first billion-state comparison,
then `stage2.sh`, `stage3.sh` as far as the 19 models, `stage3b.sh` as far as
the second comparison of A and P, `stage4.sh`, `stage5.sh`. In the second run's
sweep the sides are OFF, MF200, MF1000, MS0, MS200, WF200, WF1000 and WS0 in
the table's order; W2 and W10 are WF200 and WF1000. The first run's `ab192.py`
was given its `EXTRA` arguments on the machine, as the second run's copy has
them.
