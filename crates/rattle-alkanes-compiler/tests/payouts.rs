//! Payout rules: what a contract pays out must match what it records.
//! Each broken contract here used to pass every generated claim.

mod common;

use common::{failed, verdicts};
use rattle_alkanes_compiler::{compile, format_source, templates};

const TOKEN: &str = templates::TOKEN_TEMPLATE;
const AMM: &str = include_str!("fixtures/bounded_pool.rt");

fn edit(source: &str, from: &str, to: &str) -> String {
    assert!(
        source.contains(from),
        "template no longer contains `{from}`"
    );
    source.replace(from, to)
}

fn assert_fails(source: &str, claims: &[&str]) {
    if let Some(failed) = failed(source) {
        assert_eq!(failed, claims);
    }
}

fn error(source: &str) -> String {
    compile(source).unwrap_err().message
}

/// A one-handler contract with a `supply` ledger and the given rules.
fn ledger(rules: &str, handler: &str) -> String {
    format!(
        r#"alkane Ledger {{
            storage {{ supply: u64 = "/supply", }}
            {rules}
            {handler}
        }}"#
    )
}

const CONSERVED: &str = "ensures { transferred_self() == supply - old(supply) }";

#[test]
fn templates_prove_their_payout_rules() {
    for template in templates::all_templates() {
        assert_fails(template.source, &[]);
    }
}

#[test]
fn rejects_a_token_that_pays_out_more_than_it_records() {
    let inflated = edit(
        TOKEN,
        "transfer_self(MINT_AMOUNT)",
        "transfer_self(MINT_AMOUNT * 1000)",
    );
    assert_fails(&inflated, &["mint.contract_ensures.1"]);
    // The rule must not depend on what the method is called.
    let renamed = edit(&inflated, "pub fn mint(", "pub fn claim(");
    assert_fails(&renamed, &["claim.contract_ensures.1"]);
}

#[test]
fn rejects_a_token_that_never_records_its_mint() {
    let unrecorded = edit(TOKEN, "storage::set(supply, next);", "");
    assert_fails(&unrecorded, &["mint.contract_ensures.1"]);
}

#[test]
fn contract_rules_cover_handlers_that_pay_nothing() {
    // Zeroing the ledger would allow a second full issuance.
    let reset = edit(
        TOKEN,
        "    #[opcode(101)]",
        "    #[opcode(99)]\n    pub fn reset() { storage::set(supply, 0); }\n\n    #[opcode(101)]",
    );
    assert_fails(&reset, &["reset.contract_ensures.1"]);
}

#[test]
fn a_payout_without_a_rule_fails() {
    let silent = ledger("", "#[opcode(0)] pub fn mint() { transfer_self(5); }");
    assert_fails(&silent, &["mint.payout_rule.1"]);
    // A rule about something else does not count.
    let unrelated = ledger(
        "ensures { supply >= old(supply) }",
        "#[opcode(0)] pub fn mint() { transfer_self(5); }",
    );
    assert_fails(&unrelated, &["mint.payout_rule.1"]);
    // Rules on the handler itself count too.
    let bounded = ledger(
        "",
        "#[opcode(0)] pub fn mint(n: u64) ensures { transferred_self() <= 10 } \
         { require!(n <= 10, \"cap\"); transfer_self(n); }",
    );
    assert_fails(&bounded, &[]);
    // So does one that only mentions the payout inside an `if`.
    let conditional = edit(
        &bounded,
        "transferred_self() <= 10",
        "if n > 0 { transferred_self() == n } else { true }",
    );
    assert_fails(&conditional, &[]);
}

#[test]
fn payouts_follow_branches_and_early_returns() {
    let handler = |skip: &str| {
        format!(
            "#[opcode(0)] pub fn mint(n: u64) {{
                let s = storage::get(supply);
                if n == 0 {{ return; }}
                if n > 100 {{ storage::set(supply, s + 2); transfer_self(2); {skip} }}
                storage::set(supply, storage::get(supply) + 1);
                transfer_self(1);
            }}"
        )
    };
    assert_fails(&ledger(CONSERVED, &handler("")), &[]);
    assert_fails(&ledger(CONSERVED, &handler("return;")), &[]);
    let leaky = handler("return;").replace(
        "if n == 0 { return; }",
        "if n == 0 { transfer_self(1); return; }",
    );
    assert_fails(&ledger(CONSERVED, &leaky), &["mint.contract_ensures.1"]);
}

#[test]
fn old_reads_zero_from_empty_storage() {
    // A premine records its first supply against an empty field.
    let premine = "#[opcode(0)] pub fn initialize() {
        require!(storage::is_empty(supply), \"already initialized\");
        storage::set(supply, 1000);
        transfer_self(1000);
    }";
    assert_fails(&ledger(CONSERVED, premine), &[]);
    // Without the emptiness check the same handler overwrites a live ledger.
    let unguarded = edit(
        premine,
        "require!(storage::is_empty(supply), \"already initialized\");",
        "",
    );
    assert_fails(
        &ledger(CONSERVED, &unguarded),
        &["initialize.contract_ensures.1"],
    );
}

#[test]
fn a_swap_may_not_shrink_the_reserve_product() {
    // Pays out all but one unit. The author's own, weaker spec still holds.
    let drained = edit(AMM, "num / den", "if num / den > 0 { y - 1 } else { 0 }");
    let start = drained.find("        ensures { (FEE").unwrap();
    let end = drained.rfind("        ensures { (FEE").unwrap();
    let end = end + drained[end..].find('\n').unwrap() + 1;
    let drained = format!("{}{}", &drained[..start], &drained[end..]);
    assert_fails(&drained, &["swap.pool_product.3"]);
}

#[test]
fn pool_pricing_preconditions_are_checked_where_the_pool_calls_them() {
    // The pool accepts reserves ten times larger than the function allows.
    let loose = edit(
        AMM,
        "pool::swap_with(pool, min_out, MAX_RESERVE, quote_math)",
        "pool::swap_with(pool, min_out, 1000000000, quote_math)",
    );
    if let Some(failed) = failed(&loose) {
        assert!(
            failed.contains(&"swap.call_requires.2".to_string()),
            "{failed:?}"
        );
    }
}

#[test]
fn rule_vocabulary_is_limited_to_opcode_ensures() {
    let body = |code: &str| ledger("", &format!("#[opcode(0)] pub fn run() {{ {code} }}"));
    for source in [
        body("let x = transferred_self();"),
        body("prove! { old(supply) == 0 };"),
        ledger(
            "",
            "#[opcode(0)] pub fn run() requires { old(supply) == 0 } {}",
        ),
        ledger(
            "fn f(x: u64) -> u64 ensures { result == old(supply) } { x }",
            "#[opcode(0)] pub fn run() {}",
        ),
    ] {
        assert!(
            error(&source).contains("only allowed in `ensures`"),
            "{}",
            error(&source)
        );
    }
    let run = "#[opcode(0)] pub fn run() {}";
    assert!(error(&ledger("ensures { old(missing) == 0 }", run)).contains("unknown storage"));
    assert!(error(&ledger("ensures { result == 0 }", run)).contains("undefined variable"));
    assert!(error(&ledger("ensures { supply }", run)).contains("must evaluate to `bool`"));
    for name in ["old", "transferred_self"] {
        let taken = ledger(&format!("fn {name}() -> u64 {{ 1 }}"), run);
        assert!(error(&taken).contains("reserved"));
    }
}

#[test]
fn a_parameter_cannot_impersonate_a_storage_field() {
    // `supply` in this rule would silently mean the caller's argument.
    let source = ledger(
        "",
        "#[opcode(0)] pub fn mint(supply: u64) \
         ensures { transferred_self() == supply - old(supply) } { transfer_self(supply); }",
    );
    assert!(error(&source).contains("same name as a storage field"));
}

#[test]
fn formatter_keeps_contract_rules() {
    let source = ledger(CONSERVED, "#[opcode(0)] pub fn run() {}");
    let formatted = format_source(&source).unwrap();
    assert!(
        formatted.contains(&format!("    {CONSERVED}\n")),
        "{formatted}"
    );
    assert_eq!(format_source(&formatted).unwrap(), formatted);
    let (a, b) = (compile(&source).unwrap(), compile(&formatted).unwrap());
    assert_eq!((a.wasm, a.obligations), (b.wasm, b.obligations));
    // Rules are checked before deployment and cost no bytes on chain.
    let bare = compile(&ledger("", "#[opcode(0)] pub fn run() {}")).unwrap();
    assert_eq!(compile(&formatted).unwrap().wasm, bare.wasm);
    let _ = verdicts(&source);
}
