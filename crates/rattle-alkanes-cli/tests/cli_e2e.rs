use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::process::Output;

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use flate2::read::GzDecoder;
use rattle_alkanes_compiler::templates;
use sha2::{Digest, Sha256};
use std::process::{Command, Stdio};

use serde_json::json;

fn ra_bin() -> &'static str {
    env!("CARGO_BIN_EXE_ra")
}

#[test]
fn cli_end_to_end_all_templates_and_verify() {
    let root = tempfile::tempdir().unwrap();
    for (tmpl, wasm_file) in [
        ("counter", "verified_counter.wasm"),
        ("token", "token.wasm"),
        ("amm", "amm.wasm"),
    ] {
        let dir = root.path().join(tmpl);
        let st = Command::new(ra_bin())
            .args(["new", dir.to_str().unwrap(), "--template", tmpl])
            .status()
            .unwrap();
        assert!(st.success(), "ra new failed for {tmpl}");
        if tmpl == "token" {
            let readme = fs::read_to_string(dir.join("README.md")).unwrap();
            assert!(readme.contains("Capped Token"), "{readme}");
        }

        let st = Command::new(ra_bin())
            .args(["fmt", "--check", dir.to_str().unwrap()])
            .status()
            .unwrap();
        assert!(st.success(), "ra fmt --check failed for {tmpl}");

        let st = Command::new(ra_bin())
            .args(["prove", dir.to_str().unwrap()])
            .status()
            .unwrap();
        assert!(st.success(), "ra prove failed for {tmpl}");

        let st = Command::new(ra_bin())
            .args(["test", dir.to_str().unwrap()])
            .status()
            .unwrap();
        assert!(st.success(), "ra test failed for {tmpl}");

        let wasm_path = dir.join("dist").join(wasm_file);
        let st = Command::new(ra_bin())
            .args(["verify", wasm_path.to_str().unwrap(), dir.to_str().unwrap()])
            .status()
            .unwrap();
        assert!(st.success(), "ra verify failed for {tmpl}");

        let st = Command::new(ra_bin())
            .args(["client", dir.to_str().unwrap()])
            .status()
            .unwrap();
        assert!(st.success(), "ra client failed for {tmpl}");
    }
}

#[test]
fn cli_mcp_stdio_roundtrip() {
    let mut child = Command::new(ra_bin())
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();

    let quick_src = r##"#![total]
alkane Quick {
    storage { c: u64 = "/c", }
    fn inc(x: u64) -> u64
        requires { x < 10 }
        ensures { result == x + 1 }
    {
        x + 1
    }
    #[opcode(0)]
    pub fn run(x: u64) -> u64 {
        require!(x < 10, "cap");
        inc(x)
    }
}
"##;

    let reqs = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "list_templates", "arguments": {}}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "prove_rattle", "arguments": {"source": quick_src}}}),
        json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "simulate_alkane", "arguments": {"source": quick_src, "calls": [{"inputs": ["0", "4"]}]}}}),
        json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "audit_rattle", "arguments": {"source": quick_src}}}),
        json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "simulate_alkane", "arguments": {"source": HEIGHT_SOURCE, "calls": [
            {"inputs":["0"], "height":"0"}, {"inputs":["0"], "height":"10"}, {"inputs":["0"], "height":"18446744073709551615"}
        ]}}}),
    ];

    let mut stdin = child.stdin.take().unwrap();
    for r in reqs {
        writeln!(stdin, "{}", serde_json::to_string(&r).unwrap()).unwrap();
    }
    drop(stdin);

    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<serde_json::Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 7);
    assert_eq!(
        lines[0]["result"]["serverInfo"]["name"],
        "rattle-alkanes-cli"
    );
    let tools = lines[1]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 6);
    assert!(tools.iter().any(|t| t["name"] == "audit_rattle"));
    let templates_list = lines[2]["result"]["structuredContent"]["templates"]
        .as_array()
        .unwrap();
    assert_eq!(templates_list.len(), 3);
    assert_eq!(
        templates_list
            .iter()
            .find(|t| t["id"] == "token")
            .and_then(|t| t["title"].as_str()),
        Some("Capped Token")
    );
    assert_eq!(lines[3]["result"]["structuredContent"]["ok"], true);
    assert_eq!(
        lines[4]["result"]["structuredContent"]["results"][0]["return_data_hex"],
        "05000000000000000000000000000000"
    );
    let audit = &lines[5]["result"]["structuredContent"];
    assert_eq!(audit["ok"], true, "{audit}");
    assert_eq!(audit["audit"]["passed"], true);
    assert_eq!(audit["mainnet_ready"], false);
    let results = &lines[6]["result"]["structuredContent"]["results"];
    for (i, value) in [1u128, 2, u128::from(u64::MAX)].into_iter().enumerate() {
        assert_eq!(
            results[i]["return_data_hex"],
            hex::encode(value.to_le_bytes())
        );
    }
}

const HEIGHT_SOURCE: &str = r#"alkane Height {
    #[opcode(0)]
    pub fn read() -> u64
        ensures { result > 0 }
        ensures { block_height() > 10 => result == block_height() }
    {
        let h = block_height();
        if h == 0 { 1 } else if h <= 10 { 2 } else { h }
    }
}"#;

fn project(source: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("src/main.rt"), source).unwrap();
    dir
}

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(ra_bin())
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn parsed(output: &Output, success: bool) -> serde_json::Value {
    assert_eq!(output.status.success(), success, "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap_or_else(|e| panic!("{e}: {output:?}"))
}

#[test]
fn audit_distinguishes_local_checks_from_external_gates() {
    for source in [
        templates::COUNTER_TEMPLATE,
        templates::TOKEN_TEMPLATE,
        templates::AMM_TEMPLATE,
        HEIGHT_SOURCE,
    ] {
        let dir = project(source);
        let output = run(dir.path(), &["audit", ".", "--json"]);
        let report = parsed(&output, true);
        assert_eq!(report["ok"], true);
        assert_eq!(report["deterministic"], true);
        assert_eq!(report["audit"]["passed"], true);
        assert!(report["audit"]["checks"].as_array().unwrap().len() >= 9);
        let math = &report["proof"];
        assert_eq!(math["ok"], true);
        assert_eq!(math["total_claims"], math["unsat_claims"]);
        assert!(math["total_claims"].as_u64().unwrap() > 0);
        assert_eq!(report["vm_tests"]["ok"], true);
        assert!(report["vm_tests"]["checks"].as_array().unwrap().len() >= 3);
        assert_eq!(report["mainnet_ready"], false);
        let gates = report["external_gates"].to_string();
        for gate in ["third-party", "indexer", "regtest"] {
            assert!(gates.contains(gate));
        }
        assert!(!dir.path().join("dist").exists());
    }
    let dir = project(HEIGHT_SOURCE);
    assert!(run(dir.path(), &["fmt"]).status.success());
    assert!(run(dir.path(), &["fmt", "--check"]).status.success());
    assert!(
        fs::read_to_string(dir.path().join("src/main.rt"))
            .unwrap()
            .contains("else if")
    );
    let output = run(dir.path(), &["audit"]);
    assert!(output.status.success());
    let human = String::from_utf8(output.stdout).unwrap();
    for text in [
        "WASM bytecode",
        "Z3 math",
        "Embedded VM",
        "mainnet gates remain open",
    ] {
        assert!(human.contains(text), "{human}");
    }
}

#[test]
fn audit_fails_closed_on_counterexamples_missing_proofs_solver_or_vm_failure() {
    let bad = project(&HEIGHT_SOURCE.replace("result > 0", "result == 0"));
    let report = parsed(&run(bad.path(), &["audit", "--json"]), false);
    assert_eq!(report["ok"], false);
    assert_eq!(report["proof"]["claims"][0]["status"], "sat");
    assert_eq!(report["vm_tests"]["ok"], true);
    let empty = project("alkane NoClaims { #[opcode(0)] pub fn run() {} }");
    let report = parsed(&run(empty.path(), &["audit", "--json"]), false);
    assert_eq!(report["proof"]["total_claims"], 0);
    assert_eq!(report["proof"]["ok"], false);
    let output = Command::new(ra_bin())
        .env("PATH", "")
        .args(["audit", "--json"])
        .arg(bad.path())
        .output()
        .unwrap();
    let report = parsed(&output, false);
    assert!(report["proof_error"].as_str().unwrap().contains("Z3"));
    assert_eq!(report["vm_tests"]["ok"], true);
    let failed_vm = project(&templates::COUNTER_TEMPLATE.replace(
        "delta > 0 && delta <= MAX_COUNT - current,",
        "delta > 7 && delta <= MAX_COUNT - current,",
    ));
    let report = parsed(&run(failed_vm.path(), &["audit", "--json"]), false);
    assert_eq!(report["proof"]["ok"], true);
    assert_eq!(report["vm_tests"]["ok"], false);
    let invalid = project("invalid");
    let report = parsed(&run(invalid.path(), &["audit", "--json"]), false);
    assert_eq!(report["ok"], false);
    assert!(report["error"].is_string());
}

#[test]
fn deploy_plan_is_offline_deterministic_and_matches_build_bytes() {
    let dir = project(templates::AMM_TEMPLATE);
    let args = [
        "deploy-plan",
        ".",
        "--network",
        "mainnet",
        "--fee-rate",
        "7",
        "--json",
    ];
    let output = run(dir.path(), &args);
    let plan = parsed(&output, true);
    assert_eq!(output.stdout, run(dir.path(), &args).stdout);
    assert!(!dir.path().join("dist").exists());
    assert_eq!(plan["network"], "mainnet");
    assert_eq!(plan["offline"], true);
    assert_eq!(plan["broadcast"], false);
    assert_eq!(plan["mainnet_ready"], false);
    assert_eq!(plan["contract_name"], "Amm");
    assert_eq!(plan["cellpack"], json!([1, 0, 0]));
    assert_eq!(plan["initializer"]["name"], "initialize");
    assert_eq!(plan["initializer"]["parameters"], json!(["deadline"]));
    assert_eq!(plan["initializer"]["incoming_assets"], 2);
    assert!(!plan["external_gates"].as_array().unwrap().is_empty());
    let wasm = BASE64
        .decode(plan["wasm_base64"].as_str().unwrap())
        .unwrap();
    let gz = BASE64
        .decode(plan["gzip_base64"].as_str().unwrap())
        .unwrap();
    let mut inflated = Vec::new();
    GzDecoder::new(gz.as_slice())
        .read_to_end(&mut inflated)
        .unwrap();
    assert_eq!(inflated, wasm);
    assert_eq!(plan["wasm_bytes"], wasm.len());
    assert_eq!(plan["gzip_bytes"], gz.len());
    assert_eq!(plan["sha256"], hex::encode(Sha256::digest(&wasm)));
    assert_eq!(plan["gzip_sha256"], hex::encode(Sha256::digest(&gz)));
    let witness = gz.len().div_ceil(4);
    assert_eq!(plan["witness_vbytes"], witness);
    assert_eq!(plan["estimated_vbytes"], 150 + witness);
    assert_eq!(plan["estimated_fee_sats"], 7 * (150 + witness));
    let rates = plan["fee_estimates"].as_array().unwrap();
    assert_eq!(rates.len(), 6);
    for (row, rate) in rates.iter().zip([1, 2, 5, 10, 25, 50]) {
        assert_eq!(row["fee_rate"], rate);
        assert_eq!(row["fee_sats"], rate * (150 + witness));
    }
    assert!(run(dir.path(), &["build"]).status.success());
    assert_eq!(wasm, fs::read(dir.path().join("dist/amm.wasm")).unwrap());
    assert_eq!(gz, fs::read(dir.path().join("dist/amm.wasm.gz")).unwrap());
}

#[test]
fn cli_verify_matches_checked_in_token_and_amm_dist_artifacts() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (rel_dir, wasm_name, template_src) in [
        ("contracts/token", "token.wasm", templates::TOKEN_TEMPLATE),
        ("contracts/amm", "amm.wasm", templates::AMM_TEMPLATE),
    ] {
        let contract_dir = repo_root.join(rel_dir);
        let dist_wasm = contract_dir.join("dist").join(wasm_name);
        let dist_gz = contract_dir.join("dist").join(format!("{wasm_name}.gz"));

        let out = Command::new(ra_bin())
            .args([
                "verify",
                dist_wasm.to_str().unwrap(),
                contract_dir.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "ra verify failed for {rel_dir}: {out:?}"
        );

        let template_dir = project(template_src);
        let out = Command::new(ra_bin())
            .args([
                "verify",
                dist_wasm.to_str().unwrap(),
                template_dir.path().to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "compiler template did not match {rel_dir}/dist/{wasm_name}: {out:?}"
        );

        let wasm_bytes = fs::read(&dist_wasm).unwrap();
        let gz_bytes = fs::read(&dist_gz).unwrap();
        let mut inflated = Vec::new();
        GzDecoder::new(gz_bytes.as_slice())
            .read_to_end(&mut inflated)
            .unwrap();
        assert_eq!(inflated, wasm_bytes, "gzip mismatch for {rel_dir}");
    }
}

#[test]
fn deploy_plan_rejects_invalid_networks_rates_and_fee_overflow() {
    let dir = project(HEIGHT_SOURCE);
    for (network, rate) in [
        ("testnet", "1"),
        ("regtest", "0"),
        ("signet", "18446744073709551615"),
    ] {
        assert!(
            !run(
                dir.path(),
                &[
                    "deploy-plan",
                    "--network",
                    network,
                    "--fee-rate",
                    rate,
                    "--json"
                ]
            )
            .status
            .success()
        );
    }
    for network in ["regtest", "signet", "mainnet"] {
        let output = run(
            dir.path(),
            &["deploy-plan", "--network", network, "--fee-rate", "2"],
        );
        assert!(output.status.success());
        let human = String::from_utf8(output.stdout).unwrap();
        for text in [network, "[1,0,0]", "Offline", "mainnet gates remain open"] {
            assert!(human.contains(text), "{human}");
        }
    }
}
