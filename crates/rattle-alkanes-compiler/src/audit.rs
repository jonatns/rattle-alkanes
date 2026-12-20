//! Structural checks on the final binary. These do not prove contract semantics
//! or bounds for arbitrary runtime memory accesses.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use wasmparser::{
    DataKind, ExternalKind, FuncType, Operator, Parser, Payload, TypeRef, ValType::I32, Validator,
    WasmFeatures,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityAudit {
    pub passed: bool,
    pub checks: Vec<AuditCheck>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditCheck {
    pub name: String,
    pub passed: bool,
    pub detail: String,
}

impl SecurityAudit {
    fn check(&mut self, name: &str, passed: bool, detail: impl Into<String>) {
        self.passed &= passed;
        self.checks.push(AuditCheck {
            name: name.into(),
            passed,
            detail: detail.into(),
        });
    }
}

fn host_signature(name: &str, ty: &FuncType) -> bool {
    let (params, results): (&[_], &[_]) = match name {
        "__request_context" => (&[], &[I32]),
        "__load_context" | "__request_storage" => (&[I32], &[I32]),
        "__load_storage" => (&[I32, I32], &[I32]),
        "__height" => (&[I32], &[]),
        "abort" => (&[I32; 4], &[]),
        _ => return false,
    };
    ty.params() == params && ty.results() == results
}

/// Inspect a standalone Alkanes module, including binaries supplied independently
/// of this compiler. A malformed module fails before any indices are dereferenced.
pub fn audit_wasm(bytes: &[u8]) -> SecurityAudit {
    let mut audit = SecurityAudit {
        passed: true,
        checks: Vec::new(),
    };
    if !Parser::is_core_wasm(bytes) {
        audit.check("validation", false, "expected a core WebAssembly module");
    } else if let Err(error) = scan(bytes, &mut audit) {
        audit.check("validation", false, error.to_string());
    }
    audit
}

fn scan(bytes: &[u8], audit: &mut SecurityAudit) -> wasmparser::Result<()> {
    // Disabling floats covers scalar, conversion, SIMD and initializer operators.
    // If that fails, distinguish a valid floating-point module from malformed WASM.
    let restricted = WasmFeatures::default() - WasmFeatures::FLOATS;
    let (validated, no_floats) = match Validator::new_with_features(restricted).validate_all(bytes)
    {
        Ok(types) => (types, true),
        Err(_) => (Validator::new().validate_all(bytes)?, false),
    };
    let types = validated.as_ref();
    audit.check("validation", true, "wasmparser validated the core module");

    let mut imports = BTreeSet::new();
    let mut imported_functions = 0;
    let mut imports_ok = true;
    let mut exports = BTreeSet::new();
    let mut entry_points = BTreeSet::new();
    let mut exports_ok = true;
    let mut grows = 0;
    let mut indirect = 0;
    let mut start = false;
    let mut memory_ok = types.memory_count() == 1;
    let mut pages = 0;
    let mut segments = Vec::new();
    for payload in Parser::new(0).parse_all(bytes) {
        match payload? {
            Payload::ImportSection(section) => {
                for import in section {
                    let import = import?;
                    if let TypeRef::Func(_) = import.ty {
                        let ty = types[types.core_function_at(imported_functions)].unwrap_func();
                        imported_functions += 1;
                        imports_ok &= import.module == "env"
                            && imports.insert(import.name)
                            && host_signature(import.name, ty);
                    } else {
                        imports_ok = false;
                        memory_ok &= !matches!(import.ty, TypeRef::Memory(_));
                    }
                }
            }
            Payload::ExportSection(section) => {
                for export in section {
                    let export = export?;
                    exports.insert(export.name);
                    exports_ok &= match (export.name, export.kind) {
                        ("memory", ExternalKind::Memory) => export.index == 0,
                        ("__meta" | "__execute", ExternalKind::Func) => {
                            let ty = types[types.core_function_at(export.index)].unwrap_func();
                            export.index >= imported_functions
                                && entry_points.insert(export.index)
                                && ty.params().is_empty()
                                && ty.results() == [I32]
                        }
                        _ => false,
                    };
                }
            }
            Payload::MemorySection(section) => {
                for memory in section {
                    let memory = memory?;
                    pages = memory.initial;
                    // Allow host-side growth to >= 512 pages (required by alkanes-rs ea38c87)
                    // while keeping initial allocation small and forbidding guest memory.grow.
                    memory_ok &= pages > 0
                        && pages <= 16
                        && memory.maximum.is_none_or(|max| max >= 512)
                        && !memory.memory64
                        && !memory.shared
                        && memory.page_size_log2.is_none();
                }
            }
            Payload::DataSection(section) => {
                for data in section {
                    let data = data?;
                    // Only statically located segments can be checked for overlap.
                    let DataKind::Active {
                        memory_index: 0,
                        offset_expr,
                    } = data.kind
                    else {
                        memory_ok = false;
                        continue;
                    };
                    let mut reader = offset_expr.get_operators_reader();
                    let Operator::I32Const { value } = reader.read()? else {
                        memory_ok = false;
                        continue;
                    };
                    memory_ok &= matches!(reader.read()?, Operator::End);
                    let offset = u64::from(value as u32);
                    let end = offset + data.data.len() as u64;
                    memory_ok &= end <= pages.saturating_mul(65_536);
                    if offset < end {
                        segments.push((offset, end));
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                for operator in body.get_operators_reader()? {
                    match operator? {
                        Operator::MemoryGrow { .. } => grows += 1,
                        Operator::CallIndirect { .. }
                        | Operator::ReturnCallIndirect { .. }
                        | Operator::CallRef { .. }
                        | Operator::ReturnCallRef { .. } => indirect += 1,
                        _ => {}
                    }
                }
            }
            Payload::StartSection { .. } => start = true,
            _ => {}
        }
    }
    segments.sort_unstable();
    memory_ok &= segments.windows(2).all(|pair| pair[0].1 <= pair[1].0);
    let mutable = (0..types.global_count())
        .filter(|&i| types.global_at(i).mutable)
        .count();
    audit.check(
        "imports",
        imports_ok,
        format!("Alkanes env functions and signatures only, found {imports:?}"),
    );
    audit.check(
        "exports",
        exports_ok && exports.len() == 3,
        format!("expected memory, __meta and __execute, found {exports:?}"),
    );
    audit.check(
        "no_floats",
        no_floats,
        "floating-point types and operations forbidden",
    );
    audit.check(
        "no_memory_grow",
        grows == 0,
        format!("{grows} memory.grow operations"),
    );
    audit.check(
        "no_indirect_calls",
        indirect == 0,
        format!("{indirect} indirect calls"),
    );
    audit.check(
        "no_tables",
        types.table_count() == 0,
        format!("{} tables", types.table_count()),
    );
    audit.check("no_start", !start, "start section forbidden");
    audit.check(
        "no_mutable_globals",
        mutable == 0,
        format!("{mutable} mutable globals"),
    );
    audit.check(
        "memory_layout",
        memory_ok,
        format!(
            "one host-growable memory (>=512 max) with disjoint in-bounds data, {pages} initial page(s) and {} segments",
            segments.len()
        ),
    );
    Ok(())
}
