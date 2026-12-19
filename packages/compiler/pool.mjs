// Each pool record consists of a full 32-byte Alkane ID and a u128 reserve.
// Validate both the initial deposits and persisted records before using them.
export const poolHelpers = `
  (func $same (param $a i32) (param $b i32) (result i32)
    (i32.and
      (i32.and (i64.eq (i64.load (local.get $a)) (i64.load (local.get $b)))
               (i64.eq (i64.load offset=8 (local.get $a)) (i64.load offset=8 (local.get $b))))
      (i32.and (i64.eq (i64.load offset=16 (local.get $a)) (i64.load offset=16 (local.get $b)))
               (i64.eq (i64.load offset=24 (local.get $a)) (i64.load offset=24 (local.get $b))))))
  (func $asset (param $p i32) (param $self i32) (result i32)
    (local $b i32)
    (if (call $same (local.get $p) (local.get $self)) (then (return (i32.const 0))))
    (local.set $b (call $small (local.get $p)))
    (i32.or (i32.eq (local.get $b) (i32.const 2))
      (i32.or (i32.eq (local.get $b) (i32.const 4))
              (i32.eq (local.get $b) (i32.const 32)))))
  (func $amount (param $p i32) (param $max i64) (result i64)
    (local $n i64)
    (local.set $n (i64.load (local.get $p)))
    (select (local.get $n) (i64.const 0)
      (i32.and (i64.eqz (i64.load offset=8 (local.get $p))) (i64.le_u (local.get $n) (local.get $max)))))`;

export function poolBody({method, slot, ctx, guard, finish, transfer}) {
  const { dispatch, kernel } = method, { ptr, max } = slot;
  const a = '(i32.const ' + ptr + ')', b = '(i32.const ' + (ptr + 48) + ')';
  const input = '(i32.const ' + (ctx + 96) + ')';
  const amount = p => `(call $amount (i32.const ${p}) (i64.const ${max}))`;
  let body = dispatch === 'seed' ? `(memory.copy ${a} ${input} (i32.const 96))` : '';
  body += `
    ${guard(`(i32.or (call $same ${a} ${b})
       (i32.eqz (i32.and (call $asset ${a} (i32.const ${ctx})) (call $asset ${b} (i32.const ${ctx})))) )`, 'assets')}
    ${guard(`(i32.or (i64.eqz ${amount(ptr + 32)}) (i64.eqz ${amount(ptr + 80)}))`, 'amount')}`;
  if (dispatch === 'seed' || dispatch === 'state') return body + finish();
  const swap = dispatch === 'swap';
  body += swap ? `
    (local.set $dir (call $same ${input} ${b}))
    ${guard(`(i32.eqz (i32.or (local.get $dir) (call $same ${input} ${a})))`, 'assets')}
    (local.set $dx ${amount(ctx + 128)})
    (local.set $min ${amount(ctx + 160)})
    ${guard('(i64.eqz (local.get $min))', 'amount')}` : `
    (local.set $dir (call $small (i32.const ${ctx + 112})))
    ${guard('(i32.gt_u (local.get $dir) (i32.const 1))')}
    (local.set $dx ${amount(ctx + 128)})`;
  body += `
    (local.set $src (select ${b} ${a} (local.get $dir)))
    (local.set $dst (select ${a} ${b} (local.get $dir)))
    (local.set $x (i64.load offset=32 (local.get $src)))
    (local.set $y (i64.load offset=32 (local.get $dst)))
    ${guard(`(i32.or (i64.eqz (local.get $dx))
      (i64.gt_u (i64.add (local.get $x) (local.get $dx)) (i64.const ${max})))`, 'amount')}
    (local.set $out (call $kernel.${kernel} (local.get $x) (local.get $y) (local.get $dx) ${swap ? '(local.get $min)' : ''}))
    ${guard('(i64.ge_u (local.get $out) (local.get $y))', 'storage')}`;
  if (swap) body += `
    ${guard('(i64.lt_u (local.get $out) (local.get $min))', 'slippage')}
    (i64.store offset=32 (local.get $src) (i64.add (local.get $x) (local.get $dx)))
    (i64.store offset=32 (local.get $dst) (i64.sub (local.get $y) (local.get $out)))
    ${transfer('(local.get $dst)', '(local.get $out)')}`;
  return body + finish();
}
