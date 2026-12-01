//! Integers are 64-bit and their arithmetic is checked: a `+`, `-`, `*`,
//! `^`, `\div` or unary `-` whose result does not fit is an error, as TLC
//! stops with "Overflow when computing" (in 32 bits), never a wrapped
//! value. Wrapped, Quint's `MAX_UINT == 2^256 - 1` was -1 and a guard below
//! it never held, and a spec reported "no error" having explored nothing.
//! Each engine is run on each operator at the edge, in a state (not
//! folded at load), and on the largest values that do fit.
//!
//! Builds two generated crates (debug), so it takes a minute the first time.

use std::path::{Path, PathBuf};
use std::process::Command;

/// `Inv` is checked in the state x = 1, where `e` overflows.
fn spec(name: &str, e: &str) -> String {
    format!(
        "---- MODULE {name} ----\nEXTENDS Integers\nVARIABLE x\nM == 9223372036854775807\n\
         Init == x = 0\nNext == x < 1 /\\ x' = x + 1\nInv == x = 0 \\/ ({e})\n====\n"
    )
}

const OVERFLOWS: &[(&str, &str)] = &[
    ("Add", "x + M > 0"),
    ("Sub", "-M - (x + 1) < 0"),
    ("Mul", "M * (x + 1) > 0"),
    ("Pow", "(x + 1)^256 - 1 > 0"),
    ("Neg", "-(-M - x) > 0"),
    ("Div", "(-M - x) \\div -x > 0"),
];

/// The largest results that fit: M, and -M - 1 (i64::MIN).
const FITS: &str = "x + (M - 1) = M /\\ (-2)^63 = -M - 1 /\\ -(-M) = M /\\ x * M = M /\\ (-M - x) \\div x = -M - 1 /\\ 1^(2^40) = 1";

const CFG: &str = "INIT Init\nNEXT Next\nCHECK_DEADLOCK FALSE\nINVARIANT Inv\n";

fn run(cmd: &mut Command) -> String {
    let out = cmd.output().expect("spawn");
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

fn write(dir: &Path, name: &str, e: &str) {
    std::fs::write(dir.join(format!("{name}.tla")), spec(name, e)).unwrap();
    std::fs::write(dir.join(format!("{name}.cfg")), CFG).unwrap();
}

fn check(dir: &Path, exe: &Path, engine: Option<&str>, name: &str) -> String {
    let mut cmd = Command::new(exe);
    cmd.current_dir(dir);
    if let Some(e) = engine {
        cmd.args(["-engine", e]);
    }
    let md = dir.join(format!("md-{name}-{}", engine.unwrap_or("generated")));
    run(cmd.args(["-workers", "1", "-metadir", md.to_str().unwrap(), "-config", &format!("{name}.cfg"), &format!("{name}.tla")]))
}

fn generated(dir: &Path, name: &str) -> (PathBuf, String) {
    let crate_dir = dir.join(format!("gen-{name}"));
    let out = run(Command::new(env!("CARGO_BIN_EXE_tla-mc"))
        .current_dir(dir)
        .args(["-codegen", crate_dir.to_str().unwrap(), "-config", &format!("{name}.cfg"), &format!("{name}.tla")]));
    let main = std::fs::read_to_string(crate_dir.join("src/main.rs")).unwrap_or_else(|_| panic!("codegen failed: {out}"));
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("codegen-int-overflow");
    let bin = target.join(format!("debug/tlcgen-{}", name.to_lowercase()));
    // a failed build must not leave the last run's binary to be found
    let _ = std::fs::remove_file(&bin);
    let out = run(Command::new(env!("CARGO"))
        .current_dir(&crate_dir)
        .env("CARGO_TARGET_DIR", &target)
        .args(["build", "--offline", "--quiet"]));
    assert!(bin.exists(), "the generated crate must build: {out}");
    (bin, main)
}

#[test]
fn integer_overflow_is_an_error() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("int-overflow");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let tla_mc = PathBuf::from(env!("CARGO_BIN_EXE_tla-mc"));
    for (name, e) in OVERFLOWS {
        let name = format!("Ovf{name}");
        write(&dir, &name, e);
        for engine in ["interp", "closure"] {
            let out = check(&dir, &tla_mc, Some(engine), &name);
            assert!(out.contains("overflows a 64-bit integer"), "{name} {engine}: {out}");
            assert!(!out.contains("No error has been found") && !out.contains("is violated"), "{name} {engine}: {out}");
        }
    }
    write(&dir, "Fits", FITS);
    for engine in ["interp", "closure"] {
        let out = check(&dir, &tla_mc, Some(engine), "Fits");
        assert!(out.contains("No error has been found") && out.contains(" 2 distinct states found"), "Fits {engine}: {out}");
    }
    // generated checkers: the largest values, with every checked operator
    // the generator writes inline, and an overflow of one of them
    let (bin, main) = generated(&dir, "Fits");
    for f in ["int_add(", "int_sub(", "int_neg("] {
        assert!(main.contains(f), "the generated checker must use {f}");
    }
    let out = check(&dir, &bin, None, "Fits");
    assert!(out.contains("No error has been found") && out.contains(" 2 distinct states found"), "Fits generated: {out}");
    let (bin, _) = generated(&dir, "OvfAdd");
    let out = check(&dir, &bin, None, "OvfAdd");
    assert!(out.contains("overflows a 64-bit integer"), "OvfAdd generated: {out}");
}
