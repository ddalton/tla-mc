//! A cluster whose nodes hold no received state in memory (`-inbox-mem 0`):
//! every state frame a peer sends goes through the inbox file and back. The
//! search must be the one a single machine makes, to the state, and a
//! violation's counterexample must come back across the nodes. And a node
//! whose search stops because it lost a peer must still remove its inbox
//! file. Three processes on this machine, interpreted.

use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

const SPEC: &str = r#"---- MODULE InboxToy ----
EXTENDS Naturals
CONSTANT Lim
VARIABLES x, y, z
Init == x = 0 /\ y = 0 /\ z = 0
Next == \/ x < 30 /\ x' = x + 1 /\ UNCHANGED <<y, z>>
        \/ y < 30 /\ y' = y + 1 /\ UNCHANGED <<x, z>>
        \/ z < 30 /\ z' = z + 1 /\ UNCHANGED <<x, y>>
        \/ x > 0 /\ y > 0 /\ x' = x - 1 /\ y' = y - 1 /\ UNCHANGED z
Inv == x + y + z <= Lim
====
"#;

/// One state a level, without end: a search that runs until it is stopped.
const ENDLESS: &str = r#"---- MODULE InboxEndless ----
EXTENDS Naturals
VARIABLE x
Init == x = 0
Next == x' = x + 1
====
"#;

fn cfg(lim: u32) -> String {
    format!("INIT Init\nNEXT Next\nCHECK_DEADLOCK FALSE\nCONSTANT Lim = {lim}\nINVARIANT Inv\n")
}

fn output(out: std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

fn single(dir: &Path, cfg_name: &str) -> String {
    output(
        Command::new(env!("CARGO_BIN_EXE_tla-mc"))
            .current_dir(dir)
            .args(["-workers", "2", "-metadir", "meta-single", "-config", cfg_name, "InboxToy.tla"])
            .output()
            .expect("spawn"),
    )
}

/// Ports below 32768 (the README's advice), 16 apart for each test run.
fn ports() -> u16 {
    20000 + (std::process::id() % 700) as u16 * 16
}

/// Node `k` of 3, every frame it receives through its inbox file; its
/// metadir is `meta-<cfg>-<k>`, its output in `<cfg>-<k>.out`.
fn node(dir: &Path, spec: &str, cfg_name: &str, base_port: u16, k: u16) -> Child {
    let addrs = (0..3).map(|k| format!("127.0.0.1:{}", base_port + k)).collect::<Vec<_>>().join(",");
    let log = std::fs::File::create(dir.join(format!("{cfg_name}-{k}.out"))).unwrap();
    Command::new(env!("CARGO_BIN_EXE_tla-mc"))
        .current_dir(dir)
        .args(["-cluster", &addrs, "-node", &k.to_string(), "-workers", "2", "-inbox-mem", "0"])
        .args(["-metadir", &format!("meta-{cfg_name}-{k}"), "-config", cfg_name, spec])
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .expect("spawn")
}

/// Nodes, killed if still running when the test ends, passed or not.
struct Running(Vec<Child>);

impl Drop for Running {
    fn drop(&mut self) {
        for c in &mut self.0 {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn node_output(dir: &Path, cfg_name: &str, k: u16) -> String {
    std::fs::read_to_string(dir.join(format!("{cfg_name}-{k}.out"))).unwrap()
}

/// Every node's output, node 0's first.
fn cluster(dir: &Path, cfg_name: &str, base_port: u16) -> Vec<String> {
    let nodes: Vec<Child> = (0..3).map(|k| node(dir, "InboxToy.tla", cfg_name, base_port, k)).collect();
    for mut c in nodes {
        c.wait().expect("wait");
    }
    (0..3).map(|k| node_output(dir, cfg_name, k)).collect()
}

/// "G states generated, D distinct states found. Depth N", without the time.
fn counts(out: &str) -> &str {
    let l = line_with(out, "distinct states found");
    l.find(". Checked").map_or(l, |i| &l[..i])
}

fn line_with<'a>(out: &'a str, pat: &str) -> &'a str {
    out.lines().find(|l| l.contains(pat)).unwrap_or_else(|| panic!("no line with {pat:?} in:\n{out}"))
}

#[test]
fn a_cluster_with_its_inbox_on_disk_searches_as_one_machine_does() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cluster-inbox-spill");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("InboxToy.tla"), SPEC).unwrap();
    std::fs::write(dir.join("Holds.cfg"), cfg(90)).unwrap();
    std::fs::write(dir.join("Fails.cfg"), cfg(59)).unwrap();
    let base = ports();

    // holds: the same distinct states and depth as one machine
    let one = single(&dir, "Holds.cfg");
    let all = cluster(&dir, "Holds.cfg", base);
    assert!(one.contains("No error has been found"), "{one}");
    assert!(all[0].contains("No error has been found"), "{}", all[0]);
    assert_eq!(counts(&all[0]), counts(&one));
    assert!(line_with(&one, "distinct states found").contains("29791 distinct states found"), "{one}");
    // every frame went through the inbox file, and the file is gone after
    let spilled = all.iter().filter(|o| o.contains("went to the inbox file")).count();
    assert!(spilled >= 2, "frames must have gone to the inbox file:\n{}", all.join("\n----\n"));
    for k in 0..3 {
        assert!(!dir.join(format!("meta-Holds.cfg-{k}/inbox-node{k}")).exists(), "node {k} left its inbox file");
    }

    // fails: the violation, at the depth one machine finds it, with a
    // counterexample of as many states
    let one = single(&dir, "Fails.cfg");
    let all = cluster(&dir, "Fails.cfg", base + 4);
    assert!(one.contains("Invariant Inv is violated"), "{one}");
    assert!(all[0].contains("Invariant Inv is violated"), "{}", all[0]);
    let states = |o: &str| o.lines().filter(|l| l.starts_with("State ")).count();
    assert_eq!(states(&all[0]), states(&one), "counterexample length:\n{}\n----\n{one}", all[0]);
    assert_eq!(states(&one), 61, "{one}");
}

#[test]
fn a_node_that_loses_a_peer_removes_its_inbox_file() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cluster-inbox-lost-peer");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("InboxEndless.tla"), ENDLESS).unwrap();
    std::fs::write(dir.join("Endless.cfg"), "INIT Init\nNEXT Next\n").unwrap();
    let mut nodes = Running((0..3).map(|k| node(&dir, "InboxEndless.tla", "Endless.cfg", ports() + 8, k)).collect());
    let inbox = |k: u16| dir.join(format!("meta-Endless.cfg-{k}/inbox-node{k}"));
    let deadline = Instant::now() + Duration::from_secs(60);

    // once a frame has gone to node 1's or node 2's inbox file, node 0 dies:
    // no FINISH can come, so they stop by losing it
    while !inbox(1).exists() && !inbox(2).exists() {
        assert!(Instant::now() < deadline, "no inbox file after 60 s");
        std::thread::sleep(Duration::from_millis(10));
    }
    nodes.0[0].kill().unwrap();
    nodes.0[0].wait().unwrap();
    for k in 1..3 {
        while nodes.0[k].try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "node {k} still running after node 0 died:\n{}", node_output(&dir, "Endless.cfg", k as u16));
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    for k in 1..3u16 {
        let out = node_output(&dir, "Endless.cfg", k);
        assert!(out.contains("lost node 0"), "node {k}:\n{out}");
        let meta = dir.join(format!("meta-Endless.cfg-{k}"));
        let left: Vec<_> = std::fs::read_dir(&meta).into_iter().flatten().flatten().map(|e| e.file_name()).collect();
        assert!(!meta.exists(), "node {k} left its metadir, with {left:?}:\n{out}");
    }
}
