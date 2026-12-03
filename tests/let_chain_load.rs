//! Loading a spec walks each LET definition once. The constant-folding
//! pass asks of every operator whether it reaches a state variable; it
//! used to walk a LET definition's body again at each reference to its
//! name, so a chain of LETs that each use the one before twice took 2^depth
//! steps to load (Quint's TLA+ output has such chains: every `val` is a
//! LET, and a model took 32 s to load and 0.01 s to check). Found, with
//! this test, by @alvistar in #11.
//!
//! The chain is 200 deep, so a walk that is still exponential in a part of
//! it (every other level, say) does not finish either. It is checked in an
//! operator, and in a recursive operator whose LETs reach its own
//! recursive call, on both engines and through -codegen; and behind a VIEW
//! and in a fairness subscript, which the checker walks before the search.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const DEPTH: u32 = 200;

/// `depth` LETs, each from the one before used twice; the last is `first`.
fn chain(first: &str, depth: u32) -> String {
    let mut s = format!("  LET l1 == {first} IN\n");
    for k in 2..=depth {
        s += &format!("  LET l{k} == (l{} + l{}) \\div 2 IN\n", k - 1, k - 1);
    }
    s + &format!("  l{depth}\n")
}

/// `Step(a) = a + 1` and `R(n) = 1`, each through a chain of LETs.
fn spec(depth: u32) -> String {
    let mut s = String::from("---- MODULE LetChain ----\nEXTENDS Naturals\nVARIABLE x\n");
    s += &format!("Step(a) ==\n{}", chain("a + 1", depth));
    s += &format!("RECURSIVE R(_)\nR(n) ==\n{}", chain("IF n = 0 THEN 1 ELSE R(n - 1)", depth));
    s + "Init == x = 0\nNext == x' = IF x = 0 THEN Step(x) + R(3) - 1 ELSE x\nInv == x \\in {0, 1}\n====\n"
}

/// The output of tla-mc with `args`, or None when it is still running after
/// `limit`. Its output goes to a file, which nothing has to read while it
/// runs: an unread pipe would block a checker printing more than it holds.
fn run(dir: &Path, args: &[&str], limit: Duration) -> Option<String> {
    let log = dir.join("out.log");
    let file = std::fs::File::create(&log).expect("log");
    let mut child = Command::new(env!("CARGO_BIN_EXE_tla-mc"))
        .current_dir(dir)
        .args(args)
        .stdout(Stdio::from(file.try_clone().expect("log")))
        .stderr(Stdio::from(file))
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
    Some(std::fs::read_to_string(&log).expect("log"))
}

#[test]
fn a_chain_of_lets_loads_in_time_linear_in_its_depth() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("let-chain-load");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("LetChain.tla"), spec(DEPTH)).unwrap();
    std::fs::write(dir.join("LetChain.cfg"), "INIT Init\nNEXT Next\nINVARIANT Inv\nCHECK_DEADLOCK FALSE\n").unwrap();
    let limit = Duration::from_secs(30);
    for engine in ["interp", "closure"] {
        let md = dir.join(format!("md-{engine}"));
        let args = ["-workers", "1", "-engine", engine, "-metadir", md.to_str().unwrap(), "-config", "LetChain.cfg", "LetChain.tla"];
        let out = run(&dir, &args, limit).unwrap_or_else(|| panic!("{engine}: still loading after 30 s"));
        assert!(out.contains("No error has been found"), "{engine}: {out}");
        assert!(out.contains("2 distinct states found"), "{engine}: {out}");
    }
    let crate_dir = dir.join("gen");
    let out = run(&dir, &["-codegen", crate_dir.to_str().unwrap(), "-config", "LetChain.cfg", "LetChain.tla"], limit)
        .unwrap_or_else(|| panic!("-codegen: still loading after 30 s"));
    assert!(crate_dir.join("src/main.rs").exists(), "-codegen: {out}");
}

/// The checker walks a VIEW, before the search, for the variables it reads
/// and whether it is equivariant, and a fairness subscript for the
/// variables it reads; each walked a LET again at each reference (#12).
#[test]
fn a_chain_of_lets_in_a_view_or_a_fairness_subscript_is_walked_once() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("let-chain-view");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let spec = format!(
        "---- MODULE LetChainView ----\nEXTENDS Naturals\nVARIABLE x\nStep(a) ==\n{}\
         Init == x = 0\nNext == x < 2 /\\ x' = x + 1\nVw == Step(x)\n\
         Spec == Init /\\ [][Next]_x /\\ WF_<<Step(x)>>(Next)\nDone == <>(x = 2)\n====\n",
        chain("a + 1", DEPTH)
    );
    std::fs::write(dir.join("LetChainView.tla"), spec).unwrap();
    std::fs::write(dir.join("View.cfg"), "INIT Init\nNEXT Next\nVIEW Vw\nCHECK_DEADLOCK FALSE\n").unwrap();
    std::fs::write(dir.join("Fair.cfg"), "SPECIFICATION Spec\nPROPERTY Done\nCHECK_DEADLOCK FALSE\n").unwrap();
    for cfg in ["View.cfg", "Fair.cfg"] {
        for engine in ["interp", "closure"] {
            let md = dir.join(format!("md-{cfg}-{engine}"));
            let args = ["-workers", "1", "-engine", engine, "-metadir", md.to_str().unwrap(), "-config", cfg, "LetChainView.tla"];
            let out = run(&dir, &args, Duration::from_secs(30)).unwrap_or_else(|| panic!("{cfg} {engine}: still running after 30 s"));
            assert!(out.contains("No error has been found"), "{cfg} {engine}: {out}");
            assert!(out.contains("3 distinct states found"), "{cfg} {engine}: {out}");
        }
    }
}
