import { execFileSync } from 'node:child_process';
import { existsSync } from 'node:fs';

// Only pass ordinary constraint commands to Z3. In particular, include and
// output/trace options can access local files. Consume echo labels ourselves
// so a caller cannot print a fake verdict.
const allowed = new Set([
  'set-logic', 'declare-const', 'declare-fun', 'declare-sort', 'declare-datatype',
  'declare-datatypes', 'define-fun', 'define-sort', 'assert', 'push', 'pop',
  'check-sat', 'check-sat-assuming', 'reset', 'reset-assertions', 'exit',
]);

function parse(source, builtin) {
  const commands = [], labels = [];
  let start, depth = 0, label;
  for (let i = 0; i < source.length; i++) {
    const c = source[i];
    if (c === ';') {
      while (i < source.length && !/[\r\n]/.test(source[i])) i++;
    } else if (c === '(') {
      if (!depth++) start = i;
    } else if (c === ')' && depth) {
      if (--depth) continue;
      const cmd = source.slice(start, i + 1);
      const name = /^\(\s*([a-z-]+)(?=[\s)])/u.exec(cmd)?.[1];
      if (name === 'echo') {
        const match = /^\(\s*echo\s+"([^"]*)"\s*\)$/.exec(cmd);
        if (!match) throw Error('Expected a simple echo label');
        label = match[1];
        continue;
      }
      if (name === 'set-option' && /^\(\s*set-option\s+:timeout\s+\d+\s*\)$/.test(cmd)) continue;
      if (!allowed.has(name) && !(builtin && name === 'get-value'))
        throw Error('Unsupported SMT2 command: ' + (name ?? 'invalid syntax'));
      if (name.startsWith('check-sat')) {
        labels.push(label || 'Query ' + (labels.length + 1));
        label = undefined;
      }
      commands.push(cmd);
    } else if (!depth && !/\s/.test(c)) throw Error('Expected SMT2 commands');
    else if (c === '"' || c === '|') {
      while (source[++i] !== c) {
        if (i >= source.length || source[i] === '\\') throw Error('Invalid SMT2 string or symbol');
      }
    }
  }
  if (depth || !labels.length || labels.length > 128) throw Error('Expected 1–128 complete SMT2 queries');
  return { commands, labels };
}

// Every solver entry point, local or hosted, must go through this filter.
export function prepareSmt(source, builtin) {
  if (typeof source !== 'string' || Buffer.byteLength(source) > 65536 || source.includes('\0'))
    throw Error('Expected an SMT2 string up to 64 KiB');
  const { commands, labels } = parse(source.replace(/\r\n?/g, '\n'), builtin);
  return { script: commands.join('\n'), labels };
}

export function readClaims(output, labels, builtin, allowControls = true) {
  const verdicts = output.match(/^(?:unsat|sat|unknown)$/gm) ?? [];
  if (verdicts.length !== labels.length || /^\(error/m.test(output)) throw Error('Incomplete Z3 response');
  return labels.map((claim, i) => {
    const verdict = verdicts[i];
    if (!builtin) return { claim, verdict };
    const expected = allowControls && /expect sat|^control:/i.test(claim) ? 'sat' : 'unsat';
    return { claim, verdict, expected, passed: verdict === expected };
  });
}

export function runZ3(source, builtin, allowControls = true) {
  const { script, labels } = prepareSmt(source, builtin);
  const z3 = process.env.Z3 || (existsSync('/opt/homebrew/bin/z3') ? '/opt/homebrew/bin/z3' : 'z3');
  let output;
  try {
    output = execFileSync(z3, ['-in', '-smt2', '-memory:256', '-t:3000'], {
      input: script, encoding: 'utf8', timeout: 5000, killSignal: 'SIGKILL',
      maxBuffer: 128 * 1024, stdio: 'pipe',
    });
  } catch (e) {
    if (e.code === 'ENOENT') throw Error('Install Z3 or set Z3 to its executable path');
    if (e.code === 'ETIMEDOUT') throw Error('Z3 exceeded the 5 second timeout');
    throw Error('Z3 failed: ' + String(e.stdout || e.stderr || e.message).slice(0, 500));
  }
  return readClaims(output, labels, builtin, allowControls);
}
