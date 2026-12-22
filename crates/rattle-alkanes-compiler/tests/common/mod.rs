//! Runs generated proof scripts through a local Z3.

use std::io::{ErrorKind, Write};
use std::process::{Command, Stdio};

use rattle_alkanes_compiler::compile;

/// Every claim with its verdict, or `None` when Z3 is not installed.
pub fn verdicts(source: &str) -> Option<Vec<(String, String)>> {
    let output = compile(source).unwrap_or_else(|e| panic!("{e}\n{source}"));
    let mut child = match Command::new("z3")
        .args(["-in", "-smt2", "-t:10000"])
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

/// Names of the claims Z3 refuted.
#[allow(dead_code)] // Not every test binary needs it.
pub fn failed(source: &str) -> Option<Vec<String>> {
    Some(
        verdicts(source)?
            .into_iter()
            .filter(|(_, verdict)| verdict != "unsat")
            .map(|(name, _)| name)
            .collect(),
    )
}
