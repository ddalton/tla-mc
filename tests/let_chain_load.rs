//! Loading a spec walks each LET definition once. The constant-folding
//! pass asks of every operator whether it reaches a state variable; it
//! used to walk a LET definition's body again at each reference to its
//! name, so a chain of LETs that each use the one before twice took 2^depth
//! steps to load (Quint's TLA+ output has such chains: every `val` is a
//! LET, and a model of ours took 32 s to load and 0.01 s to check).

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A spec whose one operator holds a chain of `depth` LETs, each the sum
/// of the one before with itself: `Step(a) = (a + 1) * 2^(depth - 1)`.
fn spec(depth: u32) -> String {
    let mut s = String::from("---- MODULE LetChain ----\nEXTENDS Naturals\nVARIABLE x\nStep(a) ==\n  LET l1 == a + 1 IN\n");
    for k in 2..=depth {
        s += &format!("  LET l{k} == l{} + l{} IN\n", k - 1, k - 1);
    }
    s += &format!("  l{depth}\n");
    s += "Init == x = 0\nNext == x' = IF x = 0 THEN Step(x) ELSE x\n";
    s += &format!("Inv == x \\in {{0, {}}}\n====\n", 1u64 << (depth - 1));
    s
}

/// The checker's output, or None when it is still running after `limit`.
fn run(dir: &Path, engine: &str, limit: Duration) -> Option<String> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_tla-mc"))
        .current_dir(dir)
        .args(["-workers", "1", "-engine", engine, "-config", "LetChain.cfg", "LetChain.tla"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    let since = Instant::now();
    while child.try_wait().expect("wait").is_none() {
        if since.elapsed() > limit {
            child.kill().expect("kill");
            child.wait().expect("wait");
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let out = child.wait_with_output().expect("output");
    Some(String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr))
}

#[test]
fn a_chain_of_lets_loads_in_time_linear_in_its_depth() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("let-chain-load");
    std::fs::create_dir_all(&dir).unwrap();
    // 2^48 steps never end; one walk of 48 definitions is immediate
    std::fs::write(dir.join("LetChain.tla"), spec(48)).unwrap();
    std::fs::write(dir.join("LetChain.cfg"), "INIT Init\nNEXT Next\nINVARIANT Inv\nCHECK_DEADLOCK FALSE\n").unwrap();
    for engine in ["interp", "closure"] {
        let out = run(&dir, engine, Duration::from_secs(30)).unwrap_or_else(|| panic!("{engine}: still loading after 30 s"));
        assert!(out.contains("No error has been found"), "{engine}: {out}");
        assert!(out.contains("2 distinct states found"), "{engine}: {out}");
    }
}
