// Keep quoted WAT bytes opaque. Comments can nest and may contain parentheses.
export function parse(source) {
  const root = [], stack = [root];
  let i = 0;
  while (i < source.length) {
    const start = i, ch = source[i++];
    if (/\s/.test(ch)) continue;
    if (source.startsWith(';;', start)) {
      while (i < source.length && source[i] !== '\n') i++;
    } else if (source.startsWith('(;', start)) {
      i++;
      let depth = 1;
      while (depth) {
        if (i >= source.length) throw Error('Unclosed WAT comment');
        if (source.startsWith('(;', i)) { depth++; i += 2; }
        else if (source.startsWith(';)', i)) { depth--; i += 2; }
        else i++;
      }
    } else if (ch === '(') {
      const node = [];
      stack.at(-1).push(node);
      stack.push(node);
    } else if (ch === ')') {
      if (stack.length === 1) throw Error('Unexpected )');
      stack.pop();
    } else {
      if (ch === '"') {
        while (i < source.length && source[i] !== '"') i += source[i] === '\\' ? 2 : 1;
        if (source[i++] !== '"') throw Error('Unclosed WAT string');
      } else {
        while (i < source.length && !/[\s()";]/.test(source[i])) i++;
      }
      stack.at(-1).push(source.slice(start, i));
    }
  }
  if (stack.length !== 1 || root.length !== 1 || !Array.isArray(root[0])) {
    throw Error('Expected one balanced S-expression');
  }
  return root[0];
}

export const print = node => Array.isArray(node) ? '(' + node.map(print).join(' ') + ')' : node;
export const fields = (node, tag) => node.filter(item => Array.isArray(item) && item[0] === tag);
export function types(fn, tag) {
  const header = [];
  let i = typeof fn[1] === 'string' && fn[1].startsWith('$') ? 2 : 1;
  while (Array.isArray(fn[i]) && ['type', 'export', 'param', 'result', 'local'].includes(fn[i][0])) {
    header.push(fn[i++]);
  }
  return fields(header, tag).flatMap(x => x.slice(1).filter(t => !t.startsWith('$')));
}
