//! A cluster with one node slow to answer its peers' asks
//! (`TLAMC_ASK_DELAY_US`), the others held to the fewest successors a
//! worker may keep unanswered (`-ask-mem 0`: four batches). The others'
//! workers must wait for answers at that bound rather than ask on (#18,
//! #19), hold no more than it and a batch for each peer (a worker looks
//! between blocks of up to BATCH states, and a state here has one
//! successor, so a block completes at most one batch for each peer), and
//! the search must still be the one a single machine makes. With the default
//! `-ask-mem` nobody waits. Three processes on this machine, interpreted.

use std::path::Path;
use std::process::{Command, Stdio};

/// Wide levels (20,000 states each), so a worker's part of one is several
/// times the bound.
const SPEC: &str = r#"---- MODULE AskToy ----
EXTENDS Naturals
VARIABLES x, y, z
Init == x \in 0..199 /\ y \in 0..99 /\ z = 0
Next == z < 4 /\ z' = z + 1 /\ UNCHANGED <<x, y>>
====
"#;

/// The batch a worker asks about at once (`check::BATCH`).
const BATCH: usize = 256;

fn output(out: std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

/// Ports below 32768 (the README's advice), 8 apart for each test run, and
/// apart from cluster_inbox_spill's.
fn ports() -> u16 {
    31000 + (std::process::id() % 200) as u16 * 8
}

/// Every node's output, node 0's first; node 1 sleeps `delay_us` before it
/// answers each batch of keys.
fn cluster(dir: &Path, name: &str, base_port: u16, delay_us: u32, ask: Option<&str>) -> Vec<String> {
    let addrs = (0..3).map(|k| format!("127.0.0.1:{}", base_port + k)).collect::<Vec<_>>().join(",");
    let nodes: Vec<_> = (0..3u16)
        .map(|k| {
            let mut c = Command::new(env!("CARGO_BIN_EXE_tla-mc"));
            c.current_dir(dir).args(["-cluster", &addrs, "-node", &k.to_string(), "-workers", "2"]);
            if let Some(mb) = ask {
                c.args(["-ask-mem", mb]);
            }
            if k == 1 {
                c.env("TLAMC_ASK_DELAY_US", delay_us.to_string());
            }
            c.args(["-metadir", &format!("meta-{name}-{k}"), "-config", "AskToy.cfg", "AskToy.tla"]);
            c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("spawn")
        })
        .collect();
    nodes.into_iter().map(|c| output(c.wait_with_output().expect("wait"))).collect()
}

/// "G states generated, D distinct states found. Depth N", without the time.
fn counts(out: &str) -> &str {
    let l = out.lines().find(|l| l.contains("distinct states found")).unwrap_or_else(|| panic!("no counts in:\n{out}"));
    l.find(". Checked").map_or(l, |i| &l[..i])
}

/// Each "asks:" line's (limit, the most one worker held).
fn asks(out: &str) -> Vec<(usize, usize)> {
    let num = |l: &str, before: &str| -> usize { l.split(before).next().unwrap().rsplit(' ').next().unwrap().parse().unwrap() };
    out.lines().filter(|l| l.contains(": asks: workers waited")).map(|l| (num(l, " unanswered successors"), l.rsplit(' ').next().unwrap().parse().unwrap())).collect()
}

#[test]
fn askers_wait_at_their_bound_for_a_slow_owner_and_search_as_one_machine_does() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cluster-ask-bound");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("AskToy.tla"), SPEC).unwrap();
    std::fs::write(dir.join("AskToy.cfg"), "INIT Init\nNEXT Next\nCHECK_DEADLOCK FALSE\n").unwrap();
    let one = output(
        Command::new(env!("CARGO_BIN_EXE_tla-mc"))
            .current_dir(&dir)
            .args(["-workers", "2", "-metadir", "meta-single", "-config", "AskToy.cfg", "AskToy.tla"])
            .output()
            .expect("spawn"),
    );
    assert!(one.contains("No error has been found"), "{one}");
    assert!(counts(&one).contains("100000 distinct states found. Depth 5"), "{one}");
    let base = ports();

    // held to four batches a worker: the fast nodes wait for the slow one
    let all = cluster(&dir, "bound", base, 5000, Some("0"));
    assert!(all[0].contains("No error has been found"), "{}", all[0]);
    assert_eq!(counts(&all[0]), counts(&one));
    for k in [0, 2] {
        let a = asks(&all[k]);
        assert!(!a.is_empty(), "node {k} never waited for node 1's answers:\n{}", all[k]);
        for (limit, most) in a {
            assert_eq!(limit, 4 * BATCH, "node {k}:\n{}", all[k]);
            assert!(most <= limit + 2 * BATCH, "node {k} held {most} past {limit} and a batch for each peer:\n{}", all[k]);
        }
    }

    // the default (1024 MB): never at the bound, nobody waits
    let all = cluster(&dir, "default", base + 4, 5000, None);
    assert!(all[0].contains("No error has been found"), "{}", all[0]);
    assert_eq!(counts(&all[0]), counts(&one));
    for (k, out) in all.iter().enumerate() {
        assert!(asks(out).is_empty(), "node {k} waited with the default -ask-mem:\n{out}");
    }
}
