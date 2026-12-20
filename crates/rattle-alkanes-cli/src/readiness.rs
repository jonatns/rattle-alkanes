//! Local verification and offline size estimates, shared by the CLI and MCP.

use std::path::Path;

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use clap::ValueEnum;
use rattle_alkanes_compiler::{SecurityAudit, compile, parser};
use serde::Serialize;

use crate::{ProofReport, gzip_bytes, read_project, run_vm_checks, run_z3_on_smt, sha256_hex};

const EXTERNAL_GATES: &[&str] = &[
    "Obtain an independent third-party audit of the contract, compiler and host assumptions.",
    "Replay the exact artifact on Bitcoin Core regtest with a compatible Alkanes indexer. Verify CREATE, state, transfers and reverts.",
    "Verify the live target indexer version, network, synchronization and execution limits.",
    "Review issuance, fees, initializer arguments and incoming assets. Verify the final artifact hashes independently.",
    "Confirm a BTC-only funding output with an asset-aware wallet. Check postage, change, fees, reveal recovery and mempool policy before signing.",
];

#[derive(Serialize)]
pub(super) struct AuditReport {
    ok: bool,
    contract_name: String,
    sha256: String,
    deterministic: bool,
    audit: SecurityAudit,
    proof: Option<ProofReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    proof_error: Option<String>,
    vm_tests: VmReport,
    mainnet_ready: bool,
    external_gates: &'static [&'static str],
}

#[derive(Serialize)]
struct VmReport {
    ok: bool,
    checks: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

pub(super) fn audit_source(source: &str) -> Result<AuditReport, String> {
    let out = compile(source).map_err(|d| d.to_string())?;
    let repeat = compile(source).map_err(|d| d.to_string())?;
    let deterministic = out.wasm == repeat.wasm
        && out.sha256 == sha256_hex(&out.wasm)
        && out.abi_json == repeat.abi_json
        && out.smt2 == repeat.smt2
        && out.client_ts == repeat.client_ts;
    let (proof, proof_error) = match run_z3_on_smt(&out.smt2, &out.obligations) {
        Ok(report) => (Some(report), None),
        Err(error) => (None, Some(error)),
    };
    // A missing solver or failed proof must not suppress the VM results.
    let mut checks = Vec::new();
    let error = run_vm_checks(&out, &mut checks).err();
    let vm_tests = VmReport {
        ok: error.is_none(),
        checks,
        error,
    };
    let ok =
        deterministic && out.audit.passed && proof.as_ref().is_some_and(|p| p.ok) && vm_tests.ok;
    Ok(AuditReport {
        ok,
        contract_name: out.contract_name,
        sha256: out.sha256,
        deterministic,
        audit: out.audit,
        proof,
        proof_error,
        vm_tests,
        mainnet_ready: false,
        external_gates: EXTERNAL_GATES,
    })
}

fn print_json(report: &impl Serialize) -> Result<(), String> {
    println!(
        "{}",
        serde_json::to_string_pretty(report).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn status(passed: bool) -> &'static str {
    if passed { "PASS" } else { "FAIL" }
}

fn print_gates() {
    println!("\nExternal mainnet gates remain open");
    for gate in EXTERNAL_GATES {
        println!("  [ ] {gate}");
    }
}

fn print_audit(report: &AuditReport) {
    println!(
        "Local audit of {}    [{}]",
        report.contract_name,
        status(report.ok)
    );
    println!("SHA-256  {}", report.sha256);
    println!(
        "[{}] Deterministic compilation across two builds",
        status(report.deterministic)
    );
    let checks = &report.audit.checks;
    println!(
        "[{}] WASM bytecode    {}/{} structural checks passed",
        status(report.audit.passed),
        checks.iter().filter(|c| c.passed).count(),
        checks.len()
    );
    for check in checks {
        println!(
            "  [{}] {}    {}",
            status(check.passed),
            check.name,
            check.detail
        );
    }
    if let Some(p) = &report.proof {
        if p.total_claims == 0 {
            println!("[FAIL] Z3 math    no proof obligations generated");
        } else {
            println!(
                "[{}] Z3 math    {}/{} claims proved under the model assumptions ({})",
                status(p.ok),
                p.unsat_claims,
                p.total_claims,
                p.solver_version
            );
            for claim in p.claims.iter().filter(|c| c.status != "unsat") {
                println!("  [FAIL] {}    {}", claim.name, claim.status);
            }
        }
    } else if let Some(error) = &report.proof_error {
        println!("[FAIL] Z3 math    {error}");
    }
    let vm = &report.vm_tests;
    println!(
        "[{}] Embedded VM    {} checks passed",
        status(vm.ok),
        vm.checks.len()
    );
    for label in &vm.checks {
        println!("  [PASS] {label}");
    }
    if let Some(error) = &vm.error {
        println!("  [FAIL] {error}");
    }
    print_gates();
}

pub(super) fn cmd_audit(dir: &Path, json: bool) -> Result<(), String> {
    let result = read_project(dir).and_then(|(_, src)| audit_source(&src));
    let report = with_json_error(result, json)?;
    if json {
        print_json(&report)?;
    } else {
        print_audit(&report);
    }
    if report.ok {
        Ok(())
    } else {
        Err("one or more local audit stages failed".into())
    }
}

fn with_json_error<T>(result: Result<T, String>, json: bool) -> Result<T, String> {
    result.inspect_err(|error| {
        if json {
            println!(
                "{}",
                serde_json::json!({"ok": false, "error": error, "mainnet_ready": false})
            );
        }
    })
}

#[derive(Clone, Copy, Serialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub(super) enum Network {
    Regtest,
    Signet,
    Mainnet,
}

#[derive(Serialize)]
struct FeeEstimate {
    fee_rate: u64,
    fee_sats: u64,
}

pub(super) const REVEAL_OVERHEAD_VB: usize = 150;
const FEE_MODEL: &str = "Illustrative reveal only. Add 150 vB to the gzip payload weight rounded up to vBytes. Commit fees, postage and change are separate. Verify actual transaction weights and current fee rates.";
const CELLPACK_SPEC: &str = "Alkanes CREATE [1,0,0] calls opcode 0. Include one gzip payload in a Taproot BIN envelope and provide any required inputs and assets.";

#[derive(Serialize)]
struct DeploymentPlan {
    contract_name: String,
    network: Network,
    offline: bool,
    broadcast: bool,
    wasm_bytes: usize,
    gzip_bytes: usize,
    sha256: String,
    gzip_sha256: String,
    wasm_base64: String,
    gzip_base64: String,
    witness_vbytes: usize,
    estimated_vbytes: usize,
    fee_model: &'static str,
    fee_rate: u64,
    estimated_fee_sats: u64,
    fee_estimates: Vec<FeeEstimate>,
    cellpack: [u8; 3],
    cellpack_spec: &'static str,
    initializer: Option<Initializer>,
    mainnet_ready: bool,
    external_gates: &'static [&'static str],
}

#[derive(Serialize)]
struct Initializer {
    name: String,
    parameters: Vec<String>,
    incoming_assets: u32,
}

fn deploy_plan(dir: &Path, network: Network, fee_rate: u64) -> Result<DeploymentPlan, String> {
    let (_, src) = read_project(dir)?;
    let out = compile(&src).map_err(|d| d.to_string())?;
    if !out.audit.passed {
        return Err("WASM bytecode audit failed".into());
    }
    // Incoming asset counts are source attributes and are absent from __meta.
    let initializer = parser::parse(&src)
        .map_err(|d| d.to_string())?
        .functions
        .into_iter()
        .find(|f| f.opcode == Some(0))
        .map(|f| Initializer {
            name: f.name,
            parameters: f.params.into_iter().map(|(name, _, _)| name).collect(),
            incoming_assets: f.incoming.unwrap_or(0),
        });
    let gz = gzip_bytes(&out.wasm)?;
    let witness_vbytes = gz.len().div_ceil(4);
    let estimated_vbytes = REVEAL_OVERHEAD_VB + witness_vbytes;
    let fee = |rate: u64| {
        rate.checked_mul(estimated_vbytes as u64)
            .ok_or_else(|| "estimated fee exceeds u64 satoshis".to_string())
    };
    let mut fee_estimates = Vec::new();
    for rate in [1, 2, 5, 10, 25, 50] {
        fee_estimates.push(FeeEstimate {
            fee_rate: rate,
            fee_sats: fee(rate)?,
        });
    }
    Ok(DeploymentPlan {
        contract_name: out.contract_name,
        network,
        offline: true,
        broadcast: false,
        wasm_bytes: out.wasm.len(),
        gzip_bytes: gz.len(),
        sha256: out.sha256,
        gzip_sha256: sha256_hex(&gz),
        wasm_base64: BASE64.encode(&out.wasm),
        gzip_base64: BASE64.encode(&gz),
        witness_vbytes,
        estimated_vbytes,
        fee_model: FEE_MODEL,
        fee_rate,
        estimated_fee_sats: fee(fee_rate)?,
        fee_estimates,
        cellpack: [1, 0, 0],
        cellpack_spec: CELLPACK_SPEC,
        initializer,
        mainnet_ready: false,
        external_gates: EXTERNAL_GATES,
    })
}

pub(super) fn cmd_deploy_plan(
    dir: &Path,
    fee_rate: u64,
    network: Network,
    json: bool,
) -> Result<(), String> {
    let p = with_json_error(deploy_plan(dir, network, fee_rate), json)?;
    if json {
        return print_json(&p);
    }
    let network = p.network.to_possible_value().unwrap();
    println!(
        "Offline deployment plan for {} on {}",
        p.contract_name,
        network.get_name()
    );
    println!("No keys, signing, wallet access or broadcast.");
    println!(
        "  .wasm     {:>7} bytes    SHA-256 {}",
        p.wasm_bytes, p.sha256
    );
    println!(
        "  .wasm.gz  {:>7} bytes    SHA-256 {}",
        p.gzip_bytes, p.gzip_sha256
    );
    println!("  Witness payload    {} vB", p.witness_vbytes);
    println!(
        "  Estimated reveal   {} vB    {} sats at {} sat/vB",
        p.estimated_vbytes, p.estimated_fee_sats, p.fee_rate
    );
    println!("{}", p.fee_model);
    println!("\n  sat/vB   Estimated reveal fee (sats)");
    for estimate in &p.fee_estimates {
        println!("  {:>6}   {:>10}", estimate.fee_rate, estimate.fee_sats);
    }
    println!("\nCellpack    {}", p.cellpack_spec);
    match &p.initializer {
        Some(init) => println!(
            "  {}({}) requires {} incoming asset(s)",
            init.name,
            init.parameters.join(", "),
            init.incoming_assets
        ),
        None => println!("  WARNING    No opcode 0 handler. The standard CREATE call will revert."),
    }
    print_gates();
    Ok(())
}
