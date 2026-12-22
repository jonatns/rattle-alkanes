"""Build the standalone local swap test with Python 3 and the pinned contract."""
from pathlib import Path
import base64,hashlib,html

here=Path(__file__).resolve().parent
root=here.parent
expected='82f9e67e6dcf962109bbeedc10aed884554c07012dbe2b2c50947c930f7d8511'
wasm=(root/'dist/amm.wasm').read_bytes()
if hashlib.sha256(wasm).hexdigest()!=expected:
    raise ValueError('WASM differs from the tested pool')
notices='\n'.join((root.parent/'notices'/f).read_text() for f in ['rattle.txt','rattle-wasm.txt','Apache-2.0.txt'])
page=(here/'template.html').read_text().replace('@@HASH@@',expected).replace('@@WASM@@',base64.b64encode(wasm).decode()).replace('@@SOURCE@@',html.escape((root/'contract/src/main.rt').read_text())).replace('@@NOTICES@@',html.escape(notices))
results='\n'.join((root/'records'/name).read_text() for name in ['proof.log','math.log','tests.log'])
(here/'amm-demo.html').write_text(page.replace('@@RESULTS@@',html.escape(results)))
