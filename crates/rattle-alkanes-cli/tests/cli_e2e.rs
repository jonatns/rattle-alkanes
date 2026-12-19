use std::io::Write;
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
        ("token", "aspane_token.wasm"),
        ("amm", "constant_product_amm.wasm"),
    ] {
        let dir = root.path().join(tmpl);
        let st = Command::new(ra_bin())
            .args(["new", dir.to_str().unwrap(), "--template", tmpl])
            .status()
            .unwrap();
        assert!(st.success(), "ra new failed for {tmpl}");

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
    assert_eq!(lines.len(), 5);
    assert_eq!(
        lines[0]["result"]["serverInfo"]["name"],
        "rattle-alkanes-cli"
    );
    assert_eq!(lines[1]["result"]["tools"].as_array().unwrap().len(), 5);
    assert_eq!(
        lines[2]["result"]["structuredContent"]["templates"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(lines[3]["result"]["structuredContent"]["ok"], true);
    assert_eq!(
        lines[4]["result"]["structuredContent"]["results"][0]["return_data_hex"],
        "05000000000000000000000000000000"
    );
}
