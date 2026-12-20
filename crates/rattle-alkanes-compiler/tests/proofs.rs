use std::io::{ErrorKind, Write};
use std::process::{Command, Stdio};

use rattle_alkanes_compiler::{compile, format_source, templates};

fn z3_verdicts(source: &str) -> Option<Vec<(String, String)>> {
    let output = compile(source).unwrap();
    let mut child = match Command::new("z3")
        .args(["-in", "-smt2", "-t:5000"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            eprintln!("skipping local solver check because Z3 is unavailable");
            return None;
        }
        Err(e) => panic!("could not launch Z3: {e}"),
    };
    child
        .stdin
        .take()
        .unwrap()
        .write_all(output.smt2.as_bytes())
        .unwrap();
    let result = child.wait_with_output().unwrap();
    let stdout = String::from_utf8(result.stdout).unwrap();
    assert!(result.status.success(), "{stdout}");
    let mut lines = stdout.lines();
    let mut verdicts = Vec::new();
    for claim in output.obligations {
        assert_eq!(lines.next().unwrap(), format!("CLAIM: {}", claim.name));
        let verdict = lines.next().unwrap();
        assert!(
            matches!(verdict, "sat" | "unsat"),
            "{}: {verdict}",
            claim.name
        );
        verdicts.push((claim.name, verdict.to_owned()));
    }
    assert!(lines.next().is_none());
    Some(verdicts)
}

fn check_mutation(original: &str, mutant: &str, target: &str) {
    let Some(clean) = z3_verdicts(original) else {
        return;
    };
    assert!(
        clean.iter().all(|(_, status)| status == "unsat"),
        "{clean:?}"
    );
    assert!(clean.contains(&(target.to_string(), "unsat".into())));
    let broken = z3_verdicts(mutant).unwrap();
    assert!(
        broken.contains(&(target.to_string(), "sat".into())),
        "{broken:?}"
    );
}

#[test]
fn token_cap_negative_control() {
    let source = templates::TOKEN_TEMPLATE;
    // Permit one more mint at precisely MAX_SUPPLY, retaining the original spec.
    let mutant = source.replace("if s + MINT_AMOUNT <= MAX_SUPPLY", "if s <= MAX_SUPPLY");
    check_mutation(source, &mutant, "next_supply.ensures.1");
}

#[test]
fn amm_fee_negative_control() {
    let source = templates::AMM_TEMPLATE;
    // Mutate both executable uses. Changing the shared constant would also
    // change the specification and no longer test the intended 997/1000 fee.
    let mutant = source
        .replace("let num = FEE_FACTOR * dx", "let num = 998 * dx")
        .replace(
            "let den = FEE_SCALE * x + FEE_FACTOR * dx",
            "let den = FEE_SCALE * x + 998 * dx",
        );
    check_mutation(source, &mutant, "quote_math.ensures.2");
}

#[test]
fn chained_branches_have_scoped_locals_guards_and_state() {
    let source = r#"alkane Heights {
        storage { phase: u64 = "/phase", }
        fn classify(h: u64) -> bool
            ensures { result == (h >= 10 && h < 20) }
        {
            if h < 10 { let below = false; below } else if h < 20 { h - 10 < 10 } else { false }
        }
        #[opcode(1)]
        pub fn update() -> u64
            ensures { result == phase }
            ensures { block_height() >= 20 => phase == 2 }
        {
            let h = block_height();
            if h < 10 { storage::set(phase, 0); }
            else if classify(h) {
                prove! { h >= 10 && h < 20 };
                require!(h != 11, "eleven");
                storage::set(phase, 1);
            } else {
                storage::set(phase, 2);
            }
            storage::get(phase)
        }
    }"#;
    let formatted = format_source(source).unwrap();
    assert_eq!(formatted.matches("else if").count(), 2);
    assert_eq!(format_source(&formatted).unwrap(), formatted);
    assert_eq!(
        compile(source).unwrap().wasm,
        compile(&formatted).unwrap().wasm
    );
    let Some(clean) = z3_verdicts(source) else {
        return;
    };
    assert!(
        clean.iter().all(|(_, status)| status == "unsat"),
        "{clean:?}"
    );
    // A later require must not mask the counterexample at height 11.
    let mutant = source
        .replace("prove! { h >= 10 && h < 20 }", "prove! { h != 11 }")
        .replace("storage::set(phase, 2)", "storage::set(phase, 3)");
    let verdicts = z3_verdicts(&mutant).unwrap();
    for name in ["update.prove.1", "update.ensures.2"] {
        assert!(
            verdicts.contains(&(name.to_string(), "sat".into())),
            "{verdicts:?}"
        );
    }
}

#[test]
fn an_early_return_skips_later_writes_assumptions_and_arithmetic() {
    let source = r#"alkane Returns {
        storage { phase: u64 = "/phase", }
        fn clamp(n: u64) -> u64
            ensures { result <= 1 }
        {
            if n == 0 { return 0; } else if n > 1 { return 1; }
            1 / n
        }
        #[opcode(0)] pub fn run(n: u64) -> u64
            ensures { result == phase }
            ensures { n == 0 => result == 0 }
        {
            if n == 0 { storage::set(phase, 0); return 0; }
            else if n > 1 { storage::set(phase, 1); return 1; }
            require!(n == 1, "only fall-through");
            storage::set(phase, clamp(n));
            1
        }
    }"#;
    let Some(clean) = z3_verdicts(source) else {
        return;
    };
    assert!(clean.iter().all(|(_, s)| s == "unsat"), "{clean:?}");
    let mutant = source.replace("storage::set(phase, 0)", "storage::set(phase, 7)");
    assert!(
        z3_verdicts(&mutant)
            .unwrap()
            .contains(&("run.ensures.1".into(), "sat".into()))
    );
}
