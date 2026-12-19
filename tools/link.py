"""Link the two pure functions from the pinned Rattle WASM backend into the Alkanes ABI."""
from pathlib import Path
import json, re, sys

source = Path(sys.argv[1]).read_text()
wat = Path("contract/adapter.wat").read_text()
parts = []
for symbol in ["main::next_supply", "core::num::unsigned::arithmetic::impl-u64::wrapping_add"]:
    start = source.index("  (func $" + symbol + " ")
    end = source.index("\n  (", start)
    body = source[start:end].replace("$main::next_supply", "$next_supply")
    # WABT emitted both a module-specific type index and an explicit signature.
    parts.append(re.sub(r" \(type \d+\)", "", body, count=1))

def data(address, blob, prefixed=False):
    if prefixed:
        address -= 4
        blob = len(blob).to_bytes(4,"little") + blob
    escaped = "".join("\\%02x" % x for x in blob)
    parts.append(f'  (data (i32.const {address}) "{escaped}")')

token = json.loads(Path("contract/token.json").read_text())
for field, addr, limit in [("name",144,32),("symbol",192,16)]:
    b = token[field].encode("ascii")
    if not 0 < len(b) <= limit or not token[field].isprintable() or not b.strip():
        raise ValueError(field)
    data(addr,b)
    for suffix, size in [("LEN",len(b)),("REPLY",20+len(b))]:
        wat = wat.replace("@"+field.upper()+"_"+suffix+"@",str(size))

methods = [(0, "initialize", "void"), (77, "mint_tokens", "void"),
           (99, "get_name", "String"), (100, "get_symbol", "String"),
           (101, "get_total_supply", "u128"), (102, "get_cap", "u128"),
           (103, "get_minted", "u128"), (104, "get_value_per_mint", "u128"),
           (105, "get_max_supply", "u128"), (1000, "get_data", "Vec<u8>")]
abi = dict(contract="RattleToken",methods=[
    dict(name=name,opcode=op,params=[],returns=result) for op,name,result in methods])
raw = json.dumps(abi,separators=(",",":")).encode()
assert len(raw) < 1020
data(1024, raw, True)
Path("dist/abi.json").write_text(json.dumps(abi,indent=2)+"\n")

for i,error in enumerate(["invalid input", "no deposits accepted", "already initialized",
                          "missing supply", "invalid supply", "cap reached", "unknown opcode"]):
    data(2048+128*i,bytes(20)+bytes.fromhex("08c379a0")+error.encode(),True)
Path("dist/token.wat").write_text(wat.replace("  ;; GENERATED","\n".join(parts)))
