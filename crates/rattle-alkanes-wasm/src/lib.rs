//! WebAssembly (`wasm-bindgen`) browser bindings for `rattle-alkanes-compiler`.
//!
//! Enables live, zero-server `.rt` -> Alkanes `.wasm` compilation, formatting,
//! TypeScript client generation, and Z3 SMT-LIB2 synthesis directly inside the browser.

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::Serialize;
use wasm_bindgen::prelude::*;

use rattle_alkanes_compiler::{
    ContractAbi, Diagnostic, ProofObligation, SecurityAudit, all_templates, compile, format_source,
};

#[derive(Serialize)]
struct CompileResponse {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    contract_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    wasm_base64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    wasm_size: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audit: Option<SecurityAudit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    abi: Option<ContractAbi>,
    #[serde(skip_serializing_if = "Option::is_none")]
    abi_json: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    smt2: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    obligations: Option<Vec<ProofObligation>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    client_ts: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<Diagnostic>,
}

#[derive(Serialize)]
struct FormatResponse {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    formatted: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<Diagnostic>,
}

/// Compile a Rattle Alkanes `.rt` contract directly in the browser.
/// Returns a JSON string with either `{ ok: true, wasm_base64, sha256, audit, abi, smt2, client_ts, ... }`
/// or `{ ok: false, error: { line, col, message, suggestion } }`.
#[wasm_bindgen]
pub fn compile_rattle(source: &str) -> String {
    let resp = match compile(source) {
        Ok(out) => CompileResponse {
            ok: true,
            contract_name: Some(out.contract_name),
            total: Some(out.total),
            wasm_size: Some(out.wasm.len()),
            wasm_base64: Some(BASE64.encode(&out.wasm)),
            sha256: Some(out.sha256),
            audit: Some(out.audit),
            abi: Some(out.abi),
            abi_json: Some(out.abi_json),
            smt2: Some(out.smt2),
            obligations: Some(out.obligations),
            client_ts: Some(out.client_ts),
            error: None,
        },
        Err(err) => CompileResponse {
            ok: false,
            contract_name: None,
            total: None,
            wasm_base64: None,
            wasm_size: None,
            sha256: None,
            audit: None,
            abi: None,
            abi_json: None,
            smt2: None,
            obligations: None,
            client_ts: None,
            error: Some(err),
        },
    };
    serde_json::to_string(&resp).unwrap_or_else(|e| {
        format!(
            "{{\"ok\":false,\"error\":{{\"line\":1,\"col\":1,\"message\":{:?}}}}}",
            e.to_string()
        )
    })
}

/// Format a Rattle Alkanes `.rt` source string canonically.
#[wasm_bindgen]
pub fn format_rattle(source: &str) -> String {
    let resp = match format_source(source) {
        Ok(formatted) => FormatResponse {
            ok: true,
            formatted: Some(formatted),
            error: None,
        },
        Err(err) => FormatResponse {
            ok: false,
            formatted: None,
            error: Some(err),
        },
    };
    serde_json::to_string(&resp).unwrap_or_else(|e| {
        format!(
            "{{\"ok\":false,\"error\":{{\"line\":1,\"col\":1,\"message\":{:?}}}}}",
            e.to_string()
        )
    })
}

/// Return all built-in Rattle Alkanes templates as a JSON array.
#[wasm_bindgen]
pub fn list_templates() -> String {
    serde_json::to_string(&all_templates()).unwrap_or_else(|_| "[]".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_response_reports_bytecode_checks_only_on_success() {
        let source = "alkane Clock { #[opcode(0)] pub fn now() -> u64 { block_height() } }";
        let ok: serde_json::Value = serde_json::from_str(&compile_rattle(source)).unwrap();
        assert_eq!(ok["audit"]["passed"], true);
        assert!(!ok["audit"]["checks"].as_array().unwrap().is_empty());
        let error: serde_json::Value = serde_json::from_str(&compile_rattle("bad")).unwrap();
        assert_eq!(error["ok"], false);
        assert!(error.get("audit").is_none());
    }
}
