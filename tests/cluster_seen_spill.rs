//! The seen set's budget (#19). A run says at the start how many
//! fingerprints its `-fpmem` holds in memory, now the whole budget rather
//! than the power of two under it; and a cluster whose nodes' seen sets
//! spill (`-fpmem 1`: 768 fingerprints a shard) says so on each node,
//! where it happened, and still searches as one machine does. Three
//! processes on this machine, interpreted; a spill holds 1024 shard files
//! open on each.

use std::path::Path;
use std::process::{Command, Stdio};

/// 3,600,000 states, 1,200,000 a node: past 1024 × 768 on each.
const SPEC: &str = r#"---- MODULE SpillToy ----
EXTENDS Naturals
VARIABLES x, y, z
Init == x \in 0..1499 /\ y \in 0..799 /\ z = 0
Next == z < 2 /\ z' = z + 1 /\ UNCHANGED <<x, y>>
====
"#;

fn output(out: std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

fn single(dir: &Path, fpmem: &str) -> String {
    output(
        Command::new(env!("CARGO_BIN_EXE_tla-mc"))
            .current_dir(dir)
            .args(["-workers", "4", "-fpmem", fpmem, "-metadir", &format!("meta-single-{fpmem}"), "-config", "SpillToy.cfg", "SpillToy.tla"])
            .output()
            .expect("spawn"),
    )
}

/// Ports below 32768 (the README's advice), apart from the other cluster
/// tests'.
fn ports() -> u16 {
    29000 + (std::process::id() % 200) as u16 * 4
}

/// "G states generated, D distinct states found. Depth N", without the time.
fn counts(out: &str) -> &str {
    let l = out.lines().find(|l| l.contains("distinct states found")).unwrap_or_else(|| panic!("no counts in:\n{out}"));
    l.find(". Checked").map_or(l, |i| &l[..i])
}

#[test]
fn the_seen_set_says_what_it_holds_and_a_cluster_whose_sets_spill_searches_as_one_machine_does() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cluster-seen-spill");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("SpillToy.tla"), SPEC).unwrap();
    std::fs::write(dir.join("SpillToy.cfg"), "INIT Init\nNEXT Next\nCHECK_DEADLOCK FALSE\n").unwrap();

    // 40 MB: 5120 slots a shard, 3/4 of them 3840, 3,932,160 in all, and
    // no spill. Before #19 the tables stopped at 4096 slots (32 MB) and
    // spilled at 3,145,728.
    let one = single(&dir, "40");
    assert!(one.contains("No error has been found"), "{one}");
    assert!(one.contains("tla-mc: the seen set holds 3932160 fingerprints in memory (40 MB of tables)"), "{one}");
    assert!(counts(&one).contains("3600000 distinct states found. Depth 3"), "{one}");
    assert!(!one.contains("the seen set went past its memory"), "{one}");

    let addrs = (0..3).map(|k| format!("127.0.0.1:{}", ports() + k)).collect::<Vec<_>>().join(",");
    let nodes: Vec<_> = (0..3u16)
        .map(|k| {
            Command::new(env!("CARGO_BIN_EXE_tla-mc"))
                .current_dir(&dir)
                .args(["-cluster", &addrs, "-node", &k.to_string(), "-workers", "4", "-fpmem", "1"])
                .args(["-metadir", &format!("meta-{k}"), "-config", "SpillToy.cfg", "SpillToy.tla"])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn")
        })
        .collect();
    let all: Vec<String> = nodes.into_iter().map(|c| output(c.wait_with_output().expect("wait"))).collect();
    assert!(all[0].contains("No error has been found"), "{}", all[0]);
    assert_eq!(counts(&all[0]), counts(&one));
    for (k, out) in all.iter().enumerate() {
        assert!(out.contains("tla-mc: the seen set holds 786432 fingerprints in memory (8 MB of tables)"), "node {k}:\n{out}");
        assert!(out.contains(&format!("tla-mc: node {k}: the seen set went past its memory (-fpmem) in level ")), "node {k}:\n{out}");
        assert!(!dir.join(format!("meta-{k}")).exists(), "node {k} left its metadir");
    }
}
