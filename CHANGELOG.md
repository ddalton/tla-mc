# Changelog

What each release changed and how it was checked, newest first. From 0.2.1 on,
each release also passed the pull-request gate ([`gate/`](gate/README.md)): the
tests, the gate's Examples models (114, and 117 from 0.4.0) and the 343 flint
entries.

**0.4.4** (2026-12-29): temporal operators take state-dependent arguments, and
`([]P) => (<>Q)` is checked
([#23](https://github.com/ddalton/tla-mc/issues/23),
[#24](https://github.com/ddalton/tla-mc/pull/24), by balbecplage).

- Fixed: a state-dependent argument to a temporal operator (`Lead(p, q) == p ~> q`
  used as `Lead(x = 0, y = 2)`, or `FairOf(v, act) == WF_v(act)` in the fairness)
  stopped the run with an index out of bounds. It is now read in each state.
- `([]P) => (<>Q)` is checked, for state predicates P and Q.
- Against TLC, the same verdict on 400 random specs of that shape, and on 110
  combinations of a property and a fairness.
- The gate's 117 Examples models generate the same code as on 0.4.3; on six of
  them, interpreted, the speed and the peak memory are the same.

**0.4.3** (2026-12-14): the seen set holds what `-fpmem` allows and takes no
lock; values keep their hashes and share their domains; on a cluster a node's
workers bound the asks they hold unanswered
([#19](https://github.com/ddalton/tla-mc/issues/19),
[#18](https://github.com/ddalton/tla-mc/issues/18),
[#20](https://github.com/ddalton/tla-mc/pull/20),
[#21](https://github.com/ddalton/tla-mc/pull/21),
[#22](https://github.com/ddalton/tla-mc/pull/22)).

- A seen-set table may have any number of slots. Before, it stopped at the power
  of two under its share of `-fpmem`: `-fpmem 16000` held 8 GB of fingerprints.
  A run says at the start how many it holds in memory, and once when it first
  spills.
- The seen set takes no lock: a lookup reads, an insert is one compare-and-swap,
  and the tables grow and spill in rounds the workers share.
- A function keeps its hash and is built without copying its domain; `r.field`
  looks first where that place in the spec last found it; a `VIEW`'s record is
  hashed from its fields. Generated code changes; every count is the same.
- `-ask-mem` (default 1024 MB): on a cluster, a worker waits for answers once it
  holds its share of successors their owners have not answered. On 25 nodes
  whose seen sets had spilled, every checker had grown by 22 to 50 GB at once.
  Nodes of 0.4.2 and 0.4.3 refuse each other.
- Compiled, at 192 workers, against 0.4.2: 1.17× on 19 of flint's models
  (geometric mean, 0.96× to 1.77×), and a model of 1,417,691,709 distinct states
  in 305 s for 407 s. Peak memory is within 0.5 GB on each of the 19 and the same
  on the large one
  ([`results/perf-2026-12-14-192/`](results/perf-2026-12-14-192/SUMMARY.md)).
- On an M1, the README's seven Examples models, compiled: 1.23× at 1 worker and
  1.28× at 8 over 0.4.2 (EWD998PCal 2.0×, PaxosCommit and MCBakery 1.5× at 8);
  interpreted 1.04× and 1.05×
  ([`results/bench-examples-2026-12-14/`](results/bench-examples-2026-12-14/SUMMARY.md)).
- One model's peak memory is 0.5 GB over 0.4.2's at 192 workers
  (LeanRefineProbe, 3.7 → 4.2 GB), which is not explained.

**0.4.2** (2026-12-07): a cluster node bounds what it holds of the states its
peers send ([#15](https://github.com/ddalton/tla-mc/issues/15),
[#16](https://github.com/ddalton/tla-mc/pull/16)).

- A node behind its peers kept them all in memory until it ran out, and the
  search was lost. Past `-inbox-mem` they now go to a file in its metadir.
- One machine is unchanged.
- On 25 nodes, a model of 606 M distinct states gave one machine's counts three
  ways: with the default, with one node held to 2 CPUs, and with every frame
  through the files (367 GB).

**0.4.1** (2026-12-02): two fixes to the load
([#12](https://github.com/ddalton/tla-mc/issues/12),
[#13](https://github.com/ddalton/tla-mc/pull/13),
[#14](https://github.com/ddalton/tla-mc/pull/14)).

- With operators that call each other, one of them reading a variable, a caller
  was taken for a constant and evaluated with no state: a crash since 0.1.0.
- A chain of `LET`s that each use the one before twice, as Quint's output has,
  took 2^depth steps to load, or to start the search behind a `VIEW` or a
  fairness subscript.
- Each is now one walk, linear in the spec. Every model that loaded before
  generates the same code.

**0.4.0** (2026-11-30): Quint's TLA+ output, as `quint compile` writes it
([#9](https://github.com/ddalton/tla-mc/issues/9),
[#10](https://github.com/ddalton/tla-mc/pull/10)).

- New: Apalache's `:=` and folds; a `LET RECURSIVE` operator that sees the `LET`
  operators and operator arguments around it; a `LET` operator used as an action
  expanded there, as TLC does.
- Integer arithmetic is checked: an overflow is an error, as in TLC, where it
  wrapped.
- Of Quint 0.33.1's README examples, the 29 example/cfg pairs TLC finishes give
  its verdict and distinct count on all three engines.
- Every model that loaded before generates the same code but for the checked `+`,
  `-` and negation, and runs as fast: within 2% either way on four Examples
  models, interpreted and compiled.
- Three Examples models are newly accepted: the gate goes from 114 to 117.

**0.3.0** (2026-11-06): `-cluster`, one search over several machines
([#8](https://github.com/ddalton/tla-mc/pull/8)).

- One machine is unchanged: the same counts and, within 0.6%, the same times.
- On three local nodes, the 84 gate models without liveness give one machine's
  verdict: counts exact where they hold, counterexamples as long where they fail.
  The 30 with liveness are refused.

**0.2.2** (2026-10-31): an `EXCEPT` changes the entry in place when nothing else
holds the function ([#7](https://github.com/ddalton/tla-mc/pull/7)).

- Before, it copied the whole function once per clause.
- Every verdict and count is the same.
- 1.30–1.35× faster on lean's models compiled at 192 workers, and 1.25–1.4× on
  the M1; flint's unchanged.

**0.2.1** (2026-10-30): an `ENABLED` invariant no longer crashes the load.

- An invariant that is `ENABLED` of an action and names no variable itself is
  evaluated in each state, not once at load, where it crashed.
- Nothing changes for a model that loaded before.
- The gate's Examples models go from 113 to 114, DiningPhilosophers.cfg the new
  one.

**0.2.0** (2026-10-29): the performance series, and tabs counted as SANY does.

- 1.1–3.5× faster on flint's models at 8 workers. The queue format is new, so
  0.1.2 checkpoints are refused.
- Side by side with 0.1.2 on the 343 fast gate entries, the 8 slowest exact-count
  models and 4 through `-compile`: every verdict the same, every exact count
  equal
  ([`results/validation-2026-10-29/`](results/validation-2026-10-29/SUMMARY.md)).
- Then the full gate on 192 cores, 0.1.2 beside it: the 412 fast entries
  interpreted, the 34 slow ones compiled at 192 workers. The same 443 decided,
  every one with the gate's verdict and 0.1.2's, every exact count TLC's but the
  two `SYMMETRY` + `VIEW` worlds
  ([`results/validation-2026-10-30/`](results/validation-2026-10-30/SUMMARY.md)).
- On that run, geometric means: 2.0× faster on flint's models and 1.2× on lean's
  interpreted, 1.6× and 1.4× compiled. Peak memory is up 24–48%.

**0.1.2** (2026-10-12): a cache, memory-default and exit-code fix; no change to
evaluation.

- Re-run on the 343 gate entries that take under 5 s, plus 10 through
  `-compile`: every verdict the same, and every must-hold and liveness count
  ([`results/validation-2026-10-12/`](results/validation-2026-10-12/SUMMARY.md)).

**0.1.0, 0.1.1** (2026-10-07): the first releases, validated in full against TLC
on flint's gate and tlaplus/Examples
([`results/validation-2026-10-07/`](results/validation-2026-10-07/SUMMARY.md)).
