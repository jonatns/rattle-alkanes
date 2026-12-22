use rattle_alkanes_compiler::{all_templates, audit_wasm, compile};
use wasm_encoder::{
    CodeSection, ConstExpr, DataSection, EntityType, Function, FunctionSection, GlobalSection,
    GlobalType, ImportSection, Instruction as I, MemorySection, MemoryType, Module, RefType,
    StartSection, TableSection, TableType, TypeSection, ValType,
};
use wasmparser::{Parser, Payload};

fn imports(wasm: &[u8]) -> Vec<&str> {
    for section in Parser::new(0).parse_all(wasm) {
        if let Payload::ImportSection(reader) = section.unwrap() {
            return reader
                .into_iter()
                .map(|import| import.unwrap().name)
                .collect();
        }
    }
    Vec::new()
}

#[test]
fn canonical_contracts_import_height_only_for_deadlines() {
    let templates = all_templates();
    assert_eq!(
        templates.iter().map(|t| t.id).collect::<Vec<_>>(),
        ["counter", "token", "amm"]
    );
    let mut expected = vec![
        "__request_context",
        "__load_context",
        "__request_storage",
        "__load_storage",
        "abort",
    ];
    for template in templates {
        let out = compile(template.source).unwrap();
        assert!(out.audit.passed, "{:?}", out.audit.checks);
        assert_eq!(out.audit, audit_wasm(&out.wasm));
        let mut required = expected.clone();
        if template.id == "amm" {
            required.push("__height");
        }
        assert_eq!(imports(&out.wasm), required);
    }
    let out = compile(
        r#"alkane Time { #[opcode(0)] pub fn run(x: u64) {
        require!(x == 0 || block_height() <= x, "expired");
    } }"#,
    )
    .unwrap();
    expected.push("__height");
    assert_eq!(imports(&out.wasm), expected);
    assert!(out.audit.passed);
    let spec_only =
        compile("alkane Spec { #[opcode(0)] pub fn run() { prove! { block_height() >= 0 }; } }")
            .unwrap();
    assert_eq!(imports(&spec_only.wasm).len(), 5);
}

#[test]
fn height_is_reserved_and_handler_only() {
    for invalid in [
        "fn block_height() -> u64 { 11 }",
        "fn bad() -> u64 { block_height() }",
        "fn bad() -> bool { block_height(7) == 7 }",
    ] {
        let err = compile(&format!(
            "alkane Bad {{ {invalid} #[opcode(0)] pub fn run() {{}} }}"
        ))
        .unwrap_err();
        assert!(err.message.contains("block_height"), "{err}");
    }
}

fn memory(maximum: Option<u64>) -> MemorySection {
    let mut memories = MemorySection::new();
    memories.memory(MemoryType {
        minimum: 1,
        maximum,
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    memories
}

#[test]
fn rejects_invalid_and_valid_but_forbidden_modules() {
    let malformed = audit_wasm(b"\0asm\x01\0\0\0\x01");
    assert!(!malformed.passed && !malformed.checks[0].passed);
    let mut module = Module::new();
    let mut types = TypeSection::new();
    types.ty().function([], []);
    module.section(&types);
    // The name is allowed but its signature is wrong.
    module.section(ImportSection::new().import("env", "__height", EntityType::Function(0)));
    module.section(FunctionSection::new().function(0));
    module.section(TableSection::new().table(TableType {
        element_type: RefType::FUNCREF,
        table64: false,
        minimum: 1,
        maximum: None,
        shared: false,
    }));
    module.section(&memory(Some(1)));
    module.section(GlobalSection::new().global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(0),
    ));
    module.section(&StartSection { function_index: 1 });
    let mut function = Function::new([]);
    for op in [
        I::I32Const(1),
        I::MemoryGrow(0),
        I::Drop,
        I::I32Const(0),
        I::F32ReinterpretI32,
        I::Drop,
        I::I32Const(0),
        I::CallIndirect {
            type_index: 0,
            table_index: 0,
        },
        I::End,
    ] {
        function.instruction(&op);
    }
    module.section(CodeSection::new().function(&function));
    let audit = audit_wasm(&module.finish());
    assert!(!audit.passed);
    assert_eq!(audit.checks.len(), 10, "{audit:?}");
    for check in audit.checks {
        assert_eq!(check.passed, check.name == "validation", "{check:?}");
    }
}

#[test]
fn memory_allows_host_512_growth_and_has_disjoint_in_bounds_segments() {
    for (maximum, offset, expected) in [
        (None, 4, true),
        (Some(512), 4, true),
        (Some(1), 4, false),
        (Some(256), 4, false),
        (None, 3, false),
        (None, 65_535, false),
        (None, -1, false),
    ] {
        let mut module = Module::new();
        module.section(&memory(maximum));
        let mut data = DataSection::new();
        data.active(0, &ConstExpr::i32_const(offset), [1, 2]);
        data.active(0, &ConstExpr::i32_const(0), [0; 4]);
        module.section(&data);
        let audit = audit_wasm(&module.finish());
        let check = audit
            .checks
            .iter()
            .find(|c| c.name == "memory_layout")
            .unwrap();
        assert_eq!(check.passed, expected, "{check:?}");
    }
}

#[test]
fn rejects_wrong_host_or_extra_export_names_in_otherwise_clean_module() {
    let out = compile(all_templates()[0].source).unwrap();
    for (name, check) in [
        ("env", "imports"),
        ("__load_context", "imports"),
        ("__meta", "exports"),
    ] {
        let mut bytes = out.wasm.clone();
        let offset = bytes
            .windows(name.len())
            .position(|s| s == name.as_bytes())
            .unwrap();
        bytes[offset] = b'X';
        let audit = audit_wasm(&bytes);
        assert!(!audit.passed && audit.checks.iter().any(|c| c.name == check && !c.passed));
    }
}
