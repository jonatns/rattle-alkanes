//! The Rattle Alkanes compiler translates a Rattle-inspired language to WebAssembly for Alkanes.
//!
//! Compiles `.rt` contracts directly to validated Alkanes WebAssembly bytecode,
//! synthesizes Z3 `QF_NIA` `.smt2` proof obligations from `requires`/`ensures`/`prove!`,
//! generates typed TypeScript clients (`client.ts`), and formats `.rt` source.
//! Compiles cleanly to both native targets and `wasm32-unknown-unknown`.

pub mod ast;
pub mod audit;
pub mod check;
pub mod client;
pub mod codegen;
mod compiled;
pub mod fmt;
pub mod lexer;
mod liquidity;
pub mod parser;
pub mod smt;
pub mod templates;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use ast::{Contract, Diagnostic, Span, StorageField, StorageType, Type};
pub use audit::{AuditCheck, SecurityAudit, audit_wasm};
pub use codegen::{AbiMethod, AbiParam, ContractAbi};
pub use smt::ProofObligation;
pub use templates::{Template, all_templates, find_template};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompileOutput {
    pub contract_name: String,
    pub total: bool,
    pub wasm: Vec<u8>,
    pub audit: SecurityAudit,
    pub sha256: String,
    pub abi: ContractAbi,
    pub abi_json: String,
    pub smt2: String,
    pub obligations: Vec<ProofObligation>,
    pub client_ts: String,
}

/// Parse, type-check, synthesize Z3 proofs, emit validated Alkanes `.wasm`,
/// and generate `abi.json` and `client.ts` in one pure-Rust pass.
pub fn compile(source: &str) -> Result<CompileOutput, Diagnostic> {
    let contract = parser::parse(source)?;
    let checked = check::check(contract)?;
    let codegen::Emitted {
        wasm,
        abi,
        abi_json,
        audit,
        helpers,
    } = codegen::emit_audited_wasm(&checked)?;
    let (smt2, obligations) = smt::generate_smt(&checked, &wasm, &helpers);
    let client_ts = client::generate_client_ts(&checked.contract);

    let mut hasher = Sha256::new();
    hasher.update(&wasm);
    let sha256 = hex::encode(hasher.finalize());

    Ok(CompileOutput {
        contract_name: checked.contract.name,
        total: checked.contract.total,
        wasm,
        audit,
        sha256,
        abi,
        abi_json,
        smt2,
        obligations,
        client_ts,
    })
}

/// Parse and format a Rattle Alkanes `.rt` source string canonically.
pub fn format_source(source: &str) -> Result<String, Diagnostic> {
    let contract = parser::parse(source)?;
    Ok(fmt::format_contract(&contract))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiles_all_builtin_templates_deterministically() {
        for tmpl in all_templates() {
            let out1 = compile(tmpl.source)
                .unwrap_or_else(|e| panic!("template `{}` failed to compile: {e}", tmpl.id));
            let out2 = compile(tmpl.source).unwrap();
            assert_eq!(
                out1.wasm, out2.wasm,
                "non-deterministic WASM for {}",
                tmpl.id
            );
            assert_eq!(out1.sha256, out2.sha256);
            assert!(
                !out1.obligations.is_empty(),
                "template `{}` should emit Z3 proof obligations",
                tmpl.id
            );
            assert!(
                out1.wasm.len() < if tmpl.id == "amm" { 12288 } else { 4096 },
                "template `{}` WASM unexpectedly large: {} bytes",
                tmpl.id,
                out1.wasm.len()
            );
            assert!(out1.client_ts.contains("export const encode"));
        }
    }

    #[test]
    fn formatter_roundtrips_all_templates() {
        for tmpl in all_templates() {
            let formatted = format_source(tmpl.source)
                .unwrap_or_else(|e| panic!("format failed on `{}`: {e}", tmpl.id));
            let formatted2 = format_source(&formatted)
                .unwrap_or_else(|e| panic!("second format failed on `{}`: {e}", tmpl.id));
            assert_eq!(
                formatted, formatted2,
                "formatter not idempotent on {}",
                tmpl.id
            );
            let out_orig = compile(tmpl.source).unwrap();
            let out_fmt = compile(&formatted).unwrap();
            assert_eq!(
                out_orig.sha256, out_fmt.sha256,
                "formatted source changed bytecode for {}",
                tmpl.id
            );
        }
    }

    #[test]
    fn supports_unicode_rattle_operators() {
        let src = r#"
        #![total]
        alkane UnicodeCheck {
            storage { v: u64 = "/v", }
            fn clamp(x: u64, cap: u64) -> u64
                requires { cap > 0 }
                ensures { result ≤ cap }
                ensures { x ≤ cap → result ≡ x }
            {
                if x ≤ cap { x } else { cap }
            }
            #[opcode(0)]
            pub fn run(x: u64) -> u64 {
                clamp(x, 100)
            }
        }
        "#;
        let out = compile(src).expect("unicode operators should compile");
        assert!(out.smt2.contains("CLAIM: clamp.ensures.1"));
        assert!(out.smt2.contains("CLAIM: clamp.ensures.2"));
    }

    #[test]
    fn rejects_storage_access_in_pure_helper() {
        let src = r#"
        alkane BadPure {
            storage { x: u64 = "/x", }
            fn bad() -> u64 { storage::get(x) }
            #[opcode(0)]
            pub fn run() -> u64 { bad() }
        }
        "#;
        let err = compile(src).unwrap_err();
        assert!(err.message.contains("pure helper"));
    }
}
