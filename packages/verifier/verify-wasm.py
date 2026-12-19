"""Check optimized straight-line u64 kernels using the Z3 CLI, no Python packages.

Input is the structured function table from verify.mjs. All arithmetic uses
mathematical integers with explicit no-wrap and nonzero-divisor obligations.
This deliberately does not model control flow, dispatch or host memory.
"""
import json
import os
import subprocess
import sys

LIMIT = 1 << 64
BINARY = {'add': '+', 'sub': '-', 'mul': '*', 'div_u': 'div', 'rem_u': 'mod'}
COMPARE = {'eq': '=', 'ne': 'distinct', 'lt_u': '<', 'le_u': '<=', 'gt_u': '>', 'ge_u': '>='}


def expression(node, names):
    """Allow only terms over the declared arguments, never solver commands."""
    if isinstance(node, list) and node and node[0] in (
            '+', '-', '*', 'div', 'mod', '=', 'distinct', '<', '<=', '>', '>=',
            'and', 'or', 'not', 'ite', '=>'):
        return '(' + node[0] + ' ' + ' '.join(expression(x, names) for x in node[1:]) + ')'
    if isinstance(node, str) and (node in names or node.isdecimal() or node in ('true', 'false')):
        return node
    raise ValueError(f'Invalid SMT term: {node}')


def translate(index, inputs, kernels, bounds, path=()):
    if index in path or index not in kernels:
        raise ValueError('Recursive or non-kernel call')
    fn = kernels[index]
    local = list(inputs) + ['0'] * fn['locals']
    stack = []
    code = iter(fn['code'])
    for op in code:
        if op == 'local.get':
            stack.append(local[int(next(code))])
        elif op in ('local.tee', 'local.set'):
            local[int(next(code))] = stack[-1] if op == 'local.tee' else stack.pop()
        elif op == 'i64.const':
            stack.append(str(int(next(code)) % LIMIT))
        elif op == 'call':
            target = int(next(code))
            count = len(kernels[target]['params'])
            args = [stack.pop() for _ in range(count)][::-1]
            stack.append(translate(target, args, kernels, bounds, path + (index,)))
        elif op == 'select':
            test, no, yes = stack.pop(), stack.pop(), stack.pop()
            stack.append(f'(ite {test} {yes} {no})')
        elif op == 'i64.eqz':
            stack.append(f'(= {stack.pop()} 0)')
        elif op.startswith('i64.') and op[4:] in BINARY:
            rhs, lhs = stack.pop(), stack.pop()
            symbol = BINARY[op[4:]]
            if symbol in ('div', 'mod'):
                bounds.append(f'(> {rhs} 0)')
            term = f'({symbol} {lhs} {rhs})'
            bounds.append(f'(and (<= 0 {term}) (< {term} {LIMIT}))')
            stack.append(term)
        elif op.startswith('i64.') and op[4:] in COMPARE:
            rhs, lhs = stack.pop(), stack.pop()
            stack.append(f'({COMPARE[op[4:]]} {lhs} {rhs})')
        else:
            raise ValueError('Unsupported optimized instruction: ' + str(op))
    if len(stack) != 1:
        raise ValueError('Unexpected result stack')
    return stack[0]


def prove(index, fn, kernels):
    params = fn['params']
    bounds = []
    term = translate(index, params, kernels, bounds)
    expected = expression(fn['ensures'], params)
    domain = expression(fn['requires'], params)
    lines = ['(set-logic QF_NIA)', '(set-option :timeout 30000)']
    for name in params:
        lines += [f'(declare-const {name} Int)', f'(assert (and (<= 0 {name}) (< {name} {LIMIT})))']
    lines += [f'(assert {domain})', '(check-sat)']
    bounds.append(f'(= {term} {expected})')
    lines += ['(assert (not (and ' + ' '.join(bounds) + ')))', '(check-sat)']
    result = subprocess.run([os.environ.get('Z3', 'z3'), '-in', '-smt2'],
                            input='\n'.join(lines), capture_output=True, text=True, timeout=65)
    if result.returncode or result.stdout.split() != ['sat', 'unsat']:
        raise ValueError(f"{fn['name']}: expected satisfiable domain and unsat counterexample, "
                         f"got {result.stdout.strip()} {result.stderr.strip()}")
    return {'kernel': fn['name'], 'index': index, 'counterexample': 'unsat'}


if __name__ == '__main__':
    try:
        functions = {fn['index']: fn for fn in json.load(sys.stdin)}
        if not functions:
            raise ValueError('Missing kernel specification')
        print(json.dumps([prove(i, f, functions) for i, f in functions.items()]))
    except (ValueError, KeyError, TypeError, StopIteration, IndexError, subprocess.TimeoutExpired) as err:
        sys.exit('Symbolic verification failed: ' + str(err))
