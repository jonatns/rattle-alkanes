"""Place the two compiled Rattle functions and ABI into the Alkanes adapter."""
import json, re, sys
from pathlib import Path

source = Path(sys.argv[1]).read_text()
parts = []
for name, arity in [('quote',3),('swap',4)]:
    sig = '  (func $main::' + name + ' '
    assert source.count(sig) == 1
    a = source.index(sig)
    end = source.index('\n  (',a)
    fn = re.sub(r' \(type \d+\)', '', source[a:end], count=1)
    assert ('(param' + ' i64'*arity + ') (result i64)') in fn
    calls = re.findall(r'\bcall (\S+)', fn)
    assert calls == (['$main::quote'] if name == 'swap' else [])
    assert not re.search(r'memory\.|global\.|\.store|\.load|call_indirect',fn)
    parts.append(fn.replace('$main::', '$'))

methods = [
    (0,'initialize',[],'void'), (1,'swap',['minimum_output'],'void'),
    (2,'state',[],'Vec<u8>'), (3,'quote',['direction','amount_in'],'u128')
]
abi = dict(contract='ConstantProduct', methods=[
    dict(name=name,opcode=op,params=[dict(type='u128',name=p) for p in params],returns=returns)
    for op,name,params,returns in methods
])
raw = json.dumps(abi,separators=(',',':')).encode()
assert len(raw)<1024
data = len(raw).to_bytes(4,'little') + raw
parts.append('  (data (i32.const 1020) "' + ''.join('\\%02x'%v for v in data) + '")')
adapter=Path('contract/adapter.wat').read_text()
assert adapter.count('  ;; GENERATED') == 1
Path('dist/amm.wat').write_text(adapter.replace('  ;; GENERATED','\n'.join(parts)))
Path('dist/abi.json').write_text(json.dumps(abi,indent=2)+'\n')
