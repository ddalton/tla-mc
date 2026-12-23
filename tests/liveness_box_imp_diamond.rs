//! `([]P) => (<>Q)` (also parenthesized `([]P) => (<>Q)` and unparenthesized
//! `[]P => <>Q`, since `[]` and `<>` bind tighter than `=>`): if `P` holds in
//! every state of a behavior, `Q` holds in at least one. Equivalent to `<>(P => Q)`
//! when `P` and `Q` are state predicates — distinct from `[](P => <>Q)` (`P ~> Q`),
//! which requires `Q` after *every* `P`-state rather than failing only when `P`
//! stays true forever without `Q`.

use std::path::Path;
use std::process::Command;

const SPEC: &str = r#"---- MODULE BoxImpDiamond ----
EXTENDS Naturals
VARIABLE x

Init == x = 0
Next ==
    \/ (x = 0 /\ x' = 1)
    \/ (x = 1 /\ x' = 2)

SpecFair == Init /\ [][Next]_x /\ WF_x(Next)
SpecUnfair == Init /\ [][Next]_x

\* Distinguishes `([]P) => (<>Q)` from `[](P => <>Q)`:
\* From x = 0, x visits 1 (where P == x /= 1 fails) and settles at x = 2.
\* Under WF, `[]P` is false on the only fair path, so `([]P) => (<>Q)` holds
\* even for Q == FALSE, while `[](P => <>Q)` fails at x = 2.
\* Without WF, the behavior stuttering at x = 0 keeps `P` true forever and
\* falsifies `([]P) => (<>Q)`.
BoxPImpDiamondQ == ([] (x /= 1)) => (<> (x = 99))
Check(p, q) == ([]p) => (<>q)
ViaOperator == Check(x /= 1, x = 99)
Unparen == [] (x /= 1) => <> (x = 99)
LeadsToSame == []((x /= 1) => <>(x = 99))

\* With P == TRUE, `([]TRUE) => (<>Q)` is `<>Q`.
ReachableQ == ([]TRUE) => (<>(x = 2))
UnreachableQ == ([]TRUE) => (<>(x = 99))
InitialQ == ([] (x /= 2)) => (<> (x = 0))

\* `ENABLED` is a valid state predicate inside P/Q.
EnabledAntecedent == ([](ENABLED Next)) => (<>(x = 2))

\* Action-level operands inside `[]P` or `<>Q` must be refused, not treated as state predicates.
PrimedInAntecedent == ([](x' = 1)) => (<>(x = 2))
UnchangedInConsequent == ([](x = 0)) => (<>(UNCHANGED x))
====
"#;

fn run_prop(dir: &Path, spec: &str, prop: &str, engine: Option<&str>, tag: &str) -> (bool, String) {
    let cfg_name = format!("{tag}.cfg");
    std::fs::write(
        dir.join(&cfg_name),
        format!("SPECIFICATION {spec}\nCHECK_DEADLOCK FALSE\nPROPERTY {prop}\n"),
    )
    .unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_tla-mc"));
    cmd.current_dir(dir);
    if let Some(eng) = engine {
        cmd.args(["-engine", eng]);
    }
    let out = cmd
        .args([
            "-workers",
            "2",
            "-metadir",
            dir.join(format!("md-{tag}")).to_str().unwrap(),
            "-config",
            &cfg_name,
            "BoxImpDiamond.tla",
        ])
        .output()
        .expect("spawn");
    let text = String::from_utf8_lossy(&out.stdout).into_owned()
        + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

#[test]
fn box_implies_diamond_matches_tlc_and_differs_from_leads_to() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("box-imp-diamond");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("BoxImpDiamond.tla"), SPEC).unwrap();

    for eng in ["interp", "closure"] {
        // Holds under WF because `x = 1` falsifies `[](x /= 1)`.
        for prop in ["BoxPImpDiamondQ", "ViaOperator", "Unparen", "ReachableQ", "InitialQ", "EnabledAntecedent"] {
            let (ok, out) = run_prop(&dir, "SpecFair", prop, Some(eng), &format!("{eng}-ok-{prop}"));
            assert!(ok, "{eng} {prop} must hold: {out}");
            assert!(out.contains("No error has been found"), "{eng} {prop}: {out}");
            assert!(out.contains("3 distinct states found"), "{eng} {prop}: {out}");
        }

        // `[](P => <>Q)` is strictly stronger and fails at x = 2.
        let (ok, out) = run_prop(&dir, "SpecFair", "LeadsToSame", Some(eng), &format!("{eng}-lt"));
        assert!(!ok, "{eng} LeadsToSame must fail: {out}");
        assert!(out.contains("Temporal property LeadsToSame is violated"), "{out}");

        // Without WF, stuttering at x = 0 keeps `x /= 1` forever and violates `([]P) => (<>Q)`.
        for prop in ["BoxPImpDiamondQ", "ViaOperator"] {
            let (ok, out) = run_prop(&dir, "SpecUnfair", prop, Some(eng), &format!("{eng}-unfair-{prop}"));
            assert!(!ok, "{eng} unfair {prop} must fail: {out}");
            assert!(out.contains(&format!("Temporal property {prop} is violated")), "{out}");
        }

        // Unreachable Q with always-true P violates `([]TRUE) => (<>Q)`.
        let (ok, out) = run_prop(&dir, "SpecFair", "UnreachableQ", Some(eng), &format!("{eng}-unreach"));
        assert!(!ok, "{eng} UnreachableQ must fail: {out}");
        assert!(out.contains("Temporal property UnreachableQ is violated"), "{out}");
    }

    // Action-level expressions inside `[]P` or `<>Q` are rejected cleanly (exit 2).
    for bad in ["PrimedInAntecedent", "UnchangedInConsequent"] {
        let (ok, out) = run_prop(&dir, "SpecFair", bad, Some("interp"), &format!("bad-{bad}"));
        assert!(!ok, "{bad} must be rejected: {out}");
        assert!(out.contains("unsupported temporal formula"), "{bad}: {out}");
    }

    // Generated checker builds and reaches the same verdicts.
    let cfg_path = dir.join("codegen.cfg");
    std::fs::write(
        &cfg_path,
        "SPECIFICATION SpecFair\nCHECK_DEADLOCK FALSE\nPROPERTY BoxPImpDiamondQ\n",
    )
    .unwrap();
    let crate_dir = dir.join("gen-bid");
    let cg = Command::new(env!("CARGO_BIN_EXE_tla-mc"))
        .current_dir(&dir)
        .args(["-codegen", crate_dir.to_str().unwrap(), "-config", "codegen.cfg", "BoxImpDiamond.tla"])
        .output()
        .expect("codegen");
    assert!(cg.status.success(), "codegen failed: {}", String::from_utf8_lossy(&cg.stderr));

    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("codegen-box-imp-diamond");
    let build = Command::new(env!("CARGO"))
        .current_dir(&crate_dir)
        .env("CARGO_TARGET_DIR", &target)
        .args(["build", "--offline", "--quiet"])
        .output()
        .expect("cargo build");
    assert!(build.status.success(), "generated crate build failed: {}", String::from_utf8_lossy(&build.stderr));

    let bin = target.join("debug/tlcgen-boximpdiamond");
    let out = Command::new(&bin)
        .current_dir(&dir)
        .args(["-workers", "2", "-metadir", dir.join("md-gen").to_str().unwrap(), "-config", "codegen.cfg", "BoxImpDiamond.tla"])
        .output()
        .expect("run generated");
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "generated binary failed: {text}");
    assert!(text.contains("No error has been found"), "generated: {text}");
}
