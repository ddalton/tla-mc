# The lock-free seen set at 192 workers (2026-12-14)

Branch `lockfree-seen-set`, three commits, measured here on main as of tla-mc
0.4.2 (`bb430ff`):

| what | |
|---|---|
| the seen set takes no lock | a lookup reads the shard's table, an insert claims an empty slot by compare-and-swap; the tables grow and spill in rounds the workers share |
| a doubled table's old pages go back at once | on Linux, `madvise` before the free |
| a worker enters the set once for a block of states | `FpSet::access`: hold, any number of lookups and inserts, release; a plain read of the gate between two states |

Spot AWS m8g.48xlarge (192 Graviton4 cores, 742 GB), flint at `cad362d9` (the
commit the pull-request gate pins). Compiled checkers, 192 workers, one run at
a time on an otherwise idle machine, the two sides of a pair alternated,
medians. Every run of a model found the same states on every side.

## Against main (`run-2-held-access/`)

Nineteen of flint's gate models that run to the end. "+ perf" is the four code
commits of `perf-hash-alloc-view` on this branch, which are not in it.

| model | distinct | main | branch | | + perf | | peak GB main / branch / + perf |
|---|---:|---:|---:|---:|---:|---:|---|
| ForgeSync | 89,146,934 | 33.02 | 31.81 | 1.04× | 30.34 | 1.09× | 9.71 / 9.68 / 9.75 |
| LeanCoreHoldsSmall | 49,042,820 | 8.21 | 8.06 | 1.02× | 6.27 | 1.31× | 13.66 / 13.56 / 13.44 |
| ForgeSyncCode | 30,277,694 | 11.37 | 11.18 | 1.02× | 10.71 | 1.06× | 4.95 / 5.17 / 5.04 |
| FlintExtentsCommit | 25,819,382 | 2.73 | 2.17 | 1.25× | 2.11 | 1.29× | 4.70 / 4.84 / 4.74 |
| LeanRemovalCrashHolds | 20,384,119 | 5.61 | 5.57 | 1.01× | 4.80 | 1.17× | 15.58 / 15.60 / 15.76 |
| LeanImmutableHolds | 17,580,288 | 5.78 | 5.70 | 1.01× | 5.06 | 1.14× | 11.59 / 11.54 / 11.35 |
| LeanBarrierLeaseOrphanConverges | 10,398,809 | 25.39 | 22.07 | 1.15× | 25.23 | 1.01× | 7.23 / 6.98 / 7.07 |
| LeanRefineProbe | 1,965,383 | 19.67 | 18.23 | 1.08× | 11.15 | 1.76× | 3.66 / 3.49 / 4.21 |
| LeanBarrierLeaseCollectorOff | 13,044,150 | 4.16 | 4.19 | 0.99× | 3.85 | 1.08× | 9.18 / 9.18 / 9.32 |
| LeanImmutableHitlOverAny | 10,930,849 | 4.19 | 4.10 | 1.02× | 3.60 | 1.16× | 9.26 / 9.16 / 9.11 |
| LeanBarrierLeaseInboxSnapshot | 10,232,060 | 3.45 | 3.43 | 1.01× | 3.06 | 1.13× | 8.66 / 8.87 / 8.85 |
| LeanBarrierLeaseImplHolds | 9,168,100 | 3.15 | 3.10 | 1.02× | 2.77 | 1.14× | 8.49 / 8.48 / 8.50 |
| LeanBarrierLeaseImplThreeWriters | 7,652,617 | 3.15 | 3.02 | 1.04× | 2.64 | 1.19× | 7.16 / 7.26 / 7.38 |
| LeanBarrierLeaseHolds | 6,713,334 | 2.35 | 2.31 | 1.01× | 2.11 | 1.11× | 7.04 / 7.03 / 7.02 |
| FlintTierSession | 10,698,103 | 1.06 | 0.78 | 1.36× | 0.75 | 1.42× | 2.97 / 3.02 / 3.14 |
| FlintReplicationBounceRaceFixed | 7,767,872 | 1.06 | 0.93 | 1.14× | 0.88 | 1.20× | 2.65 / 2.67 / 2.63 |
| FlintReplicationBounce | 1,822,000 | 3.97 | 4.09 | 0.97× | 3.99 | 0.99× | 1.71 / 1.73 / 1.72 |
| LeanImmutableSyncQueueShippedInvs | 2,522,269 | 1.34 | 1.34 | 1.00× | 1.18 | 1.14× | 3.40 / 3.49 / 3.41 |
| LeanBarrierLeaseSameBytesVerified | 2,400,030 | 1.10 | 1.09 | 1.01× | 0.98 | 1.12× | 4.17 / 4.12 / 4.00 |
| geometric mean | | | | 1.06× | | 1.17× | |

Seconds and gigabytes are medians over every run of the side in
`runs.jsonl`: 3 to 23 of main, 6 to 36 of the branch, 3 to 23 with the perf
commits. FlintExtentsCommit, FlintTierSession and
FlintReplicationBounceRaceFixed have ten alternated rounds of each pair
(`follow.out`).

The three under 1.01×:

- FlintReplicationBounce is a liveness model: 1.2 s of its 4 s are the search,
  the rest the check of the graph afterwards, 2.7 to 3.0 s on every side from
  run to run. The search's levels sum to 1.23 s on main and 1.24 s on the
  branch. On the M1 at 4 workers: 10.81 s and 10.64 s.
- LeanBarrierLeaseCollectorOff: 4.15–4.18 s (main, 3 runs) and 4.17–4.21 s (the
  branch, 6): 0.7% apart. Not explained.
- LeanBarrierLeaseOrphanConverges with the perf commits: every side runs this
  model at about 20 s or about 25 s (2026-12-13), and three runs fall where
  they fall.

The two large ones (`big.out`):

| model | | main | branch | + perf |
|---|---|---:|---:|---:|
| LeanImmutablePendingAdoptionDropped (stops at its bug, 64–76 M distinct) | generated states a second | 11.2–11.5 M | 13.1 M (1.14×) | 15.3 M (1.37×) |
| | peak | 77.7 GB | 77.6 GB | 77.8 GB |
| LeanImmutableRenameHolds (never finished; stopped after a minute) | level 19 done, about 150 M distinct | 65.8–66.0 s | 64.1 s (1.03×) | 54.0 s (1.22×) |
| | peak then | 193.9–194.1 GB | 193.9 GB | 194.2 GB |

## Where the time was

FlintTierSession at 192 workers (`prof/`, `run-1-each-lookup/prof/`):

| | CPU seconds | in the seen set's calls |
|---|---:|---:|
| main | 125 | 29% |
| the branch, an operation for each lookup (run 1) | 90 | 16% |
| the branch | 80 | 10% |
| + perf, an operation for each lookup (run 1) | 182 | 61% |
| + perf | 73 | 11% |

Main and the branch run the same instructions (452 G and 446 G) in 287 G and
202 G cycles: what the mutexes cost was cores waiting for a cache line.
`main-2026-12-13/` has the run that showed it on main: a fifth of
FlintReplicationBounceRaceFixed's CPU time in `FpSet::contains` and `insert`,
contended mutex waits under `contains` (`cg.out`), and sixteen times the
shards making FlintExtentsCommit 8% faster (`shards.out`).

## The two earlier versions (`run-1-each-lookup/`)

The first two commits were run by themselves first, each lookup and insert an
operation of its own.

- **Memory.** Without the second commit FlintExtentsCommit peaked at 5.10 GB
  against main's 4.66 and ForgeSyncCode at 5.38 against 4.96: the rise came at
  the level where the tables doubled, and was the old tables, freed but not
  yet returned by the allocator. With it, 4.82 and 5.19 (`l3.out`).
- **The step that starts an operation.** With the perf commits on top,
  FlintTierSession went from 0.84 s to 1.44 s, 96% of `contains`'s samples on
  the read of the gate that follows the thread's counter
  (`prof/fts-annotate.txt`). The two are sequentially consistent, which on ARM
  makes the core finish its pending writes first. That is my reading of it;
  what the perf commits leave pending on this model I did not find. The third
  commit pays the step once for a block of up to 256 states: 0.78 s without
  the perf commits, 0.75 s with them. Against the version before it, ten
  rounds (`run-2-held-access/prev.out`): FlintTierSession 1.09×,
  FlintExtentsCommit and FlintReplicationBounceRaceFixed 1.00×.

## Peak memory

Against main, the branch is within 4.6% on every model (the table above):
ForgeSyncCode +4.4%, FlintExtentsCommit +3.0%, LeanImmutableSyncQueueShippedInvs
+2.6%, LeanBarrierLeaseInboxSnapshot +2.4% at one end, LeanRefineProbe −4.6%
and LeanBarrierLeaseOrphanConverges −3.5% at the other. What is over on the
first two is when the tables grow: every shard at one moment, where main's
shards double one by one over a few levels while the queue is already
shrinking.

The perf commits add 0.72 GB to LeanRefineProbe (+21%), and are within 4% on
the other eighteen. That is theirs, not this branch's.

## On the M1 (`mac/`)

4 performance cores, 8 GB, other sessions on the machine; main and the branch
alternated, three rounds, medians.

| models | workers | the branch against main |
|---|---:|---:|
| flint's four, compiled | 4 | 0.99–1.02× |
| flint's four, compiled | 1 | 1.00–1.02× |
| the seven Examples models, compiled | 1 | 1.00–1.02× |
| the seven Examples models, compiled | 4 | 1.00–1.04× |
| the seven Examples models, interpreted | 4 | 1.00–1.03× |

`cargo test --release`: 39 passed on the M1 (40 on Linux). The pull-request
gate's Examples job: 117 of 117. FlintTierSession, compiled: 10,698,103
distinct at 1 and 4 workers, with `-fpmem 1` (over 10,000 shard spills), and killed
after a checkpoint and recovered with the set on disk and in memory.

## Not measured

- **The branch as it was merged.** After these runs it was rebased onto #20
  (0.4.3: a table of any length, its slots indexed by a multiply-shift of the
  key instead of a mask). On the M1 the rebased branch passes the same checks
  (45 tests, the Examples job, FlintTierSession's counts in memory, at
  `-fpmem 1` and `-fpmem 12`, and after a recovery); at 192 workers it was not
  run again.
- The seen set on disk at 192 workers: the spill rounds ran only on the M1 and
  in the tests.
- A cluster. Its workers hold their access only while they compute a state's
  successors; the cluster tests pass, and no cluster was timed.
- x86, and anything between 4 and 192 workers on this branch.

## The files

`run-2-held-access/` is the branch as it is: `ab.out` (main against it, three
rounds), `perf-on-top.out`, `follow.out` (ten rounds), `big.out`, `prev.out`
(the version before against it), `prof/`, `runs.jsonl` (every run: times, peak
memory, each level's wall time and the peak memory by then) and `scripts/`
(`setup.sh` builds the sides and `build.py` their checkers, `ab192.py` runs
the pairs, `runall.sh` is the order they ran in). `run-1-each-lookup/` is the
same for the first two commits (`l3.out`: with and without the second).
`mac/` is the M1's output, `main-2026-12-13/` what the run before this work
measured of main's seen set.

The scripts name the commits as they were when the runs were made: `aa5373d`,
`dd1557e` and `dec616a` are this branch's three, the same trees (their
messages were edited since). The "+ perf" side was built from
`perf-hash-alloc-view`'s `3d8330d`, `43153fb`, `babbc9d` and `23ca90b`
cherry-picked onto the branch, and is nowhere else.
