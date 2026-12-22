"""Validate the optimized price routine with a deliberately tiny WASM translator.

This is a translation check for the pure arithmetic routine. It does not
verify the dispatcher, data layout, storage, host or tool implementations.
"""
import hashlib
import os
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT.parent / 'node_modules' / '.bin'
Z3 = os.environ.get('Z3', 'z3')
raw = (ROOT / 'dist/amm.wasm').read_bytes()


def disassemble(blob):
    command = [str(BIN / 'wasm2wat'), '--no-debug-names', '-']
    return subprocess.run(command, input=blob, capture_output=True, check=True).stdout.decode()


def translate(wat):
    # WABT flat syntax. Fail closed for any non-arithmetic instructions.
    pattern = (r'^  \(func \(;(\d+);\) \(type \d+\) '
               r'\(param i64 i64 i64\) \(result i64\)\n([^()]+)\)$')
    routines = re.findall(pattern, wat, re.MULTILINE)
    if len(routines) != 1:
        raise ValueError('Expected a single three-i64 quote function')
    index, body = routines[0]
    exports = re.findall(r'\(export "__execute" \(func (\d+)\)\)', wat)
    if len(exports) != 1:
        raise ValueError('Expected one entry point')
    execute = wat.split('  (func (;' + exports[0] + ';) ', 1)[1].split('\n  (', 1)[0]
    if len(re.findall(r'^ +call ' + index + r'$', execute, re.MULTILINE)) != 2:
        raise ValueError('Expected both call sites in __execute')
    local = ['x', 'y', 'dx']
    stack, obligations = [], []
    # These are mathematical integers. Show simultaneously that every
    # intermediate stays in the machine range, so no modular wrap is possible.
    for line in body.strip().splitlines():
        words = line.strip().split()
        op = words[0]
        if op == 'local.get':
            stack.append(local[int(words[1])])
        elif op == 'local.tee':
            local[int(words[1])] = stack[-1]
        elif op == 'i64.const':
            stack.append(str(int(words[1]) % (1 << 64)))
        elif op in ('i64.mul', 'i64.add', 'i64.div_u'):
            rhs, lhs = stack.pop(), stack.pop()
            if op == 'i64.div_u':
                obligations.append(f'(> {rhs} 0)')
            smt = {'i64.mul': '*', 'i64.add': '+', 'i64.div_u': 'div'}[op]
            term = f'({smt} {lhs} {rhs})'
            obligations.append(f'(and (<= 0 {term}) (< {term} 18446744073709551616))')
            stack.append(term)
        else:
            raise ValueError('Unsupported instruction: ' + line)
    if len(stack) != 1:
        raise ValueError('Unexpected result stack')
    return index, stack[0], obligations


def verify(wat, negative=False):
    index, output, bounds = translate(wat)
    case = '(assert (and (= x 1000000) (= y 2000000) (= dx 10000)))' if negative else ''
    query = f"""(set-logic QF_NIA)
(set-option :timeout 30000)
(declare-const x Int)
(declare-const y Int)
(declare-const dx Int)
(assert (and (> x 0) (> y 0) (> dx 0) (<= (+ x dx) 100000000) (<= y 100000000)))
{case}
(define-fun actual () Int {output})
(define-fun expected () Int (div (* 997 dx y) (+ (* 1000 x) (* 997 dx))))
(assert (not (and {' '.join(bounds)} (= actual expected))))
(check-sat)
"""
    if negative:
        query += '(get-value (x y dx actual expected))\n'
    result = subprocess.run([Z3,'-in','-smt2'],input=query,text=True,check=True,
                            capture_output=True,timeout=40).stdout.strip()
    if result.splitlines()[0] != ('sat' if negative else 'unsat'):
        raise ValueError('Unexpected Z3 verdict: ' + result)
    if negative:
        print('PASS  Changing the compiled factor from 997 to 998 violates the specification.')
        print(result)
    else:
        print('Optimized WASM function', index, 'evaluates', output)
        print('PASS  Checked all intermediate u64 ranges, nonzero division and exact quote equivalence.')
        print('Z3 counterexample query:', result)


print('Contract SHA-256', hashlib.sha256(raw).hexdigest())
text = disassemble(raw)
verify(text)
if text.count('i64.const 997') != 1:
    raise ValueError('Expected one occurrence of fee factor')
wrong = text.replace('i64.const 997','i64.const 998')
mutant = subprocess.run([str(BIN/'wat2wasm'),'-','-o','-'],input=wrong.encode(),
                        capture_output=True,check=True).stdout
verify(disassemble(mutant), negative=True)
