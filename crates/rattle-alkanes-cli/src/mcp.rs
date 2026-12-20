//! Built-in pure-Rust stdio MCP server (`ra mcp`).
//!
//! Speaks JSON-RPC 2.0 over stdin/stdout (supporting both newline-delimited
//! JSON and LSP-style `Content-Length:` framing) with zero Node dependency.

use std::io::{self, BufRead, BufReader, Write};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use rattle_alkanes_compiler::{all_templates, compile};
use rattle_alkanes_vm::{AlkaneId, AlkaneTransfer, AlkaneVm, CallRequest};

use crate::run_z3_on_smt;

const PROTOCOL_VERSION: &str = "2025-03-26";

pub fn serve_stdio() -> Result<(), String> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = stdout.lock();

    while let Some((msg, use_headers)) = read_message(&mut reader)? {
        if let Some(reply) = handle_request(msg) {
            write_message(&mut writer, &reply, use_headers)?;
        }
    }
    Ok(())
}

fn read_message<R: BufRead>(reader: &mut R) -> Result<Option<(Value, bool)>, String> {
    let mut first = String::new();
    loop {
        first.clear();
        let n = reader.read_line(&mut first).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = first.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
            let len: usize = rest
                .trim()
                .parse()
                .map_err(|_| "invalid Content-Length header".to_string())?;
            // Consume remaining headers until empty line.
            let mut hdr = String::new();
            loop {
                hdr.clear();
                let hn = reader.read_line(&mut hdr).map_err(|e| e.to_string())?;
                if hn == 0 || hdr.trim().is_empty() {
                    break;
                }
            }
            let mut buf = vec![0u8; len];
            reader.read_exact(&mut buf).map_err(|e| e.to_string())?;
            let val: Value = serde_json::from_slice(&buf).map_err(|e| e.to_string())?;
            return Ok(Some((val, true)));
        }
        let val: Value = serde_json::from_str(trimmed).map_err(|e| e.to_string())?;
        return Ok(Some((val, false)));
    }
}

fn write_message<W: Write>(writer: &mut W, value: &Value, use_headers: bool) -> Result<(), String> {
    let body = serde_json::to_string(value).map_err(|e| e.to_string())?;
    if use_headers {
        write!(writer, "Content-Length: {}\r\n\r\n{}", body.len(), body)
            .map_err(|e| e.to_string())?;
    } else {
        writeln!(writer, "{body}").map_err(|e| e.to_string())?;
    }
    writer.flush().map_err(|e| e.to_string())
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "list_templates",
            "description": "List built-in Rattle Alkanes contract templates (counter, token, amm) with full .rt source.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "compile_rattle",
            "description": "Compile a Rattle Alkanes (.rt) contract directly to validated Alkanes WASM, ABI JSON, TypeScript client, and Z3 SMT-LIB2 proofs.",
            "inputSchema": {
                "type": "object",
                "properties": { "source": { "type": "string" } },
                "required": ["source"],
                "additionalProperties": false
            }
        },
        {
            "name": "prove_rattle",
            "description": "Compile a Rattle Alkanes (.rt) contract and run local Z3 on its auto-synthesized QF_NIA proof obligations.",
            "inputSchema": {
                "type": "object",
                "properties": { "source": { "type": "string" } },
                "required": ["source"],
                "additionalProperties": false
            }
        },
        {
            "name": "audit_rattle",
            "description": "Check deterministic compilation, WASM policy, Z3 proofs and embedded VM behavior, and list external mainnet gates.",
            "inputSchema": {
                "type": "object",
                "properties": { "source": { "type": "string" } },
                "required": ["source"],
                "additionalProperties": false
            }
        },
        {
            "name": "simulate_alkane",
            "description": "Execute a sequence of Alkanes calls in the embedded pure-Rust wasmi VM against either .rt source or base64 WASM.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": { "type": "string" },
                    "wasm_base64": { "type": "string" },
                    "calls": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "inputs": { "type": "array", "items": { "type": "string" } },
                                "height": { "type": "string", "description": "Unsigned u64 block height in decimal, default 880000" },
                                "incoming_alkanes": {
                                    "type": "array",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "block": { "type": "string" },
                                            "tx": { "type": "string" },
                                            "value": { "type": "string" }
                                        },
                                        "required": ["block", "tx", "value"]
                                    }
                                }
                            },
                            "required": ["inputs"]
                        }
                    }
                },
                "required": ["calls"],
                "additionalProperties": false
            }
        },
        {
            "name": "verify_bytecode",
            "description": "Deterministically compile .rt source and compare resulting WASM byte-for-byte against candidate hex or base64 bytecode.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": { "type": "string" },
                    "bytecode": { "type": "string" }
                },
                "required": ["source", "bytecode"],
                "additionalProperties": false
            }
        }
    ])
}

fn handle_request(req: Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or(Value::Null);

    // Notifications (no id) get no reply.
    if id.is_none() && method.starts_with("notifications/") {
        return None;
    }

    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": { "tools": {} },
            "serverInfo": {
                "name": "rattle-alkanes-cli",
                "version": env!("CARGO_PKG_VERSION")
            }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match dispatch_tool(name, &args) {
                Ok(payload) => Ok(json!({
                    "content": [{ "type": "text", "text": serde_json::to_string_pretty(&payload).unwrap_or_default() }],
                    "structuredContent": payload
                })),
                Err(msg) => Ok(json!({
                    "isError": true,
                    "content": [{ "type": "text", "text": msg }]
                })),
            }
        }
        other => Err((-32601, format!("method not found: {other}"))),
    };

    let id_val = id.unwrap_or(Value::Null);
    Some(match result {
        Ok(res) => json!({ "jsonrpc": "2.0", "id": id_val, "result": res }),
        Err((code, message)) => json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "error": { "code": code, "message": message }
        }),
    })
}

fn dispatch_tool(name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "list_templates" => Ok(json!({ "templates": all_templates() })),
        "compile_rattle" => {
            let source = args
                .get("source")
                .and_then(|v| v.as_str())
                .ok_or("missing required string `source`")?;
            let out = compile(source).map_err(|e| e.to_string())?;
            Ok(json!({
                "ok": true,
                "contract_name": out.contract_name,
                "total": out.total,
                "wasm_size": out.wasm.len(),
                "sha256": out.sha256,
                "wasm_base64": BASE64.encode(&out.wasm),
                "abi": out.abi,
                "audit": out.audit,
                "obligations": out.obligations,
                "smt2": out.smt2,
                "client_ts": out.client_ts
            }))
        }
        "prove_rattle" => {
            let source = args
                .get("source")
                .and_then(|v| v.as_str())
                .ok_or("missing required string `source`")?;
            let out = compile(source).map_err(|e| e.to_string())?;
            let report = run_z3_on_smt(&out.smt2, &out.obligations)?;
            Ok(serde_json::to_value(report).map_err(|e| e.to_string())?)
        }
        "audit_rattle" => {
            let source = args
                .get("source")
                .and_then(Value::as_str)
                .ok_or("missing required string `source`")?;
            let report = crate::readiness::audit_source(source)?;
            serde_json::to_value(report).map_err(|e| e.to_string())
        }
        "simulate_alkane" => {
            let wasm = if let Some(src) = args.get("source").and_then(|v| v.as_str()) {
                compile(src).map_err(|e| e.to_string())?.wasm
            } else if let Some(b64) = args.get("wasm_base64").and_then(|v| v.as_str()) {
                BASE64
                    .decode(b64.trim())
                    .map_err(|e| format!("invalid wasm_base64: {e}"))?
            } else {
                return Err("provide either `source` or `wasm_base64`".to_string());
            };
            let calls = args
                .get("calls")
                .and_then(|v| v.as_array())
                .ok_or("missing required array `calls`")?;
            let mut vm = AlkaneVm::new(&wasm)?;
            let mut results = Vec::with_capacity(calls.len());
            for call in calls {
                let inputs: Vec<u128> = call
                    .get("inputs")
                    .and_then(|v| v.as_array())
                    .ok_or("call missing `inputs` array")?
                    .iter()
                    .map(|v| {
                        v.as_str()
                            .ok_or_else(|| "input word must be decimal string".to_string())
                            .and_then(|s| s.parse::<u128>().map_err(|e| e.to_string()))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let mut incoming = Vec::new();
                if let Some(arr) = call.get("incoming_alkanes").and_then(|v| v.as_array()) {
                    for item in arr {
                        let block: u128 = item
                            .get("block")
                            .and_then(|v| v.as_str())
                            .ok_or("incoming transfer missing `block`")?
                            .parse()
                            .map_err(|e: std::num::ParseIntError| e.to_string())?;
                        let tx: u128 = item
                            .get("tx")
                            .and_then(|v| v.as_str())
                            .ok_or("incoming transfer missing `tx`")?
                            .parse()
                            .map_err(|e: std::num::ParseIntError| e.to_string())?;
                        let value: u128 = item
                            .get("value")
                            .and_then(|v| v.as_str())
                            .ok_or("incoming transfer missing `value`")?
                            .parse()
                            .map_err(|e: std::num::ParseIntError| e.to_string())?;
                        incoming.push(AlkaneTransfer {
                            id: AlkaneId { block, tx },
                            value,
                        });
                    }
                }
                let height = match call.get("height") {
                    Some(value) => value
                        .as_str()
                        .ok_or("height must be a decimal string")?
                        .parse::<u64>()
                        .map_err(|e| format!("invalid height: {e}"))?,
                    None => CallRequest::default().height,
                };
                let res = vm.execute(CallRequest {
                    inputs,
                    incoming_alkanes: incoming,
                    height,
                })?;
                results.push(res);
            }
            Ok(json!({ "ok": true, "results": results }))
        }
        "verify_bytecode" => {
            let source = args
                .get("source")
                .and_then(|v| v.as_str())
                .ok_or("missing required string `source`")?;
            let candidate_raw = args
                .get("bytecode")
                .and_then(|v| v.as_str())
                .ok_or("missing required string `bytecode`")?;
            let out = compile(source).map_err(|e| e.to_string())?;
            let candidate = crate::decode_hex_or_base64(candidate_raw)?;
            let mut h = Sha256::new();
            h.update(&candidate);
            let cand_sha = hex::encode(h.finalize());
            Ok(json!({
                "match": candidate == out.wasm,
                "expected_sha256": out.sha256,
                "candidate_sha256": cand_sha,
                "expected_size": out.wasm.len(),
                "candidate_size": candidate.len()
            }))
        }
        other => Err(format!("unknown tool `{other}`")),
    }
}
