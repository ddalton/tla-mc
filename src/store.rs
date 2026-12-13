//! What a search keeps, sized for runs that outgrow memory (TLC's layout):
//!  - the seen set holds 8-byte fingerprints only;
//!  - each worker appends (fingerprint, parent) records to its own trace
//!    log, buffered in memory and spilled to a file, so a counterexample is
//!    rebuilt by walking parents from disk;
//!  - a BFS level's states stay in memory up to a budget; beyond it they
//!    are serialized, in blocks, to a level file;
//!  - a checkpoint (fingerprints, the level about to be expanded, the
//!    trace logs' lengths) lets a killed run resume.

use crate::value::{same, Func, Lazy, Value, R};
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

#[cfg(unix)]
use std::os::unix::fs::FileExt;

pub type State = Box<[Value]>;

pub(crate) fn io<T>(what: &str, r: std::io::Result<T>) -> R<T> {
    r.map_err(|e| format!("{what}: {e}"))
}

// ---- open files -----------------------------------------------------------

/// A spilled seen set holds one open file per shard (1024), beside the
/// trace logs and queue files: more than Linux's default soft limit of
/// 1024 descriptors. Raise the soft limit toward the hard one, as the JVM
/// does for TLC (HotSpot's MaxFDLimit).
#[cfg(unix)]
pub fn raise_fd_limit() {
    #[repr(C)]
    struct Rlimit {
        cur: u64,
        max: u64,
    }
    unsafe extern "C" {
        fn getrlimit(resource: i32, rlim: *mut Rlimit) -> i32;
        fn setrlimit(resource: i32, rlim: *const Rlimit) -> i32;
    }
    #[cfg(target_os = "linux")]
    const RLIMIT_NOFILE: i32 = 7;
    #[cfg(not(target_os = "linux"))]
    const RLIMIT_NOFILE: i32 = 8;
    const WANT: u64 = 65536;
    let mut r = Rlimit { cur: 0, max: 0 };
    // SAFETY: plain libc calls on a properly laid out struct
    unsafe {
        if getrlimit(RLIMIT_NOFILE, &mut r) == 0 && r.cur < WANT {
            let want = Rlimit { cur: WANT.min(r.max), max: r.max };
            setrlimit(RLIMIT_NOFILE, &want);
        }
    }
}

#[cfg(not(unix))]
pub fn raise_fd_limit() {}

// ---- the fingerprint set ------------------------------------------------

const SHARDS: usize = 1024;
/// fingerprints per block of a shard's disk run (one read per lookup)
const BLOCK: usize = 128;
/// A thread adds its inserts to the set's estimate once in this many: one
/// write to a line every thread shares in 64 inserts, not one in each.
const FLUSH: u64 = 64;
/// Places for the threads' own counters. A thread takes one by its number;
/// past this many threads two share one, which the counters allow.
const SLOTS: usize = 1024;

/// On cache lines of its own, so that one thread's writes do not take the
/// line from under another's.
#[repr(align(128))]
struct Padded<T>(T);

/// A thread's own counters (see `FpSet`).
struct Slot {
    /// the operations it is in the middle of
    active: AtomicUsize,
    /// the fingerprints it has put in the in-memory tables since they
    /// were last spilled
    added: AtomicU64,
}

static THREADS: AtomicUsize = AtomicUsize::new(0);
thread_local! {
    static MY_SLOT: usize = THREADS.fetch_add(1, Ordering::Relaxed) % SLOTS;
}

/// A table of `n` empty slots. Open addressing over u64; 0 marks an empty
/// slot (a fingerprint of 0 is stored as 1, as TLC folds its own reserved
/// value). A slot is written once, from 0 to a fingerprint, and nothing is
/// ever removed. A table may have any number of slots, so its last growth
/// stops at the memory budget, not at the power of two under it (#19:
/// `-fpmem 16000` held 2^20 slots a shard, half of what it allowed).
fn table(n: usize) -> Box<[AtomicU64]> {
    let layout = std::alloc::Layout::array::<AtomicU64>(n).expect("a fingerprint table's size");
    // SAFETY: n is not 0; zeroed memory is n AtomicU64s holding 0 (the type
    // has u64's representation), and Box frees it with this same layout
    unsafe {
        let p = std::alloc::alloc_zeroed(layout) as *mut AtomicU64;
        if p.is_null() {
            std::alloc::handle_alloc_error(layout);
        }
        Box::from_raw(std::ptr::slice_from_raw_parts_mut(p, n))
    }
}

/// Give a table's pages back to the system now, as it is about to be freed.
/// The allocator would by itself, but only some milliseconds after the
/// free, and a round that doubles the tables is over sooner than that at
/// 192 workers: until then the old tables were in memory beside the new
/// (FlintExtentsCommit's peak, 4.6 GB, rose by the 0.5 GB of its last
/// doubling: 2026-12-14).
#[cfg(target_os = "linux")]
fn release(t: &mut [AtomicU64]) {
    unsafe extern "C" {
        fn madvise(addr: *mut std::ffi::c_void, len: usize, advice: i32) -> i32;
    }
    const MADV_DONTNEED: i32 = 4;
    // whole 64 KiB units inside the table: a multiple of every page size
    const UNIT: usize = 64 << 10;
    let from = t.as_mut_ptr() as usize;
    let (a, b) = (from.next_multiple_of(UNIT), (from + std::mem::size_of_val(t)) / UNIT * UNIT);
    if b > a {
        // SAFETY: the range is whole pages inside this table's allocation,
        // which no one else can reach (`&mut`) and which is not read again;
        // what the call does to them is what the allocator's own purge does
        unsafe { madvise(a as *mut std::ffi::c_void, b - a, MADV_DONTNEED) };
    }
}

#[cfg(not(target_os = "linux"))]
fn release(_: &mut [AtomicU64]) {}

/// The slot key `fp` starts at in a table of `len`: a multiply-shift of
/// the key remixed. The shard is picked by the key's top bits and a
/// cluster node by its middle ones, so a shard's keys on one node share
/// those bits; the remix spreads them by all of theirs.
#[inline]
fn slot(fp: u64, len: usize) -> usize {
    ((fp.wrapping_mul(0xD6E8_FEB8_6659_FD93) as u128 * len as u128) >> 64) as usize
}

/// Where a lookup of `fp` ends.
enum Find {
    There,
    /// at this slot, the first empty one of its probe sequence
    Empty(usize),
    /// nowhere: no slot is empty
    Full,
}

#[inline]
fn find(t: &[AtomicU64], fp: u64) -> Find {
    let len = t.len();
    let mut i = slot(fp, len);
    for _ in 0..len {
        let x = t[i].load(Ordering::Relaxed);
        if x == fp {
            return Find::There;
        }
        if x == 0 {
            return Find::Empty(i);
        }
        i += 1;
        if i == len {
            i = 0;
        }
    }
    Find::Full
}

/// Put `fp` in the first empty slot from `i` on, where a lookup of it
/// ended: true if this call put it there, false if another thread's did
/// first, None if no slot is left. Every thread putting `fp` walks the same
/// slots in the same order and a filled slot never changes, so the
/// compare-and-swap lets one of them through.
#[inline]
fn claim(t: &[AtomicU64], fp: u64, mut i: usize) -> Option<bool> {
    let len = t.len();
    for _ in 0..len {
        let mut x = t[i].load(Ordering::Relaxed);
        if x == 0 {
            match t[i].compare_exchange(0, fp, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => return Some(true),
                Err(y) => x = y,
            }
        }
        if x == fp {
            return Some(false);
        }
        i += 1;
        if i == len {
            i = 0;
        }
    }
    None
}

/// A shard's fingerprints on disk: one sorted file, and the first
/// fingerprint of each BLOCK of it.
#[derive(Default)]
struct Run {
    file: Option<(File, PathBuf)>,
    len: u64,
    index: Vec<u64>,
    /// a Bloom filter over the run (~10 bits a fingerprint, 4 probes), so
    /// a new fingerprint rarely costs a read
    bloom: Vec<u64>,
}

/// The filter's bit positions for fp: slices of a remix of it (the shard
/// uses fp's own high bits, and the table another remix, `slot`).
#[inline]
fn probes(fp: u64, nbits: u64) -> [u64; 4] {
    let h = fp.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let g = (fp ^ (fp >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9) | 1;
    let m = nbits - 1;
    [h & m, h.wrapping_add(g) & m, h.wrapping_add(g.wrapping_mul(2)) & m, h.wrapping_add(g.wrapping_mul(3)) & m]
}

fn bloom_for(len: u64) -> Vec<u64> {
    vec![0; ((len * 10).max(64).next_power_of_two() / 64) as usize]
}

fn bloom_add(b: &mut [u64], fp: u64) {
    for p in probes(fp, b.len() as u64 * 64) {
        b[(p / 64) as usize] |= 1 << (p % 64);
    }
}

impl Run {
    fn contains(&self, fp: u64) -> R<bool> {
        let Some((f, _)) = &self.file else { return Ok(false) };
        if probes(fp, self.bloom.len() as u64 * 64).iter().any(|p| self.bloom[(p / 64) as usize] & (1 << (p % 64)) == 0) {
            return Ok(false);
        }
        let b = self.index.partition_point(|&x| x <= fp);
        if b == 0 {
            return Ok(false);
        }
        let start = (b - 1) * BLOCK;
        let n = BLOCK.min(self.len as usize - start);
        let mut buf = vec![0u8; n * 8];
        io("fingerprint file", f.read_exact_at(&mut buf, start as u64 * 8))?;
        let block: Vec<u64> = buf.chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap())).collect();
        Ok(block.binary_search(&fp).is_ok())
    }

    /// Adopt a sorted file (a checkpoint's), building its index.
    fn open(path: PathBuf) -> R<Run> {
        let f = io("fingerprint file", File::open(&path))?;
        let len = io("fingerprint file", f.metadata())?.len() / 8;
        let mut r = BufReader::with_capacity(1 << 20, io("fingerprint file", File::open(&path))?);
        let mut index = Vec::with_capacity(len as usize / BLOCK + 1);
        let mut bloom = bloom_for(len);
        let mut b = [0u8; 8];
        for i in 0..len {
            io("fingerprint file", r.read_exact(&mut b))?;
            let fp = u64::from_le_bytes(b);
            if i as usize % BLOCK == 0 {
                index.push(fp);
            }
            bloom_add(&mut bloom, fp);
        }
        Ok(Run { file: Some((f, path)), len, index, bloom })
    }
}

/// A shard: the fingerprints whose top ten bits are its number.
struct Shard {
    mem: std::cell::UnsafeCell<Box<[AtomicU64]>>,
    run: std::cell::UnsafeCell<Run>,
}

// SAFETY: a shard's cells are read by any thread between rounds and written
// only within a round, by the one thread the round gave the shard to (see
// `FpSet`); the table's slots are atomic.
unsafe impl Sync for Shard {}

/// The state every operation reads and only a round writes.
struct Gate {
    /// a round is on: no operation may start
    on: AtomicBool,
    /// rounds so far
    rounds: AtomicU64,
}

/// A round's work, for the threads it stops to share: each takes shards
/// from `next` until none is left.
struct Job {
    /// Some(n): every table grows to n slots. None: every table is merged
    /// into its shard's file and emptied.
    grow_to: Option<usize>,
    next: AtomicUsize,
    done: AtomicUsize,
    err: Mutex<Option<String>>,
}

impl Job {
    fn run(&self, fps: &FpSet) {
        loop {
            let i = self.next.fetch_add(1, Ordering::SeqCst);
            if i >= SHARDS {
                return;
            }
            // SAFETY: this job's round is on and has not ended (it waits
            // for `done`), and `next` gave shard i to this thread alone
            if let Err(e) = unsafe { fps.rebuild(i, self.grow_to) } {
                self.err.lock().unwrap().get_or_insert(e);
            }
            self.done.fetch_add(1, Ordering::SeqCst);
        }
    }
}

/// The seen set: the fingerprints of every state found, in 1024 shards,
/// each an in-memory table and, past the memory budget, a sorted file.
///
/// A lookup or an insert takes no lock. It reads the shard's table, and an
/// insert claims an empty slot by compare-and-swap, so that threads meeting
/// in one shard, as 192 workers do all the time, neither wait for each other
/// nor pass a lock's cache line between them. (With a mutex a shard, at 192
/// workers a fifth of FlintReplicationBounceRaceFixed's CPU time was in
/// `contains` and `insert`, and sixteen times the shards made
/// FlintExtentsCommit 8% faster: 2026-12-13.) What a thread writes to start
/// an operation is its own `Slot`, and a worker starts one for a block of
/// states, not for each lookup (`Access`).
///
/// What cannot be done under other threads' feet is done in a round: the
/// tables growing, or their fingerprints going to disk at the budget.
/// The thread that finds the tables three quarters full sets `gate.on`,
/// waits for the operations under way to end (each thread's `Slot::active`),
/// and then has the tables to itself and to the threads that find the gate
/// shut: they take shards from the round's `Job` and rebuild them too, so a
/// round costs the machine about what the shards' own growing did, spread
/// over the workers. Every shard's table has the same length; the keys
/// spread evenly, so they fill together.
///
/// Why this is sound. A thread starts an operation by adding 1 to its
/// `active` and then reading `gate.on`; a round sets `gate.on` and then reads
/// every `active`. Both orders are sequentially consistent, so either the
/// round sees the operation and waits for it, or the operation sees the
/// round, takes its 1 back and waits. Between rounds nothing replaces a
/// table or a run, and a slot goes from 0 to a fingerprint once.
pub struct FpSet {
    shards: Box<[Shard]>,
    slots: Box<[Padded<Slot>]>,
    gate: Padded<Gate>,
    /// the fingerprints in the in-memory tables, to within FLUSH a thread:
    /// what starts a round
    mem_est: Padded<AtomicU64>,
    /// held for a round, and by whoever else reads every shard
    round: Mutex<()>,
    job: Mutex<Option<Arc<Job>>>,
    /// fingerprints in the tables that no slot's `added` counts (after a
    /// round that failed part way)
    carry: AtomicU64,
    /// the most slots one shard's table may hold before it spills
    max_len: usize,
    dir: PathBuf,
    /// shards spilled so far (for progress lines)
    pub spills: AtomicU64,
}

impl Default for FpSet {
    fn default() -> FpSet {
        FpSet::new(u64::MAX, PathBuf::new())
    }
}

/// An operation under way: its thread's `active` is up until this drops.
struct Op<'a>(&'a Slot);

impl Drop for Op<'_> {
    #[inline]
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::Release);
    }
}

/// What `FpSet::put` did.
enum Put {
    /// nothing: the fingerprint was there
    Was,
    New,
    /// put, and the tables are due a round (the round the caller saw)
    NewAndFull(u64),
    /// not put: no slot is left before a round
    NoRoom(u64),
}

/// A thread's way into the set for a run of operations.
///
/// Starting an operation costs more than the operation: the thread raises
/// its counter and then reads the gate, and for the round to be sure of
/// seeing one or the other the two must be sequentially consistent, which
/// on ARM makes the core wait for every write it still has pending. Once
/// for each lookup, that step was 7% of FlintTierSession's CPU time at 192
/// workers, and half of it with other changes on top (2026-12-14).
///
/// So a worker holds its way in for a block of states: `hold`, then any
/// number of `contains` and `insert` at no such cost, then `release`. While
/// it is held no round begins, so between two states the worker calls
/// `poll`, a plain read of the gate, and stands aside for a round that is
/// waiting. An `insert` that finds the tables full stands aside too, runs
/// the round, and takes the hold back.
///
/// Not held, each `contains` and `insert` is an operation of its own, as
/// `FpSet`'s are.
///
/// A thread that holds one uses the set through it alone (another way in,
/// or `FpSet::len`, would wait for a round that waits for the hold), and
/// does not keep the hold while it waits for another thread.
pub struct Access<'a> {
    fps: &'a FpSet,
    op: Option<Op<'a>>,
}

impl Access<'_> {
    #[inline]
    pub fn hold(&mut self) {
        if self.op.is_none() {
            self.op = Some(self.fps.enter());
        }
    }

    #[inline]
    pub fn release(&mut self) {
        self.op = None;
    }

    /// Between two states: if a round is waiting, let it begin.
    #[inline]
    pub fn poll(&mut self) {
        if self.op.is_some() && self.fps.gate.0.on.load(Ordering::Relaxed) {
            self.release();
            self.hold();
        }
    }

    #[inline]
    pub fn contains(&mut self, fp: u64) -> R<bool> {
        let held = self.op.is_some();
        self.hold();
        let r = self.fps.has(self.op.as_ref().unwrap(), fp.max(1));
        if !held {
            self.release();
        }
        r
    }

    /// true if fp was new
    #[inline]
    pub fn insert(&mut self, fp: u64) -> R<bool> {
        let fp = fp.max(1);
        let held = self.op.is_some();
        let r = loop {
            self.hold();
            let round = match self.fps.put(self.op.as_ref().unwrap(), fp) {
                Ok(Put::Was) => break Ok(false),
                Ok(Put::New) => break Ok(true),
                Ok(Put::NewAndFull(round)) => Ok((true, round)),
                Ok(Put::NoRoom(round)) => Ok((false, round)),
                Err(e) => Err(e),
            };
            let (done, round) = match round {
                Ok(x) => x,
                Err(e) => break Err(e),
            };
            // a round, from outside any operation
            self.release();
            if let Err(e) = self.fps.make_room(round) {
                break Err(e);
            }
            if done {
                break Ok(true);
            }
        };
        if held {
            self.hold();
        } else {
            self.release();
        }
        r
    }
}

/// The most slots one shard's table may hold within `mem_bytes` in all.
fn max_len(mem_bytes: u64) -> usize {
    (mem_bytes / SHARDS as u64 / 8).clamp(1024, usize::MAX as u64 / 2) as usize
}

/// What a seen set of `mem_bytes` holds in memory before its first spill
/// (every shard fills alike): the fingerprints, and the bytes of its
/// tables then. None for no budget.
pub fn fp_capacity(mem_bytes: u64) -> Option<(u64, u64)> {
    (mem_bytes != u64::MAX).then(|| {
        let len = max_len(mem_bytes) as u64;
        (SHARDS as u64 * (len * 3 / 4), SHARDS as u64 * len * 8)
    })
}

impl FpSet {
    /// `mem_bytes`: what the in-memory tables may use in all; past it,
    /// shards spill to sorted files in `dir`.
    pub fn new(mem_bytes: u64, dir: PathBuf) -> FpSet {
        FpSet::sized(1024, max_len(mem_bytes), dir)
    }

    /// Tables of `first` slots a shard, to grow to `max_len` at most.
    fn sized(first: usize, max_len: usize, dir: PathBuf) -> FpSet {
        FpSet {
            shards: (0..SHARDS).map(|_| Shard { mem: table(first).into(), run: Run::default().into() }).collect(),
            slots: (0..SLOTS).map(|_| Padded(Slot { active: AtomicUsize::new(0), added: AtomicU64::new(0) })).collect(),
            gate: Padded(Gate { on: AtomicBool::new(false), rounds: AtomicU64::new(0) }),
            mem_est: Padded(AtomicU64::new(0)),
            round: Mutex::new(()),
            job: Mutex::new(None),
            carry: AtomicU64::new(0),
            max_len,
            dir,
            spills: AtomicU64::new(0),
        }
    }

    #[inline]
    fn shard(&self, fp: u64) -> &Shard {
        // high bits pick the shard; the table remixes the whole key (`slot`)
        &self.shards[(fp >> 54) as usize % SHARDS]
    }

    /// Start an operation: after this, and until the `Op` drops, no round
    /// begins, so the shards' tables and runs stay as they are.
    #[inline]
    fn enter(&self) -> Op<'_> {
        let slot = &self.slots[MY_SLOT.with(|s| *s)].0;
        loop {
            slot.active.fetch_add(1, Ordering::SeqCst);
            if !self.gate.0.on.load(Ordering::SeqCst) {
                return Op(slot);
            }
            slot.active.fetch_sub(1, Ordering::SeqCst);
            self.join();
        }
    }

    /// A shard's table and run as an operation may read them.
    #[inline]
    fn read<'a>(&'a self, sh: &'a Shard, _op: &'a Op<'_>) -> (&'a [AtomicU64], &'a Run) {
        // SAFETY: an operation is under way (`_op`), so no round is; only a
        // round writes these cells
        unsafe { (&**sh.mem.get(), &*sh.run.get()) }
    }

    /// `fp`, already folded, for a caller inside an operation.
    #[inline]
    fn has(&self, op: &Op<'_>, fp: u64) -> R<bool> {
        let (t, run) = self.read(self.shard(fp), op);
        Ok(matches!(find(t, fp), Find::There) || run.contains(fp)?)
    }

    /// Put `fp`, already folded, for a caller inside an operation. A round
    /// it asks for is the caller's to run (`make_room`), once it has left
    /// the operation.
    #[inline]
    fn put(&self, op: &Op<'_>, fp: u64) -> R<Put> {
        let (t, run) = self.read(self.shard(fp), op);
        let round = self.gate.0.rounds.load(Ordering::Relaxed);
        let put = match find(t, fp) {
            Find::There => return Ok(Put::Was),
            Find::Empty(i) => {
                if run.contains(fp)? {
                    return Ok(Put::Was);
                }
                claim(t, fp, i)
            }
            Find::Full => {
                if run.contains(fp)? {
                    return Ok(Put::Was);
                }
                None
            }
        };
        Ok(match put {
            Some(false) => Put::Was,
            Some(true) => {
                let n = op.0.added.fetch_add(1, Ordering::Relaxed) + 1;
                let full = n % FLUSH == 0 && {
                    let est = self.mem_est.0.fetch_add(FLUSH, Ordering::Relaxed) + FLUSH;
                    est * 4 > (SHARDS * t.len()) as u64 * 3
                };
                if full { Put::NewAndFull(round) } else { Put::New }
            }
            // not one slot left in this shard's table (the estimate lags,
            // and a small table can fill ahead of the others)
            None => Put::NoRoom(round),
        })
    }

    /// true if fp was new
    pub fn insert(&self, fp: u64) -> R<bool> {
        self.access().insert(fp)
    }

    pub fn contains(&self, fp: u64) -> R<bool> {
        self.access().contains(fp)
    }

    /// A thread's way into the set for a run of operations (`Access`).
    pub fn access(&self) -> Access<'_> {
        Access { fps: self, op: None }
    }

    pub fn len(&self) -> usize {
        // no round while the shards are read: exact once the inserts stop
        let _one = self.round.lock().unwrap();
        // SAFETY: `round` is held, so no round is on; only a round writes a run
        let on_disk: u64 = self.shards.iter().map(|sh| unsafe { (&*sh.run.get()).len }).sum();
        let mem: u64 = self.slots.iter().map(|s| s.0.added.load(Ordering::Relaxed)).sum();
        (on_disk + mem + self.carry.load(Ordering::Relaxed)) as usize
    }

    /// Shut the gate and wait for the operations under way. The caller
    /// holds `round`.
    fn halt(&self) {
        self.gate.0.on.store(true, Ordering::SeqCst);
        for s in self.slots.iter() {
            let mut spins = 0u32;
            while s.0.active.load(Ordering::SeqCst) != 0 {
                spins += 1;
                if spins < 128 {
                    std::hint::spin_loop();
                } else {
                    std::thread::yield_now();
                }
            }
        }
    }

    fn resume(&self) {
        self.gate.0.rounds.fetch_add(1, Ordering::SeqCst);
        self.gate.0.on.store(false, Ordering::SeqCst);
    }

    /// What a thread does that finds the gate shut: share the round's
    /// work, then wait for its end.
    #[cold]
    fn join(&self) {
        let mut spins = 0u32;
        while self.gate.0.on.load(Ordering::SeqCst) {
            let job = self.job.lock().unwrap().clone();
            if let Some(job) = job {
                job.run(self);
                // nothing left to take: sleep until the round is over
                drop(self.round.lock().unwrap());
                return;
            }
            // the round is still waiting for operations to end
            spins += 1;
            if spins < 128 {
                std::hint::spin_loop();
            } else {
                std::thread::yield_now();
            }
        }
    }

    /// A round, unless one has run since the caller read `round` from the
    /// gate: the tables double, or at the memory budget are spilled.
    #[cold]
    fn make_room(&self, round: u64) -> R<()> {
        if self.gate.0.on.load(Ordering::SeqCst) {
            self.join();
        }
        let _one = self.round.lock().unwrap();
        if self.gate.0.rounds.load(Ordering::SeqCst) != round {
            return Ok(());
        }
        self.halt();
        // SAFETY: the gate is shut and no operation is under way
        let len = unsafe { (&*self.shards[0].mem.get()).len() };
        // a table doubles until that would pass the budget, then grows to it
        let grow_to = (len < self.max_len).then(|| (len * 2).min(self.max_len));
        let job = Arc::new(Job { grow_to, next: AtomicUsize::new(0), done: AtomicUsize::new(0), err: Mutex::new(None) });
        *self.job.lock().unwrap() = Some(job.clone());
        job.run(self);
        while job.done.load(Ordering::SeqCst) < SHARDS {
            std::thread::yield_now();
        }
        *self.job.lock().unwrap() = None;
        let err = job.err.lock().unwrap().take();
        if grow_to.is_none() {
            // the tables are empty again, and so are the threads' counts
            // of what they hold; after a failure, count what is left
            let left: u64 = match err {
                None => 0,
                // SAFETY: as above; the helpers are done
                Some(_) => self.shards.iter().map(|sh| unsafe { (&*sh.mem.get()).iter().filter(|x| x.load(Ordering::Relaxed) != 0).count() as u64 }).sum(),
            };
            self.slots.iter().for_each(|s| s.0.added.store(0, Ordering::Relaxed));
            self.carry.store(left, Ordering::Relaxed);
            self.mem_est.0.store(left, Ordering::Relaxed);
        }
        self.resume();
        err.map_or(Ok(()), Err)
    }

    /// Shard i's part of a round: its table into one of `grow_to` slots,
    /// or into its file.
    ///
    /// # Safety
    /// Within a round, by the one thread the round's job gave shard i to.
    unsafe fn rebuild(&self, i: usize, grow_to: Option<usize>) -> R<()> {
        let sh = &self.shards[i];
        // SAFETY: the caller's
        let (mem, run) = unsafe { (&mut *sh.mem.get(), &mut *sh.run.get()) };
        let Some(n) = grow_to else { return self.spill(i, mem, run) };
        let mut new = table(n);
        for x in mem.iter_mut() {
            let fp = *x.get_mut();
            if fp != 0 {
                let mut j = slot(fp, n);
                while *new[j].get_mut() != 0 {
                    j += 1;
                    if j == n {
                        j = 0;
                    }
                }
                *new[j].get_mut() = fp;
            }
        }
        release(mem);
        *mem = new;
        Ok(())
    }

    /// Merge shard i's table into its sorted file: a new file, renamed over
    /// the old, so a checkpoint's link to the old one stays intact.
    fn spill(&self, i: usize, table: &mut [AtomicU64], run: &mut Run) -> R<()> {
        let mut mem: Vec<u64> = table.iter_mut().map(|x| *x.get_mut()).filter(|&x| x != 0).collect();
        if mem.is_empty() {
            return Ok(());
        }
        mem.sort_unstable();
        io("creating the metadir", fs::create_dir_all(&self.dir))?;
        let path = self.dir.join(format!("fpset-{i}.bin"));
        let tmp = self.dir.join(format!("fpset-{i}.tmp"));
        let mut w = BufWriter::with_capacity(1 << 20, io("fingerprint file", File::create(&tmp))?);
        let mut index = Vec::new();
        let mut bloom = bloom_for(run.len + mem.len() as u64);
        let mut n = 0u64;
        let mut put = |fp: u64, w: &mut BufWriter<File>| -> R<()> {
            if n as usize % BLOCK == 0 {
                index.push(fp);
            }
            bloom_add(&mut bloom, fp);
            n += 1;
            io("fingerprint file", w.write_all(&fp.to_le_bytes()))
        };
        let mut old = match &run.file {
            Some((_, p)) => Some(BufReader::with_capacity(1 << 20, io("fingerprint file", File::open(p))?)),
            None => None,
        };
        let next_old = |r: &mut Option<BufReader<File>>| -> R<Option<u64>> {
            let Some(r) = r else { return Ok(None) };
            let mut b = [0u8; 8];
            match r.read_exact(&mut b) {
                Ok(()) => Ok(Some(u64::from_le_bytes(b))),
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
                Err(e) => Err(format!("fingerprint file: {e}")),
            }
        };
        let mut a = next_old(&mut old)?;
        let mut mi = 0;
        loop {
            match (a, mem.get(mi)) {
                (Some(x), Some(&y)) if x < y => {
                    put(x, &mut w)?;
                    a = next_old(&mut old)?;
                }
                (Some(x), None) => {
                    put(x, &mut w)?;
                    a = next_old(&mut old)?;
                }
                (_, Some(&y)) => {
                    put(y, &mut w)?;
                    mi += 1;
                }
                (None, None) => break,
            }
        }
        io("fingerprint file", w.flush())?;
        drop(w);
        io("fingerprint file", fs::rename(&tmp, &path))?;
        let f = io("fingerprint file", File::open(&path))?;
        *run = Run { file: Some((f, path)), len: n, index, bloom };
        table.iter_mut().for_each(|x| *x.get_mut() = 0);
        self.spills.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// Into a checkpoint directory: each shard's disk run hard-linked,
    /// the in-memory fingerprints written out.
    fn save(&self, dir: &Path) -> R<()> {
        // no round while the shards are read
        let _one = self.round.lock().unwrap();
        let mut w = BufWriter::with_capacity(1 << 20, io("create", File::create(dir.join("fps.bin")))?);
        for (i, sh) in self.shards.iter().enumerate() {
            // SAFETY: `round` is held, so no round is on; only a round
            // writes these cells
            let (mem, run) = unsafe { (&**sh.mem.get(), &*sh.run.get()) };
            for fp in mem.iter().map(|x| x.load(Ordering::Relaxed)).filter(|&x| x != 0) {
                io("write", w.write_all(&fp.to_le_bytes()))?;
            }
            if let Some((f, p)) = &run.file {
                io("sync", f.sync_all())?;
                io("checkpoint", fs::hard_link(p, dir.join(format!("fpset-{i}.bin"))))?;
            }
        }
        io("write", w.flush())?;
        io("sync", w.get_ref().sync_all())
    }

    fn load(&self, dir: &Path) -> R<()> {
        let mut runs = Vec::new();
        for i in 0..SHARDS {
            let src = dir.join(format!("fpset-{i}.bin"));
            if src.exists() {
                // adopt a link of the checkpoint's run; a later spill
                // replaces the link, never the checkpoint's file
                io("creating the metadir", fs::create_dir_all(&self.dir))?;
                let own = self.dir.join(format!("fpset-{i}.bin"));
                let _ = fs::remove_file(&own);
                io("checkpoint", fs::hard_link(&src, &own))?;
                runs.push((i, Run::open(own)?));
            }
        }
        if !runs.is_empty() {
            let _one = self.round.lock().unwrap();
            self.halt();
            for (i, run) in runs {
                // SAFETY: the gate is shut, no operation is under way, and
                // this round has no job: no other thread is at the shards
                unsafe { *self.shards[i].run.get() = run };
            }
            self.resume();
        }
        let mut r = BufReader::with_capacity(1 << 20, io("open", File::open(dir.join("fps.bin")))?);
        let mut b = [0u8; 8];
        loop {
            match r.read_exact(&mut b) {
                Ok(()) => {
                    self.insert(u64::from_le_bytes(b))?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
                Err(e) => return Err(format!("reading fingerprints: {e}")),
            }
        }
    }
}

// ---- the metadir --------------------------------------------------------

/// The run's directory, created only when something first needs disk.
pub struct Meta {
    pub dir: PathBuf,
    made: Mutex<bool>,
}

impl Meta {
    pub fn new(dir: PathBuf) -> Meta {
        Meta { dir, made: Mutex::new(false) }
    }
    pub(crate) fn path(&self, name: &str) -> R<PathBuf> {
        let mut made = self.made.lock().unwrap();
        if !*made {
            io(&format!("creating {}", self.dir.display()), fs::create_dir_all(&self.dir))?;
            *made = true;
        }
        Ok(self.dir.join(name))
    }
    pub fn exists(&self) -> bool {
        *self.made.lock().unwrap()
    }
}

// ---- trace logs ---------------------------------------------------------

/// A state's trace index: the log (worker slot) in the top 8 bits, the
/// node of a cluster that keeps the log in the 8 below (0 on one machine),
/// the record's position in that log below them.
pub const SLOT_SHIFT: u32 = 56;
pub const NODE_SHIFT: u32 = 48;
pub const NO_PARENT: u64 = u64::MAX;

/// The cluster node whose trace logs hold the record at `idx`.
pub fn node_of(idx: u64) -> usize {
    ((idx >> NODE_SHIFT) & 0xff) as usize
}

pub struct Log {
    slot: usize,
    node: usize,
    file: Option<File>,
    /// records [0, flushed) are in the file, the rest in `buf`
    flushed: u64,
    buf: Vec<[u64; 2]>,
    cap: usize,
}

impl Log {
    /// Append (fp, parent); returns the new record's trace index.
    pub fn append(&mut self, meta: &Meta, fp: u64, parent: u64) -> R<u64> {
        if self.buf.len() >= self.cap {
            self.flush(meta)?;
        }
        let idx = ((self.slot as u64) << SLOT_SHIFT) | ((self.node as u64) << NODE_SHIFT) | (self.flushed + self.buf.len() as u64);
        self.buf.push([fp, parent]);
        Ok(idx)
    }
    fn flush(&mut self, meta: &Meta) -> R<()> {
        if self.buf.is_empty() {
            return Ok(());
        }
        if self.file.is_none() {
            let p = meta.path(&format!("trace-{}.bin", self.slot))?;
            self.file = Some(io("trace log", OpenOptions::new().create(true).read(true).append(true).open(p))?);
        }
        let mut bytes = Vec::with_capacity(self.buf.len() * 16);
        for [a, b] in &self.buf {
            bytes.extend_from_slice(&a.to_le_bytes());
            bytes.extend_from_slice(&b.to_le_bytes());
        }
        io("trace log", self.file.as_mut().unwrap().write_all(&bytes))?;
        self.flushed += self.buf.len() as u64;
        self.buf.clear();
        Ok(())
    }
    fn get(&self, seq: u64) -> R<[u64; 2]> {
        if seq >= self.flushed {
            return self.buf.get((seq - self.flushed) as usize).copied().ok_or_else(|| "trace index out of range".into());
        }
        let mut b = [0u8; 16];
        io("trace log", self.file.as_ref().unwrap().read_exact_at(&mut b, seq * 16))?;
        Ok([u64::from_le_bytes(b[..8].try_into().unwrap()), u64::from_le_bytes(b[8..].try_into().unwrap())])
    }
}

pub struct Trace {
    pub logs: Vec<Mutex<Log>>,
}

impl Trace {
    pub fn new(workers: usize) -> Trace {
        // at most ~32M records (512 MB) buffered in all; TLAMC_TRACE_BUF
        // (records per log) forces spilling, for testing
        let cap = std::env::var("TLAMC_TRACE_BUF").ok().and_then(|v| v.parse().ok()).unwrap_or((32 << 20) / workers.max(1)).max(1);
        Trace { logs: (0..workers.max(1)).map(|slot| Mutex::new(Log { slot, node: 0, file: None, flushed: 0, buf: Vec::new(), cap })).collect() }
    }
    /// The logs of cluster node `node`: their records' indexes say so.
    pub fn set_node(&mut self, node: usize) {
        self.logs.iter_mut().for_each(|l| l.get_mut().unwrap().node = node);
    }
    /// The (fingerprint, parent) record at `idx`, in this node's logs.
    pub fn get(&self, idx: u64) -> R<[u64; 2]> {
        let slot = (idx >> SLOT_SHIFT) as usize;
        self.logs.get(slot).ok_or("bad trace index")?.lock().unwrap().get(idx & ((1 << NODE_SHIFT) - 1))
    }
    /// The fingerprints from an initial state to the state at `idx`.
    pub fn chain(&self, idx: u64) -> R<Vec<u64>> {
        Self::chain_with(idx, |i| self.get(i))
    }
    /// The same, each record read by `get` (a cluster's are on its nodes).
    pub fn chain_with(idx: u64, mut get: impl FnMut(u64) -> R<[u64; 2]>) -> R<Vec<u64>> {
        let mut out = Vec::new();
        let mut cur = idx;
        while cur != NO_PARENT {
            let [fp, parent] = get(cur)?;
            out.push(fp);
            cur = parent;
        }
        out.reverse();
        Ok(out)
    }
}

// ---- serialized states --------------------------------------------------

pub(crate) fn put_var(out: &mut Vec<u8>, mut n: u64) {
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

pub(crate) fn get_var(b: &[u8], pos: &mut usize) -> R<u64> {
    let mut n = 0u64;
    let mut shift = 0;
    loop {
        let x = *b.get(*pos).ok_or("truncated queue block")?;
        *pos += 1;
        n |= ((x & 0x7f) as u64) << shift;
        if x < 0x80 {
            return Ok(n);
        }
        shift += 7;
    }
}

/// The bytes a decoded state keeps in memory: its slots, and every value
/// they point to (with each Arc's two counts), counted as its own though
/// it may share them. What a held state costs, at most.
pub fn state_bytes(st: &[Value]) -> usize {
    fn heap(v: &Value) -> usize {
        const ARC: usize = 2 * std::mem::size_of::<usize>();
        let all = |xs: &[Value]| std::mem::size_of_val(xs) + xs.iter().map(heap).sum::<usize>();
        match v {
            Value::Set(xs) | Value::Seq(xs) => ARC + all(xs),
            Value::Func(f) => ARC + std::mem::size_of::<Func>() + ARC + all(&f.keys) + all(&f.vals),
            Value::Lazy(_) => ARC + std::mem::size_of::<Lazy>(),
            _ => 0,
        }
    }
    std::mem::size_of_val(st) + st.iter().map(heap).sum::<usize>()
}

pub fn encode(v: &Value, out: &mut Vec<u8>) {
    if let Some(s) = enc_slot(v) {
        let hit = ENCS.with(|c| match &c.borrow()[s] {
            Some((w, bytes)) if same(w, v) => {
                out.extend_from_slice(bytes);
                true
            }
            _ => false,
        });
        if hit {
            return;
        }
    }
    match v {
        Value::Bool(b) => out.push(*b as u8),
        Value::Int(n) => {
            out.push(2);
            put_var(out, ((n << 1) ^ (n >> 63)) as u64);
        }
        Value::Str(s) => {
            out.push(3);
            put_var(out, *s as u64);
        }
        Value::Model(s) => {
            out.push(4);
            put_var(out, *s as u64);
        }
        Value::Set(xs) | Value::Seq(xs) => {
            out.push(if matches!(v, Value::Set(_)) { 5 } else { 6 });
            let at = begin_span(out);
            put_var(out, xs.len() as u64);
            xs.iter().for_each(|x| encode(x, out));
            end_span(out, at);
        }
        Value::Func(f) => {
            out.push(7);
            let at = begin_span(out);
            put_var(out, f.keys.len() as u64);
            f.keys.iter().for_each(|x| encode(x, out));
            f.vals.iter().for_each(|x| encode(x, out));
            end_span(out, at);
        }
        Value::Lazy(_) => unreachable!("a state variable is never lazy"),
    }
}

/// A compound value's encoding carries the length of what follows its
/// length, so a reader finds where it ends without walking it. The length
/// is written once the contents are: one byte is kept for it, and the rare
/// longer length moves the contents up.
fn begin_span(out: &mut Vec<u8>) -> usize {
    out.push(0);
    out.len() - 1
}

fn end_span(out: &mut Vec<u8>, at: usize) {
    let len = out.len() - at - 1;
    if len < 0x80 {
        out[at] = len as u8;
        return;
    }
    let mut var = Vec::new();
    put_var(&mut var, len as u64);
    out.splice(at..at + 1, var);
}

pub fn decode(b: &[u8], pos: &mut usize) -> R<Value> {
    let tag = *b.get(*pos).ok_or("truncated queue block")?;
    if !(5..=7).contains(&tag) {
        *pos += 1;
        return decode_tagged(tag, b, pos);
    }
    let start = *pos;
    skip(b, pos)?;
    intern(tag, b, start, *pos)
}

/// The compound value encoded in `b[start..end]`. Most variables keep their
/// value across many states: one decoded before on this worker is shared,
/// not built again.
fn intern(tag: u8, b: &[u8], start: usize, end: usize) -> R<Value> {
    let enc = &b[start..end];
    let slot = bytes_hash(enc) as usize % VAL_SLOTS;
    let hit = VALS.with(|c| match &c.borrow()[slot] {
        Some((k, v)) if **k == *enc => Some(v.clone()),
        _ => None,
    });
    if let Some(v) = hit {
        return Ok(v);
    }
    let v = decode_tagged(tag, b, &mut (start + 1))?;
    let bytes: Rc<[u8]> = enc.into();
    if let Some(s) = enc_slot(&v) {
        ENCS.with(|c| c.borrow_mut()[s] = Some((v.clone(), bytes.clone())));
    }
    VALS.with(|c| c.borrow_mut()[slot] = Some((bytes, v.clone())));
    Ok(v)
}

/// A compound value's place in `ENCS`, by its allocation.
fn enc_slot(v: &Value) -> Option<usize> {
    let p = match v {
        Value::Set(x) | Value::Seq(x) => x.as_ptr() as usize,
        Value::Func(f) => Arc::as_ptr(f) as usize,
        _ => return None,
    };
    Some(((p >> 4).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 52) as usize % ENC_SLOTS)
}

const ENC_SLOTS: usize = 4096;

thread_local! {
    /// Hashes of the values this worker shares, by allocation (see
    /// `ENCS`): every state expanded hashes each of its variables, and most
    /// of them are values that many states share.
    static HASHES: std::cell::RefCell<Vec<Option<(Value, u64)>>> = std::cell::RefCell::new(vec![None; ENC_SLOTS]);
}

/// `v.hash()`, remembered for a compound value by its allocation.
pub fn hash_shared(v: &Value) -> u64 {
    // a function remembers its own
    if let Value::Func(_) = v {
        return v.hash();
    }
    let Some(s) = enc_slot(v) else { return v.hash() };
    let hit = HASHES.with(|c| match &c.borrow()[s] {
        Some((w, h)) if same(w, v) => Some(*h),
        _ => None,
    });
    if let Some(h) = hit {
        return h;
    }
    let h = v.hash();
    HASHES.with(|c| c.borrow_mut()[s] = Some((v.clone(), h)));
    h
}

thread_local! {
    /// The compound values `VALS` shares, with their encoding, by
    /// allocation: a successor keeps most of its parent's values, and
    /// encoding one of those is a copy. An entry holds its value, so the
    /// allocation is not reused for another value while it stands.
    static ENCS: std::cell::RefCell<Vec<Option<(Value, Rc<[u8]>)>>> = std::cell::RefCell::new(vec![None; ENC_SLOTS]);
}

/// For a table slot: a word at a time (a collision only costs a decode).
fn bytes_hash(enc: &[u8]) -> u64 {
    let mut h = 0x9E37_79B9_7F4A_7C15_u64 ^ enc.len() as u64;
    let mut words = enc.chunks_exact(8);
    for w in &mut words {
        h = (h ^ u64::from_le_bytes(w.try_into().unwrap())).wrapping_mul(0xbf58_476d_1ce4_e5b9).rotate_left(31);
    }
    let rest = words.remainder();
    if !rest.is_empty() {
        let mut w = [0u8; 8];
        w[..rest.len()].copy_from_slice(rest);
        h = (h ^ u64::from_le_bytes(w)).wrapping_mul(0x94d0_49bb_1331_11eb);
    }
    h ^ (h >> 32)
}

const VAL_SLOTS: usize = 4096;

thread_local! {
    /// Compound values (sets, sequences, functions) by their encoding,
    /// per worker (see `KEYS` for why per worker).
    static VALS: std::cell::RefCell<Vec<Option<(Rc<[u8]>, Value)>>> = std::cell::RefCell::new(vec![None; VAL_SLOTS]);
}

/// The value after its tag byte.
fn decode_tagged(tag: u8, b: &[u8], pos: &mut usize) -> R<Value> {
    // collecting through R would drop the length hint and regrow the
    // vector; every value takes at least a byte, which bounds n
    let many = |pos: &mut usize, n: u64| -> R<Vec<Value>> {
        let mut v = Vec::with_capacity((n as usize).min(b.len() - *pos));
        for _ in 0..n {
            v.push(decode(b, pos)?);
        }
        Ok(v)
    };
    Ok(match tag {
        0 | 1 => Value::Bool(tag == 1),
        2 => {
            let z = get_var(b, pos)?;
            Value::Int(((z >> 1) as i64) ^ -((z & 1) as i64))
        }
        3 => Value::Str(get_var(b, pos)? as u32),
        4 => Value::Model(get_var(b, pos)? as u32),
        5 | 6 => {
            get_var(b, pos)?; // the span (see begin_span)
            let n = get_var(b, pos)?;
            let xs: Arc<[Value]> = many(pos, n)?.into();
            if tag == 5 { Value::Set(xs) } else { Value::Seq(xs) }
        }
        7 => {
            get_var(b, pos)?; // the span (see begin_span)
            let n = get_var(b, pos)?;
            let start = *pos;
            for _ in 0..n {
                skip(b, pos)?;
            }
            let enc = &b[start..*pos];
            let slot = bytes_hash(enc) as usize % KEY_SLOTS;
            // no borrow held across the decode: keys may be records
            let hit = KEYS.with(|c| match &c.borrow()[slot] {
                Some((k, v)) if **k == *enc => Some(v.clone()),
                _ => None,
            });
            let keys = match hit {
                Some(k) => k,
                None => {
                    let keys: Arc<[Value]> = many(&mut start.clone(), n)?.into();
                    KEYS.with(|c| c.borrow_mut()[slot] = Some((enc.into(), keys.clone())));
                    keys
                }
            };
            let vals = many(pos, n)?;
            Value::Func(Arc::new(Func::new(keys, vals.into())))
        }
        t => return Err(format!("bad value tag {t} in a queue block")),
    })
}

const KEY_SLOTS: usize = 256;

thread_local! {
    /// Function domains, by their encoding: nearly every function in a
    /// state ranges over one of a few sets (the processes, the CPUs), and
    /// decoding built each one's keys anew. A decoded value stays on its
    /// worker until it is encoded again, so the shared keys' counts do not
    /// bounce between cores.
    static KEYS: std::cell::RefCell<Vec<Option<(Box<[u8]>, Arc<[Value]>)>>> = std::cell::RefCell::new(vec![None; KEY_SLOTS]);
}

/// Step over the value encoded at `pos` without building it.
fn skip(b: &[u8], pos: &mut usize) -> R<()> {
    let tag = *b.get(*pos).ok_or("truncated queue block")?;
    *pos += 1;
    match tag {
        0 | 1 => {}
        2..=4 => {
            get_var(b, pos)?;
        }
        5..=7 => {
            let len = get_var(b, pos)? as usize;
            if len > b.len() - *pos {
                return Err("truncated queue block".into());
            }
            *pos += len;
        }
        t => return Err(format!("bad value tag {t} in a queue block")),
    }
    Ok(())
}

/// States as a block of a BFS level holds them (for another node's level).
pub fn encode_block(states: &[(u64, State)], out: &mut Vec<u8>) {
    encode_states(states, out)
}

fn encode_states(states: &[(u64, State)], out: &mut Vec<u8>) {
    // where each variable of the state before was written: successors of
    // one state come in runs, and a compound value they share is copied
    let mut prev: Option<&State> = None;
    let mut spans = Vec::new();
    for (idx, st) in states {
        put_var(out, *idx);
        spans.resize(st.len(), (0, 0));
        for (i, v) in st.iter().enumerate() {
            let start = out.len();
            match prev {
                Some(p) if matches!(v, Value::Set(_) | Value::Seq(_) | Value::Func(_)) && same(v, &p[i]) => {
                    let (s, e) = spans[i];
                    out.extend_from_within(s..e);
                }
                _ => encode(v, out),
            }
            spans[i] = (start, out.len());
        }
        prev = Some(st);
    }
}

pub fn decode_states(b: &[u8], count: usize, nvars: usize, out: &mut Vec<(u64, State)>) -> R<()> {
    let mut pos = 0;
    // where each variable of the state before sits in `b`: a block's
    // states come in runs of siblings, mostly equal byte for byte, and an
    // equal one shares that state's value
    let mut prev = vec![(0usize, 0usize); nvars];
    for n in 0..count {
        let idx = get_var(b, &mut pos)?;
        let mut st = Vec::with_capacity(nvars);
        for (i, span) in prev.iter_mut().enumerate() {
            let start = pos;
            let tag = *b.get(pos).ok_or("truncated queue block")?;
            if !(5..=7).contains(&tag) {
                st.push(decode(b, &mut pos)?);
            } else {
                skip(b, &mut pos)?;
                if n > 0 && b[start..pos] == b[span.0..span.1] {
                    st.push(out.last().unwrap().1[i].clone());
                } else {
                    st.push(intern(tag, b, start, pos)?);
                }
            }
            *span = (start, pos);
        }
        out.push((idx, st.into_boxed_slice()));
    }
    Ok(())
}

// ---- BFS levels ---------------------------------------------------------

#[derive(Clone, Copy)]
pub struct Block {
    pub off: u64,
    pub len: u64,
    pub count: u64,
}

/// Serialized states held in memory.
pub struct MemBlock {
    pub bytes: Vec<u8>,
    pub count: u64,
}

/// One BFS level: blocks of serialized states in memory, then blocks in a
/// file. States are kept serialized even in memory: a worker decodes its
/// own private copy, where a shared tree would have every worker bumping
/// the same reference counts across cores (LeanScopedSyncHolds at 4
/// workers: 6.15 s holding trees, 5.34 s decoding), and the budget counts
/// real bytes.
#[derive(Default)]
pub struct Level {
    pub mem: Vec<MemBlock>,
    pub blocks: Vec<Block>,
    pub file: Option<(File, PathBuf)>,
}

impl Level {
    pub fn len(&self) -> u64 {
        self.mem.iter().map(|b| b.count).sum::<u64>() + self.blocks.iter().map(|b| b.count).sum::<u64>()
    }
    /// What one of its states takes in memory decoded (`state_bytes`), on
    /// average over the first few of its first block; None if it has none.
    pub fn state_mem(&self, nvars: usize) -> R<Option<u64>> {
        let mut out = Vec::new();
        if !self.mem.is_empty() {
            self.read_mem(0, nvars, &mut out)?;
        } else if let Some(b) = self.blocks.first() {
            self.read(b, nvars, &mut out)?;
        }
        let n = out.len().min(64);
        Ok((n > 0).then(|| out[..n].iter().map(|(_, s)| state_bytes(s) as u64).sum::<u64>() / n as u64))
    }
    /// Append states as one block in memory.
    pub fn push_mem(&mut self, states: &[(u64, State)]) {
        if states.is_empty() {
            return;
        }
        let mut bytes = Vec::new();
        encode_states(states, &mut bytes);
        self.mem.push(MemBlock { bytes, count: states.len() as u64 });
    }
    pub fn read_mem(&self, i: usize, nvars: usize, out: &mut Vec<(u64, State)>) -> R<()> {
        let b = &self.mem[i];
        decode_states(&b.bytes, b.count as usize, nvars, out)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn read(&self, b: &Block, nvars: usize, out: &mut Vec<(u64, State)>) -> R<()> {
        let mut buf = vec![0u8; b.len as usize];
        io("queue file", self.file.as_ref().unwrap().0.read_exact_at(&mut buf, b.off))?;
        decode_states(&buf, b.count as usize, nvars, out)
    }
    /// The level's file is no longer needed (a checkpoint keeps its own
    /// link to it).
    pub fn discard(self) {
        if let Some((_, p)) = self.file {
            if !p.as_os_str().is_empty() {
                let _ = fs::remove_file(p);
            }
        }
    }
}

/// The next level, as the workers produce it.
pub struct LevelWriter<'a> {
    meta: &'a Meta,
    name: String,
    budget: u64,
    mem_bytes: AtomicU64,
    /// a batch has gone to disk: every later one follows it, so the level
    /// is read back (memory, then blocks) in the order it was written —
    /// under SYMMETRY which state stands for an orbit depends on that
    /// order, and a small last batch slipping back under the budget
    /// changed TLC-exact counts (found by flint-27 on ForgeSyncRewind)
    spilled: std::sync::atomic::AtomicBool,
    mem: Mutex<Vec<MemBlock>>,
    /// the level's file, opened by the first batch that spills
    file: OnceLock<(File, PathBuf)>,
    /// (bytes reserved in the file, the blocks in the order reserved)
    disk: Mutex<(u64, Vec<Block>)>,
}

impl<'a> LevelWriter<'a> {
    pub fn new(meta: &'a Meta, depth: usize, budget: u64) -> LevelWriter<'a> {
        LevelWriter {
            meta,
            name: format!("queue-{depth}.bin"),
            budget,
            mem_bytes: AtomicU64::new(0),
            spilled: std::sync::atomic::AtomicBool::new(false),
            mem: Mutex::new(Vec::new()),
            file: OnceLock::new(),
            disk: Mutex::new((0, Vec::new())),
        }
    }
    /// Hand over a worker's batch, serialized: kept in memory while the
    /// level's bytes are under the budget, else written out as a block.
    /// The locks cover only the bookkeeping: copying the bytes, the write
    /// and dropping the batch's states happen outside them (L4W3,
    /// 2026-10-06: with the write and the drop under the disk lock, 176 of
    /// 192 workers waited on it once a level spilled).
    pub fn push(&self, batch: &mut Vec<(u64, State)>, enc: &mut Vec<u8>) -> R<()> {
        if batch.is_empty() {
            return Ok(());
        }
        enc.clear();
        encode_states(batch, enc);
        let n = enc.len() as u64;
        let count = batch.len() as u64;
        if !self.spilled.load(Ordering::Relaxed) {
            if self.mem_bytes.fetch_add(n, Ordering::Relaxed) + n <= self.budget {
                let block = MemBlock { bytes: enc.clone(), count };
                self.mem.lock().unwrap().push(block);
                batch.clear();
                return Ok(());
            }
            self.mem_bytes.fetch_sub(n, Ordering::Relaxed);
            self.spilled.store(true, Ordering::Relaxed);
        }
        self.write(enc, count)?;
        batch.clear();
        Ok(())
    }
    /// A block encoded elsewhere (another node of a cluster), kept as it is.
    pub fn push_encoded(&self, bytes: Vec<u8>, count: u64) -> R<()> {
        if count == 0 {
            return Ok(());
        }
        let n = bytes.len() as u64;
        if !self.spilled.load(Ordering::Relaxed) {
            if self.mem_bytes.fetch_add(n, Ordering::Relaxed) + n <= self.budget {
                self.mem.lock().unwrap().push(MemBlock { bytes, count });
                return Ok(());
            }
            self.mem_bytes.fetch_sub(n, Ordering::Relaxed);
            self.spilled.store(true, Ordering::Relaxed);
        }
        self.write(&bytes, count)
    }
    /// A block to the level's file.
    fn write(&self, enc: &[u8], count: u64) -> R<()> {
        let n = enc.len() as u64;
        // reserve the block's place in the file; blocks stay in the order
        // reserved, and the level is read only after every write is done
        let off = {
            let mut d = self.disk.lock().unwrap();
            if self.file.get().is_none() {
                let p = self.meta.path(&self.name)?;
                let f = io("queue file", OpenOptions::new().create(true).truncate(true).read(true).write(true).open(&p))?;
                let _ = self.file.set((f, p));
            }
            let off = d.0;
            d.0 += n;
            d.1.push(Block { off, len: n, count });
            off
        };
        io("queue file", self.file.get().unwrap().0.write_all_at(enc, off))
    }
    pub fn finish(self) -> Level {
        let (_, blocks) = self.disk.into_inner().unwrap();
        let file = self.file.into_inner();
        Level { mem: self.mem.into_inner().unwrap(), blocks, file }
    }
}

// ---- checkpoints --------------------------------------------------------

pub struct Snapshot {
    pub depth: usize,
    pub generated: u64,
    pub level: Level,
    /// with liveness properties: each graph log's (bytes, records) at the
    /// checkpoint, and the initial states' keys
    pub graph_logs: Vec<(u64, u64)>,
    pub graph_inits: Vec<u64>,
}

/// Write a checkpoint of the search as it stands before expanding
/// `level`: into `ckpt.tmp`, then swapped in for `ckpt`.
pub fn checkpoint(
    meta: &Meta,
    source_hash: u64,
    fps: &FpSet,
    trace: &Trace,
    depth: usize,
    generated: u64,
    level: &Level,
    graph: Option<(Vec<(u64, u64)>, &[u64])>,
) -> R<()> {
    let tmp = meta.path("ckpt.tmp")?;
    let _ = fs::remove_dir_all(&tmp);
    io("checkpoint", fs::create_dir_all(&tmp))?;
    fps.save(&tmp)?;
    let mut lens = Vec::new();
    for l in &trace.logs {
        let mut l = l.lock().unwrap();
        l.flush(meta)?;
        if let Some(f) = &l.file {
            io("sync", f.sync_all())?;
        }
        lens.push(l.flushed);
    }
    // the level: its memory blocks written out; blocks already on disk linked
    let mut f = BufWriter::new(io("checkpoint", File::create(tmp.join("queue-mem.bin")))?);
    for b in &level.mem {
        io("checkpoint", f.write_all(&b.bytes))?;
    }
    io("checkpoint", f.flush())?;
    io("sync", f.get_ref().sync_all())?;
    if let Some((qf, p)) = &level.file {
        io("sync", qf.sync_all())?;
        // an empty path: the level was recovered from the current checkpoint
        let src = if p.as_os_str().is_empty() { meta.dir.join("ckpt").join("queue-disk.bin") } else { p.clone() };
        io("checkpoint", fs::hard_link(src, tmp.join("queue-disk.bin")))?;
    }
    let mut m = String::new();
    m += &format!("source_hash {source_hash}\nqueue_format {QUEUE_FORMAT}\ndepth {depth}\ngenerated {generated}\n");
    for b in &level.mem {
        m += &format!("memblock {} {}\n", b.bytes.len(), b.count);
    }
    if let Some((lens, inits)) = &graph {
        // the graph logs are cut here on recovery; they must be on disk
        for slot in 0..lens.len() {
            if let Ok(f) = File::open(meta.dir.join(format!("graph-{slot}.bin"))) {
                io("sync", f.sync_all())?;
            }
        }
        for (len, records) in lens {
            m += &format!("graphlog {len} {records}\n");
        }
        for k in inits.iter() {
            m += &format!("graphinit {k}\n");
        }
    }
    m += &format!("trace {}\n", lens.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" "));
    for b in &level.blocks {
        m += &format!("block {} {} {}\n", b.off, b.len, b.count);
    }
    let mut f = io("checkpoint", File::create(tmp.join("meta.txt")))?;
    io("checkpoint", f.write_all(m.as_bytes()))?;
    io("sync", f.sync_all())?;
    let ck = meta.dir.join("ckpt");
    let old = meta.dir.join("ckpt.old");
    let _ = fs::remove_dir_all(&old);
    if ck.exists() {
        io("checkpoint", fs::rename(&ck, &old))?;
    }
    io("checkpoint", fs::rename(&tmp, &ck))?;
    let _ = fs::remove_dir_all(&old);
    if let Ok(d) = File::open(&meta.dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// Is there a checkpoint in `dir`, written for these sources?
pub fn check_recoverable(dir: &Path, source_hash: u64) -> R<()> {
    let m = dir.join("ckpt").join("meta.txt");
    let text = io(&format!("no checkpoint to recover ({})", m.display()), fs::read_to_string(&m))?;
    match text.lines().find_map(|l| l.strip_prefix("source_hash ")) {
        Some(h) if h.trim() == source_hash.to_string() => {}
        _ => return Err(format!("the checkpoint in {} was written for different sources (spec or cfg changed); refusing to recover", dir.display())),
    }
    match text.lines().find_map(|l| l.strip_prefix("queue_format ")) {
        Some(f) if f.trim() == QUEUE_FORMAT.to_string() => Ok(()),
        _ => Err(format!("the checkpoint in {} keeps its queue in another format (an older tla-mc); refusing to recover", dir.display())),
    }
}

/// The encoding of queued states, as checkpoints record it: 2 since compound
/// values carry their length (see `begin_span`).
const QUEUE_FORMAT: u64 = 2;

/// Load the checkpoint in `meta.dir`: fills `fps`, truncates and reopens
/// the trace logs, and returns the level to expand next.
pub fn recover(meta: &Meta, source_hash: u64, nvars: usize, fps: &FpSet, trace: &mut Trace) -> R<Snapshot> {
    let ck = meta.dir.join("ckpt");
    let text = io(&format!("reading {}", ck.join("meta.txt").display()), fs::read_to_string(ck.join("meta.txt")))?;
    let (mut depth, mut generated, mut nmem, mut lens, mut blocks) = (0, 0, 0, Vec::new(), Vec::new());
    let mut format_ok = false;
    let mut memblocks: Vec<(u64, u64)> = Vec::new();
    let (mut graph_logs, mut graph_inits) = (Vec::new(), Vec::new());
    for line in text.lines() {
        let mut w = line.split_whitespace();
        let key = w.next().unwrap_or("");
        let nums: Vec<u64> = w.map(|x| x.parse().map_err(|_| format!("bad checkpoint line: {line}"))).collect::<R<_>>()?;
        match key {
            "source_hash" if nums[0] != source_hash => {
                return Err("the checkpoint was written for different sources (spec or cfg changed); refusing to recover".into());
            }
            "source_hash" => {}
            "queue_format" if nums[0] == QUEUE_FORMAT => format_ok = true,
            "queue_format" => return Err("the checkpoint keeps its queue in another format (an older tla-mc); refusing to recover".into()),
            "depth" => depth = nums[0] as usize,
            "generated" => generated = nums[0],
            // an older checkpoint: the memory part as one run of states
            "mem" => nmem = nums[0] as usize,
            "memblock" => memblocks.push((nums[0], nums[1])),
            "graphlog" => graph_logs.push((nums[0], nums[1])),
            "graphinit" => graph_inits.push(nums[0]),
            "trace" => lens = nums,
            "block" => blocks.push(Block { off: nums[0], len: nums[1], count: nums[2] }),
            _ => return Err(format!("bad checkpoint line: {line}")),
        }
    }
    if !format_ok {
        return Err("the checkpoint keeps its queue in another format (an older tla-mc); refusing to recover".into());
    }
    *meta.made.lock().unwrap() = true;
    fps.load(&ck)?;
    if trace.logs.len() < lens.len() {
        let cap = trace.logs[0].lock().unwrap().cap;
        for slot in trace.logs.len()..lens.len() {
            trace.logs.push(Mutex::new(Log { slot, node: 0, file: None, flushed: 0, buf: Vec::new(), cap }));
        }
    }
    for (slot, &len) in lens.iter().enumerate() {
        let p = meta.dir.join(format!("trace-{slot}.bin"));
        if len == 0 {
            // records written after the checkpoint are not part of it
            let _ = fs::remove_file(&p);
            continue;
        }
        let f = io("trace log", OpenOptions::new().read(true).append(true).open(&p))?;
        io("trace log", f.set_len(len * 16))?;
        let mut l = trace.logs[slot].lock().unwrap();
        l.file = Some(f);
        l.flushed = len;
    }
    let buf = io("checkpoint", fs::read(ck.join("queue-mem.bin")))?;
    let mut mem = Vec::new();
    if nmem > 0 {
        // check it decodes, then keep it as one block
        decode_states(&buf, nmem, nvars, &mut Vec::new())?;
        mem.push(MemBlock { bytes: buf, count: nmem as u64 });
    } else {
        let mut at = 0usize;
        for (len, count) in memblocks {
            let end = at + len as usize;
            let bytes = buf.get(at..end).ok_or("checkpoint: queue-mem.bin is shorter than its blocks")?.to_vec();
            mem.push(MemBlock { bytes, count });
            at = end;
        }
    }
    let file = if blocks.is_empty() {
        None
    } else {
        // read through the checkpoint's own link; never deleted by the run
        let p = ck.join("queue-disk.bin");
        Some((io("checkpoint", File::open(&p))?, PathBuf::new()))
    };
    Ok(Snapshot { depth, generated, level: Level { mem, blocks, file }, graph_logs, graph_inits })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `n` distinct keys spread over every shard (splitmix64).
    fn keys(n: usize) -> Vec<u64> {
        let mut x = 0x2545_F491_4F6C_DD1Du64;
        (0..n)
            .map(|_| {
                x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
                let mut z = x;
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                (z ^ (z >> 31)).max(1)
            })
            .collect()
    }

    fn table_len(fps: &FpSet) -> usize {
        let _one = fps.round.lock().unwrap();
        // SAFETY: `round` is held, so no round is on
        unsafe { (&*fps.shards[0].mem.get()).len() }
    }

    fn test_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tla-mc-fpset-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    /// Every thread puts every key, each from its own place in the list:
    /// how many of the puts were told the key was new. `block` 0: each put
    /// an operation of its own. Otherwise as a worker does it: the thread's
    /// access held for `block` keys at a time, a poll between two keys. Odd
    /// threads use `FpSet`'s own calls when `mixed`.
    fn put_from_threads(fps: &FpSet, ks: &[u64], threads: usize, block: usize, mixed: bool) -> u64 {
        let new = AtomicU64::new(0);
        std::thread::scope(|s| {
            for t in 0..threads {
                let new = &new;
                s.spawn(move || {
                    let from = ks.len() / threads * t;
                    let block = if mixed && t % 2 == 1 { 0 } else { block };
                    let mut acc = fps.access();
                    let mut mine = 0;
                    for i in 0..ks.len() {
                        if block > 0 {
                            if i % block == 0 {
                                acc.release();
                                acc.hold();
                            } else {
                                acc.poll();
                            }
                        }
                        let k = ks[(from + i) % ks.len()];
                        let (put, there) = if block > 0 { (acc.insert(k).unwrap(), acc.contains(k).unwrap()) } else { (fps.insert(k).unwrap(), fps.contains(k).unwrap()) };
                        assert!(there);
                        mine += put as u64;
                    }
                    acc.release();
                    new.fetch_add(mine, Ordering::Relaxed);
                });
            }
        });
        new.load(Ordering::Relaxed)
    }

    #[test]
    fn threads_putting_the_same_keys_find_each_new_once_while_the_tables_grow() {
        // tables of 16 slots a shard, 1,600,000 keys from eight threads:
        // the tables double eight times under them. Each put an operation
        // of its own; then every thread holding its access for 256 keys at
        // a time, as a worker does; then half of them each way
        let ks = keys(1_600_000);
        for (block, mixed) in [(0, false), (256, false), (256, true)] {
            let fps = FpSet::sized(16, usize::MAX / 2, PathBuf::new());
            assert_eq!(put_from_threads(&fps, &ks, 8, block, mixed), ks.len() as u64);
            assert_eq!(fps.len(), ks.len());
            assert_eq!(table_len(&fps), 4096);
            assert_eq!(fps.spills.load(Ordering::Relaxed), 0);
            assert!(ks.iter().all(|&k| fps.contains(k).unwrap() && !fps.insert(k).unwrap()));
            assert!(!fps.contains(0x1234_5678_9ABC_DEF0).unwrap());
            assert_eq!(fps.len(), ks.len());
        }
    }

    #[test]
    fn threads_putting_the_same_keys_find_each_new_once_while_the_tables_spill() {
        // a budget of 64 slots a shard: nothing grows, and the tables go to
        // their files each time they are three quarters full, five times;
        // the threads hold their access for 256 keys at a time, or half do
        let ks = keys(250_000);
        for mixed in [false, true] {
            let dir = test_dir(if mixed { "spill-mixed" } else { "spill" });
            let fps = FpSet::sized(64, 64, dir.clone());
            assert_eq!(put_from_threads(&fps, &ks, 6, 256, mixed), ks.len() as u64);
            assert_eq!(fps.len(), ks.len());
            assert_eq!(table_len(&fps), 64);
            assert!(fps.spills.load(Ordering::Relaxed) >= 4 * SHARDS as u64);
            assert!(ks.iter().all(|&k| fps.contains(k).unwrap() && !fps.insert(k).unwrap()));
            assert!(!fps.contains(0x1234_5678_9ABC_DEF0).unwrap());
            assert_eq!(fps.len(), ks.len());
            drop(fps);
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn an_access_held_or_not_gives_the_same_answers() {
        let fps = FpSet::default();
        let ks = keys(3000);
        let mut acc = fps.access();
        // not held: each call by itself
        assert!(ks[..1000].iter().all(|&k| !acc.contains(k).unwrap() && acc.insert(k).unwrap() && acc.contains(k).unwrap()));
        acc.hold();
        acc.hold();
        assert!(ks[..1000].iter().all(|&k| acc.contains(k).unwrap() && !acc.insert(k).unwrap()));
        assert!(ks[1000..].iter().all(|&k| !acc.contains(k).unwrap() && acc.insert(k).unwrap()));
        acc.poll();
        // a fingerprint of 0 is kept as 1
        assert!(acc.insert(0).unwrap() && acc.contains(1).unwrap() && !acc.insert(1).unwrap());
        acc.release();
        acc.release();
        // released, the set is free for a round and for its length
        assert_eq!(fps.len(), 3001);
        drop(acc);
        assert!(ks.iter().all(|&k| fps.contains(k).unwrap()));
    }

    #[test]
    fn a_shard_that_fills_ahead_of_the_others_makes_room() {
        // every key in shard 0 (the top ten bits clear): the count of all
        // the tables never asks for a round, the full table does
        let ks: Vec<u64> = keys(5000).into_iter().map(|k| (k >> 10).max(1)).collect();
        let fps = FpSet::default();
        assert!(ks.iter().all(|&k| fps.insert(k).unwrap()));
        assert_eq!(table_len(&fps), 8192);
        assert_eq!(fps.len(), 5000);
        assert!(ks.iter().all(|&k| fps.contains(k).unwrap() && !fps.insert(k).unwrap()));
        // at the budget it is spilled instead, alone
        let dir = test_dir("one-shard");
        let fps = FpSet::new((SHARDS * 8 * 1024) as u64, dir.clone());
        assert!(ks[..3000].iter().all(|&k| fps.insert(k).unwrap()));
        assert_eq!(table_len(&fps), 1024);
        assert_eq!(fps.spills.load(Ordering::Relaxed), 2);
        assert_eq!(fps.len(), 3000);
        assert!(ks[..3000].iter().all(|&k| fps.contains(k).unwrap() && !fps.insert(k).unwrap()));
        assert!(!fps.contains(ks[3000]).unwrap());
        drop(fps);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_saved_set_loads_with_what_was_in_memory_and_on_disk() {
        let (dir, ck, dir2) = (test_dir("save"), test_dir("save-ckpt"), test_dir("save-load"));
        let fps = FpSet::sized(64, 64, dir.clone());
        let ks = keys(120_000);
        assert_eq!(put_from_threads(&fps, &ks, 4, 0, false), ks.len() as u64);
        let spills = fps.spills.load(Ordering::Relaxed);
        assert!(spills >= SHARDS as u64);
        fs::create_dir_all(&ck).unwrap();
        fps.save(&ck).unwrap();
        // some of it was still in memory
        assert!(fs::metadata(ck.join("fps.bin")).unwrap().len() > 0);
        let back = FpSet::sized(64, 64, dir2.clone());
        back.load(&ck).unwrap();
        assert_eq!(back.len(), ks.len());
        assert!(ks.iter().all(|&k| back.contains(k).unwrap() && !back.insert(k).unwrap()));
        assert!(back.insert(0x1234_5678_9ABC_DEF0).unwrap());
        assert_eq!(back.len(), ks.len() + 1);
        // the set saved goes on as it was
        assert!(ks.iter().all(|&k| fps.contains(k).unwrap()));
        assert_eq!(fps.len(), ks.len());
        drop((fps, back));
        for d in [dir, ck, dir2] {
            let _ = fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn the_tables_fill_to_their_budget_not_to_the_power_of_two_under_it() {
        // 1500 slots a shard: the tables went to 1024 and spilled at 768
        let mem = (SHARDS * 8 * 1500) as u64;
        let held = SHARDS * 1125;
        assert_eq!(fp_capacity(mem), Some((held as u64, mem)));
        let dir = test_dir("budget");
        let fps = FpSet::new(mem, dir.clone());
        let ks = keys(held + FLUSH as usize);
        assert!(ks[..held].iter().all(|&k| fps.insert(k).unwrap()));
        assert_eq!(fps.spills.load(Ordering::Relaxed), 0, "1125 keys a shard fill 3/4 of 1500 slots");
        assert_eq!(table_len(&fps), 1500);
        // the thread's next count of its inserts finds the tables over, and
        // every shard goes to its file; every key is still there, once
        assert!(ks[held..].iter().all(|&k| fps.insert(k).unwrap()));
        assert_eq!(fps.spills.load(Ordering::Relaxed), SHARDS as u64);
        assert_eq!(table_len(&fps), 1500);
        assert!(ks.iter().step_by(97).all(|&k| fps.contains(k).unwrap() && !fps.insert(k).unwrap()));
        assert_eq!(fps.len(), ks.len());
        drop(fps);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_states_bytes_are_its_slots_and_everything_they_point_to() {
        let v = std::mem::size_of::<Value>();
        let arc = 2 * std::mem::size_of::<usize>();
        let ints = |n: i64| -> Arc<[Value]> { (0..n).map(Value::Int).collect::<Vec<_>>().into() };
        let f = Value::Func(Arc::new(Func::new(ints(2), ints(2).to_vec().into())));
        let st = [Value::Int(7), Value::Set(ints(3)), f];
        let want = 3 * v + (arc + 3 * v) + (arc + std::mem::size_of::<Func>() + arc + 2 * v + 2 * v);
        assert_eq!(state_bytes(&st), want);
        // the flint models' 89 variables of small values: over 2 KB decoded,
        // where they encode to a few hundred bytes
        assert_eq!(state_bytes(&vec![Value::Bool(false); 89]), 89 * v);
        assert!(89 * v > 2000);
    }

    #[test]
    fn the_budget_of_the_flint_runs() {
        // -fpmem 16000 now fills its 16 GB; 16384 and 32768 as before
        let mb = |m: u64| m << 20;
        assert_eq!(fp_capacity(mb(16000)).unwrap().0, 1024 * 1_536_000);
        assert_eq!(fp_capacity(mb(16384)).unwrap().0, 1024 * 1_572_864);
        assert_eq!(fp_capacity(mb(32768)).unwrap().0, 1024 * 3_145_728);
        assert_eq!(fp_capacity(u64::MAX), None);
    }

    #[test]
    fn keys_that_differ_only_in_their_low_bits_spread_over_the_table() {
        // a shard's keys on one cluster node share their top and middle
        // bits: probes stay short at 3/4 full
        let t = table(1500);
        let base = 0x0001_2345_u64 << 40;
        let ks: Vec<u64> = (1..=1100u64).map(|x| base | x << 3).collect();
        for &k in &ks {
            let Find::Empty(i) = find(&t, k) else { panic!("{k:x} in the table before it was put") };
            assert_eq!(claim(&t, k, i), Some(true));
        }
        let len = t.len();
        let probes: usize = ks.iter().map(|&k| (t.iter().position(|x| x.load(Ordering::Relaxed) == k).unwrap() + len - slot(k, len)) % len + 1).sum();
        assert!(probes < ks.len() * 4, "{probes} probes for {} keys", ks.len());
        assert!(ks.iter().all(|&k| matches!(find(&t, k), Find::There)));
        assert!(!matches!(find(&t, base | 1 << 3 | 1), Find::There));
    }

    #[test]
    fn encode_decode_round_trip_with_long_spans() {
        let ints = |n: i64| Value::Seq((0..n).map(Value::Int).collect::<Vec<_>>().into());
        let func = |n: i64| {
            let keys: Arc<[Value]> = (0..n).map(Value::Int).collect::<Vec<_>>().into();
            Value::Func(Arc::new(Func::new(keys, (0..n).map(|i| ints(i % 5)).collect::<Vec<_>>().into())))
        };
        // spans under 128 bytes, just over, and far over (a two-byte length)
        for v in [ints(3), ints(100), func(4), func(60), Value::Seq(vec![func(30), ints(200), Value::Bool(true)].into())] {
            let mut out = Vec::new();
            encode(&v, &mut out);
            let (mut p, mut q) = (0, 0);
            assert_eq!(decode(&out, &mut p).unwrap(), v);
            skip(&out, &mut q).unwrap();
            assert_eq!((p, q), (out.len(), out.len()));
        }
    }
}
