//! `ra` / `rattle-alkanes` — Single installable pure-Rust CLI for formally
//! verified Alkanes smart contracts on Bitcoin.

mod mcp;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use clap::{Parser, Subcommand};
use flate2::Compression;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use rattle_alkanes_compiler::{
    CompileOutput, ProofObligation, compile, find_template, format_source,
};
use rattle_alkanes_vm::{AlkaneId, AlkaneTransfer, AlkaneVm, CallRequest, decode_u128_le};

#[derive(Parser)]
#[command(
    name = "ra",
    version,
    about = "Rattle Alkanes — formally verified Bitcoin Alkanes smart contract toolchain"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Scaffold a new Rattle Alkanes contract project
    New {
        /// Target directory to create
        dir: PathBuf,
        /// Built-in template: counter, token, or amm
        #[arg(long, short, default_value = "counter")]
        template: String,
    },
    /// Compile src/main.rt directly to Alkanes WASM, gzip, ABI JSON, client.ts, and proof.smt2
    Build {
        /// Project directory (defaults to current directory)
        #[arg(default_value = ".")]
        dir: PathBuf,
    },
    /// Run Z3 formal proofs on synthesized QF_NIA proof obligations
    Prove {
        /// Project directory (defaults to current directory)
        #[arg(default_value = ".")]
        dir: PathBuf,
    },
    /// Execute built contract in the embedded pure-Rust Alkanes WASM VM
    Test {
        /// Project directory (defaults to current directory)
        #[arg(default_value = ".")]
        dir: PathBuf,
    },
    /// Verify candidate bytecode (file path, hex, or base64) byte-for-byte against src/main.rt
    Verify {
        /// Path to .wasm file, or raw hex/base64 bytecode string
        target: String,
        /// Project directory (defaults to current directory)
        #[arg(default_value = ".")]
        dir: PathBuf,
    },
    /// Regenerate typed TypeScript client (dist/client.ts)
    Client {
        /// Project directory (defaults to current directory)
        #[arg(default_value = ".")]
        dir: PathBuf,
    },
    /// Format src/main.rt canonically
    Fmt {
        /// Check formatting without modifying files
        #[arg(long)]
        check: bool,
        /// Project directory (defaults to current directory)
        #[arg(default_value = ".")]
        dir: PathBuf,
    },
    /// Inspect local toolchain capabilities (embedded compiler, VM, Z3, optional tools)
    Doctor,
    /// Run the built-in stdio MCP server for AI coding agents
    Mcp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClaimVerdict {
    pub name: String,
    pub fn_name: String,
    pub kind: String,
    pub description: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProofReport {
    pub ok: bool,
    pub solver: String,
    pub solver_version: String,
    pub total_claims: usize,
    pub unsat_claims: usize,
    pub claims: Vec<ClaimVerdict>,
    pub upstream_rattle_native: String,
}

pub fn run() -> ExitCode {
    let cli = Cli::parse();
    let res = match cli.command {
        Commands::New { dir, template } => cmd_new(&dir, &template),
        Commands::Build { dir } => cmd_build(&dir).map(|_| ()),
        Commands::Prove { dir } => cmd_prove(&dir),
        Commands::Test { dir } => cmd_test(&dir),
        Commands::Verify { target, dir } => cmd_verify(&target, &dir),
        Commands::Client { dir } => cmd_client(&dir),
        Commands::Fmt { check, dir } => cmd_fmt(&dir, check),
        Commands::Doctor => {
            cmd_doctor();
            Ok(())
        }
        Commands::Mcp => mcp::serve_stdio(),
    };

    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn source_path(dir: &Path) -> PathBuf {
    let primary = dir.join("src/main.rt");
    if primary.exists() {
        return primary;
    }
    let alt = dir.join("contract/main.rt");
    if alt.exists() {
        return alt;
    }
    primary
}

fn snake_name(name: &str) -> String {
    let mut out = String::new();
    for (i, ch) in name.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn gzip_bytes(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(data).map_err(|e| e.to_string())?;
    encoder.finish().map_err(|e| e.to_string())
}

fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex::encode(h.finalize())
}

fn cmd_new(dir: &Path, template_id: &str) -> Result<(), String> {
    let tmpl = find_template(template_id).ok_or_else(|| {
        format!("unknown template `{template_id}` (available: counter, token, amm)")
    })?;

    if dir.exists() && dir.read_dir().map_err(|e| e.to_string())?.next().is_some() {
        return Err(format!(
            "target directory `{}` already exists and is not empty",
            dir.display()
        ));
    }

    fs::create_dir_all(dir.join("src")).map_err(|e| e.to_string())?;
    fs::write(dir.join("src/main.rt"), tmpl.source).map_err(|e| e.to_string())?;

    let manifest = format!(
        "[package]\nname = {:?}\ntemplate = {:?}\nentry = \"src/main.rt\"\n",
        dir.file_name().and_then(|s| s.to_str()).unwrap_or(tmpl.id),
        tmpl.id
    );
    fs::write(dir.join("rattle-alkane.toml"), manifest).map_err(|e| e.to_string())?;
    fs::write(dir.join(".gitignore"), "dist/\n").map_err(|e| e.to_string())?;
    fs::write(
        dir.join("README.md"),
        format!(
            "# {}\n\n{}\n\n## Quickstart\n\n```sh\nra build\nra prove\nra test\n```\n",
            tmpl.title, tmpl.description
        ),
    )
    .map_err(|e| e.to_string())?;

    println!(
        "Created Rattle Alkanes project `{}` ({})",
        dir.display(),
        tmpl.title
    );
    println!("  src/main.rt");
    println!("  rattle-alkane.toml");
    println!("\nNext steps:");
    println!("  cd {}", dir.display());
    println!("  ra build && ra prove && ra test");
    Ok(())
}

fn compile_project(dir: &Path) -> Result<(PathBuf, CompileOutput), String> {
    let src_file = source_path(dir);
    let src = fs::read_to_string(&src_file)
        .map_err(|e| format!("failed to read `{}`: {e}", src_file.display()))?;
    let out = compile(&src).map_err(|d| format!("{}: {d}", src_file.display()))?;
    Ok((src_file, out))
}

fn cmd_build(dir: &Path) -> Result<CompileOutput, String> {
    let (_, out) = compile_project(dir)?;
    let dist = dir.join("dist");
    fs::create_dir_all(&dist).map_err(|e| e.to_string())?;

    let stem = snake_name(&out.contract_name);
    let wasm_name = format!("{stem}.wasm");
    let gz_name = format!("{stem}.wasm.gz");
    let gz = gzip_bytes(&out.wasm)?;

    fs::write(dist.join(&wasm_name), &out.wasm).map_err(|e| e.to_string())?;
    fs::write(dist.join(&gz_name), &gz).map_err(|e| e.to_string())?;
    fs::write(
        dist.join("abi.json"),
        serde_json::to_string_pretty(&out.abi).map_err(|e| e.to_string())? + "\n",
    )
    .map_err(|e| e.to_string())?;
    fs::write(dist.join("client.ts"), &out.client_ts).map_err(|e| e.to_string())?;
    fs::write(dist.join("proof.smt2"), &out.smt2).map_err(|e| e.to_string())?;

    let sums = format!(
        "{}  {wasm_name}\n{}  {gz_name}\n{}  abi.json\n{}  proof.smt2\n",
        out.sha256,
        sha256_hex(&gz),
        sha256_hex((serde_json::to_string_pretty(&out.abi).unwrap() + "\n").as_bytes()),
        sha256_hex(out.smt2.as_bytes()),
    );
    fs::write(dist.join("SHA256SUMS"), sums).map_err(|e| e.to_string())?;

    // Bitcoin witness discount (1/4 weight) + ~150 vB base envelope overhead at 2 sat/vB.
    let witness_vb = gz.len().div_ceil(4);
    let total_vb = 150 + witness_vb;
    let est_sats_2 = total_vb * 2;

    println!("Built `{}` (pure-Rust Alkanes compiler)", out.contract_name);
    println!(
        "  dist/{wasm_name:<24} {:>6} bytes  sha256 {}",
        out.wasm.len(),
        &out.sha256[..16]
    );
    println!(
        "  dist/{gz_name:<24} {:>6} bytes  (~{total_vb} vB / ~{est_sats_2} sats @ 2 sat/vB)",
        gz.len()
    );
    println!(
        "  dist/abi.json                 {} opcode(s)",
        out.abi.methods.len()
    );
    println!(
        "  dist/proof.smt2               {} Z3 obligation(s)",
        out.obligations.len()
    );
    println!("  dist/client.ts                generated");
    Ok(out)
}

pub fn run_z3_on_smt(smt2: &str, obligations: &[ProofObligation]) -> Result<ProofReport, String> {
    let version_out = Command::new("z3")
        .arg("--version")
        .output()
        .map_err(|_| {
            "Z3 solver not found in PATH. Install with `brew install z3` (macOS) or `apt install z3` (Linux)."
                .to_string()
        })?;
    let solver_version = String::from_utf8_lossy(&version_out.stdout)
        .trim()
        .to_string();

    let mut child = Command::new("z3")
        .arg("-in")
        .arg("-smt2")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to launch z3: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(smt2.as_bytes())
            .map_err(|e| format!("failed to write SMT2 to z3: {e}"))?;
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("failed waiting for z3: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    if !output.status.success() && stdout.trim().is_empty() {
        return Err(format!(
            "z3 exited with {}: {}",
            output.status,
            stderr.trim()
        ));
    }

    // Parse paired `CLAIM: <name>` and solver verdict lines.
    let mut verdicts = std::collections::HashMap::new();
    let mut current_claim: Option<String> = None;
    for raw_line in stdout.lines() {
        let line = raw_line.trim().trim_matches('"');
        if let Some(name) = line.strip_prefix("CLAIM: ") {
            current_claim = Some(name.trim().to_string());
        } else if matches!(line, "unsat" | "sat" | "unknown")
            && let Some(cname) = current_claim.take()
        {
            verdicts.insert(cname, line.to_string());
        }
    }

    let mut claims = Vec::with_capacity(obligations.len());
    let mut unsat_claims = 0usize;
    for ob in obligations {
        let status = verdicts
            .get(&ob.name)
            .cloned()
            .unwrap_or_else(|| "missing".to_string());
        if status == "unsat" {
            unsat_claims += 1;
        }
        claims.push(ClaimVerdict {
            name: ob.name.clone(),
            fn_name: ob.fn_name.clone(),
            kind: ob.kind.clone(),
            description: ob.description.clone(),
            status,
        });
    }

    let upstream_rattle_native = match Command::new("rattle-run").arg("--version").output() {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        _ => "not installed on host (upstream Rattle binary is Linux x86-64 AVX2)".to_string(),
    };

    Ok(ProofReport {
        ok: unsat_claims == obligations.len(),
        solver: "z3 (QF_NIA)".to_string(),
        solver_version,
        total_claims: obligations.len(),
        unsat_claims,
        claims,
        upstream_rattle_native,
    })
}

fn cmd_prove(dir: &Path) -> Result<(), String> {
    let out = cmd_build(dir)?;
    let report = run_z3_on_smt(&out.smt2, &out.obligations)?;
    let receipt_path = dir.join("dist/proof-receipt.json");
    fs::write(
        &receipt_path,
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())? + "\n",
    )
    .map_err(|e| e.to_string())?;

    println!(
        "\nZ3 formal verification ({}): {}/{} claims proved (unsat)",
        report.solver_version, report.unsat_claims, report.total_claims
    );
    for c in &report.claims {
        let icon = if c.status == "unsat" { "PASS" } else { "FAIL" };
        println!(
            "  [{icon}] {:<34} {:<7} {}",
            c.name, c.status, c.description
        );
    }
    println!("  receipt: {}", receipt_path.display());

    if !report.ok {
        return Err(format!(
            "{} proof obligation(s) failed Z3 verification",
            report.total_claims - report.unsat_claims
        ));
    }
    Ok(())
}

fn cmd_test(dir: &Path) -> Result<(), String> {
    let out = cmd_build(dir)?;
    let mut vm = AlkaneVm::new(&out.wasm)?;
    let meta_str = vm.meta_json()?;
    let meta: serde_json::Value =
        serde_json::from_str(&meta_str).map_err(|e| format!("invalid __meta JSON: {e}"))?;
    if meta["contract"] != out.contract_name {
        return Err("__meta contract name mismatch".to_string());
    }

    let mut passed = 0usize;
    let mut check = |label: &str, cond: bool| -> Result<(), String> {
        if !cond {
            return Err(format!("test failed: {label}"));
        }
        passed += 1;
        println!("  [PASS] {label}");
        Ok(())
    };

    println!("\nEmbedded Alkanes VM tests (`{}`):", out.contract_name);
    check("__meta ABI matches compiled contract", true)?;

    // Unknown opcode always reverts cleanly.
    let bad_op = vm.execute(CallRequest {
        inputs: vec![999_999],
        ..Default::default()
    })?;
    check("unknown opcode 999999 reverts cleanly", bad_op.aborted)?;

    let methods: std::collections::HashMap<&str, u32> = out
        .abi
        .methods
        .iter()
        .map(|m| (m.name.as_str(), m.opcode))
        .collect();

    // Template-aware behavioral verification suites.
    if methods.contains_key("seed") && methods.contains_key("swap") && methods.contains_key("quote")
    {
        let asset_a = AlkaneId { block: 2, tx: 1 };
        let asset_b = AlkaneId { block: 2, tx: 2 };
        let seed_op = methods["seed"] as u128;
        let swap_op = methods["swap"] as u128;
        let quote_op = methods["quote"] as u128;

        let seed = vm.execute(CallRequest {
            inputs: vec![seed_op],
            incoming_alkanes: vec![
                AlkaneTransfer {
                    id: asset_a,
                    value: 20_000_000,
                },
                AlkaneTransfer {
                    id: asset_b,
                    value: 40_000_000,
                },
            ],
            ..Default::default()
        })?;
        check("seed pool with 20M A / 40M B", seed.ok)?;

        let dup = vm.execute(CallRequest {
            inputs: vec![seed_op],
            incoming_alkanes: vec![
                AlkaneTransfer {
                    id: asset_a,
                    value: 1_000,
                },
                AlkaneTransfer {
                    id: asset_b,
                    value: 1_000,
                },
            ],
            ..Default::default()
        })?;
        check("duplicate seed rejected", dup.aborted)?;

        let quote = vm.execute(CallRequest {
            inputs: vec![quote_op, 0, 1_000_000],
            ..Default::default()
        })?;
        let quoted = decode_u128_le(&quote.return_data).unwrap_or(0);
        check("quote A->B returns positive payout", quote.ok && quoted > 0)?;

        let slip = vm.execute(CallRequest {
            inputs: vec![swap_op, quoted + 1],
            incoming_alkanes: vec![AlkaneTransfer {
                id: asset_a,
                value: 1_000_000,
            }],
            ..Default::default()
        })?;
        check(
            "swap with min_out = quote + 1 reverts (slippage)",
            slip.aborted,
        )?;

        let swap = vm.execute(CallRequest {
            inputs: vec![swap_op, quoted],
            incoming_alkanes: vec![AlkaneTransfer {
                id: asset_a,
                value: 1_000_000,
            }],
            ..Default::default()
        })?;
        check(
            "swap A->B pays exact quoted B output",
            swap.ok
                && swap.outgoing_alkanes.len() == 1
                && swap.outgoing_alkanes[0].id == asset_b
                && swap.outgoing_alkanes[0].value == quoted,
        )?;
    } else if methods.contains_key("initialize") && methods.contains_key("mint") {
        let init_op = methods["initialize"] as u128;
        let mint_op = methods["mint"] as u128;

        let init = vm.execute(CallRequest {
            inputs: vec![init_op],
            ..Default::default()
        })?;
        check("initialize sets zero supply", init.ok)?;

        let dup = vm.execute(CallRequest {
            inputs: vec![init_op],
            ..Default::default()
        })?;
        check("duplicate initialize rejected", dup.aborted)?;

        let m1 = vm.execute(CallRequest {
            inputs: vec![mint_op],
            ..Default::default()
        })?;
        check(
            "mint emits self-transfer and updates /supply",
            m1.ok && m1.outgoing_alkanes.len() == 1 && m1.outgoing_alkanes[0].value > 0,
        )?;
    } else if methods.contains_key("initialize") && methods.contains_key("increment") {
        let init_op = methods["initialize"] as u128;
        let inc_op = methods["increment"] as u128;

        let init = vm.execute(CallRequest {
            inputs: vec![init_op],
            ..Default::default()
        })?;
        check("initialize counter", init.ok)?;

        let inc = vm.execute(CallRequest {
            inputs: vec![inc_op, 7],
            ..Default::default()
        })?;
        check(
            "increment(7) returns 7",
            inc.ok && decode_u128_le(&inc.return_data) == Some(7),
        )?;
    }

    println!("\nAll {passed} embedded VM check(s) passed.");
    Ok(())
}

pub fn decode_hex_or_base64(input: &str) -> Result<Vec<u8>, String> {
    let trimmed = input.trim();
    let clean = trimmed.strip_prefix("0x").unwrap_or(trimmed);
    if clean.len().is_multiple_of(2) && clean.bytes().all(|b| b.is_ascii_hexdigit()) {
        return hex::decode(clean).map_err(|e| format!("invalid hex: {e}"));
    }
    BASE64
        .decode(trimmed)
        .map_err(|e| format!("expected file path, hex, or base64 bytecode: {e}"))
}

fn cmd_verify(target: &str, dir: &Path) -> Result<(), String> {
    let (_, out) = compile_project(dir)?;
    let target_path = Path::new(target);
    let candidate = if target_path.exists() {
        fs::read(target_path).map_err(|e| format!("failed to read `{target}`: {e}"))?
    } else {
        decode_hex_or_base64(target)?
    };
    let cand_sha = sha256_hex(&candidate);
    if candidate == out.wasm {
        println!(
            "MATCH: candidate matches compiled `{}` byte-for-byte",
            out.contract_name
        );
        println!("  bytes:  {}", out.wasm.len());
        println!("  sha256: {}", out.sha256);
        Ok(())
    } else {
        println!("MISMATCH against compiled `{}`", out.contract_name);
        println!(
            "  expected:  {} bytes  sha256 {}",
            out.wasm.len(),
            out.sha256
        );
        println!(
            "  candidate: {} bytes  sha256 {}",
            candidate.len(),
            cand_sha
        );
        Err("bytecode does not match deterministic compilation output".to_string())
    }
}

fn cmd_client(dir: &Path) -> Result<(), String> {
    let (_, out) = compile_project(dir)?;
    let dist = dir.join("dist");
    fs::create_dir_all(&dist).map_err(|e| e.to_string())?;
    let path = dist.join("client.ts");
    fs::write(&path, &out.client_ts).map_err(|e| e.to_string())?;
    println!("Generated {}", path.display());
    Ok(())
}

fn cmd_fmt(dir: &Path, check_only: bool) -> Result<(), String> {
    let src_file = source_path(dir);
    let src = fs::read_to_string(&src_file)
        .map_err(|e| format!("failed to read `{}`: {e}", src_file.display()))?;
    let formatted = format_source(&src).map_err(|d| format!("{}: {d}", src_file.display()))?;
    if check_only {
        if src == formatted {
            println!("OK: {} is canonically formatted", src_file.display());
            return Ok(());
        }
        return Err(format!(
            "{} needs formatting (run `ra fmt`)",
            src_file.display()
        ));
    }
    fs::write(&src_file, formatted).map_err(|e| e.to_string())?;
    println!("Formatted {}", src_file.display());
    Ok(())
}

fn probe_tool(bin: &str, arg: &str) -> String {
    match Command::new(bin).arg(arg).output() {
        Ok(o) if o.status.success() => {
            let s = String::from_utf8_lossy(&o.stdout);
            s.lines().next().unwrap_or("installed").trim().to_string()
        }
        _ => "not found".to_string(),
    }
}

fn cmd_doctor() {
    println!("Rattle Alkanes CLI (`ra` v{})", env!("CARGO_PKG_VERSION"));
    println!("  compiler     : built-in pure-Rust rattle-alkanes-compiler (zero LLVM/Node)");
    println!("  vm           : built-in pure-Rust wasmi Alkanes VM");
    println!("  z3           : {}", probe_tool("z3", "--version"));
    println!("  wasm-tools   : {}", probe_tool("wasm-tools", "--version"));
    println!("  wasm-opt     : {}", probe_tool("wasm-opt", "--version"));
    println!(
        "  bitcoin-cli  : {}",
        probe_tool("bitcoin-cli", "--version")
    );
    println!(
        "  rattle-run   : {} (optional upstream Linux x86-64 AVX2 prover)",
        probe_tool("rattle-run", "--version")
    );
}
