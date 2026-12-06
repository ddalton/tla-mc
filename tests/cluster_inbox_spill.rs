//! A cluster whose nodes hold no received state in memory (`-inbox-mem 0`):
//! every state frame a peer sends goes through the inbox file and back. The
//! search must be the one a single machine makes, to the state, and a
//! violation's counterexample must come back across the nodes. Three
//! processes on this machine, interpreted.

use std::path::Path;
use std::process::{Child, Command, Stdio};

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

/// Every node's output, node 0's first.
fn cluster(dir: &Path, cfg_name: &str, base_port: u16) -> Vec<String> {
    let addrs = (0..3).map(|k| format!("127.0.0.1:{}", base_port + k)).collect::<Vec<_>>().join(",");
    let nodes: Vec<Child> = (0..3)
        .map(|k| {
            Command::new(env!("CARGO_BIN_EXE_tla-mc"))
                .current_dir(dir)
                .args(["-cluster", &addrs, "-node", &k.to_string(), "-workers", "2", "-inbox-mem", "0"])
                .args(["-metadir", &format!("meta-{cfg_name}-{k}"), "-config", cfg_name, "InboxToy.tla"])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn")
        })
        .collect();
    nodes.into_iter().map(|c| output(c.wait_with_output().expect("wait"))).collect()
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
    // ports below 32768 (the README's advice), apart for each test run
    let base = 20000 + (std::process::id() % 2000) as u16 * 8;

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
