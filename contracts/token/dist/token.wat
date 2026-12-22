(module
  (import "env" "__request_context" (func $ctx_size (result i32)))
  (import "env" "__load_context" (func $ctx_load (param i32) (result i32)))
  (import "env" "__request_storage" (func $size (param i32) (result i32)))
  (import "env" "__load_storage" (func $load (param i32 i32) (result i32)))
  (import "env" "abort" (func $abort (param i32 i32 i32 i32)))
  (memory (export "memory") 1)
  ;; All Alkanes ArrayBuffer pointers point just past a u32 byte length.
  ;; 64 storage key, 96 value, 256 reply, 1024 ABI, 2048 errors, 4096 context.
  (data (i32.const 60) "\07\00\00\00/supply")
  (data (i32.const 92) "\10\00\00\00")
  (func $next_supply (param i64) (result i64)
    (local i32 i32 i64 i32 i64 i64 i64 i32 i64 i64 i64)
    block (result i64)  ;; label = @1
      local.get 0
      i64.const 2099900000000000
      i64.le_u
      local.set 4
      local.get 4
      if  ;; label = @2
        local.get 0
        i64.const 100000000000
        call $core::num::unsigned::arithmetic::impl-u64::wrapping_add
        local.set 3
      else
        local.get 0
        local.set 3
      end
      local.get 3
      br 0 (;@1;)
      unreachable
    end)
  (func $core::num::unsigned::arithmetic::impl-u64::wrapping_add (param i64 i64) (result i64)
    (local i32 i32 i64 i64 i64 i64 i32 i64 i64 i64)
    block (result i64)  ;; label = @1
      local.get 0
      local.get 1
      i64.add
      local.set 4
      local.get 4
      br 0 (;@1;)
      unreachable
    end)
  (data (i32.const 144) "\52\61\74\74\6c\65\20\32\31")
  (data (i32.const 192) "\52\54\32\31")
  (data (i32.const 1020) "\b6\02\00\00\7b\22\63\6f\6e\74\72\61\63\74\22\3a\22\52\61\74\74\6c\65\54\6f\6b\65\6e\22\2c\22\6d\65\74\68\6f\64\73\22\3a\5b\7b\22\6e\61\6d\65\22\3a\22\69\6e\69\74\69\61\6c\69\7a\65\22\2c\22\6f\70\63\6f\64\65\22\3a\30\2c\22\70\61\72\61\6d\73\22\3a\5b\5d\2c\22\72\65\74\75\72\6e\73\22\3a\22\76\6f\69\64\22\7d\2c\7b\22\6e\61\6d\65\22\3a\22\6d\69\6e\74\5f\74\6f\6b\65\6e\73\22\2c\22\6f\70\63\6f\64\65\22\3a\37\37\2c\22\70\61\72\61\6d\73\22\3a\5b\5d\2c\22\72\65\74\75\72\6e\73\22\3a\22\76\6f\69\64\22\7d\2c\7b\22\6e\61\6d\65\22\3a\22\67\65\74\5f\6e\61\6d\65\22\2c\22\6f\70\63\6f\64\65\22\3a\39\39\2c\22\70\61\72\61\6d\73\22\3a\5b\5d\2c\22\72\65\74\75\72\6e\73\22\3a\22\53\74\72\69\6e\67\22\7d\2c\7b\22\6e\61\6d\65\22\3a\22\67\65\74\5f\73\79\6d\62\6f\6c\22\2c\22\6f\70\63\6f\64\65\22\3a\31\30\30\2c\22\70\61\72\61\6d\73\22\3a\5b\5d\2c\22\72\65\74\75\72\6e\73\22\3a\22\53\74\72\69\6e\67\22\7d\2c\7b\22\6e\61\6d\65\22\3a\22\67\65\74\5f\74\6f\74\61\6c\5f\73\75\70\70\6c\79\22\2c\22\6f\70\63\6f\64\65\22\3a\31\30\31\2c\22\70\61\72\61\6d\73\22\3a\5b\5d\2c\22\72\65\74\75\72\6e\73\22\3a\22\75\31\32\38\22\7d\2c\7b\22\6e\61\6d\65\22\3a\22\67\65\74\5f\63\61\70\22\2c\22\6f\70\63\6f\64\65\22\3a\31\30\32\2c\22\70\61\72\61\6d\73\22\3a\5b\5d\2c\22\72\65\74\75\72\6e\73\22\3a\22\75\31\32\38\22\7d\2c\7b\22\6e\61\6d\65\22\3a\22\67\65\74\5f\6d\69\6e\74\65\64\22\2c\22\6f\70\63\6f\64\65\22\3a\31\30\33\2c\22\70\61\72\61\6d\73\22\3a\5b\5d\2c\22\72\65\74\75\72\6e\73\22\3a\22\75\31\32\38\22\7d\2c\7b\22\6e\61\6d\65\22\3a\22\67\65\74\5f\76\61\6c\75\65\5f\70\65\72\5f\6d\69\6e\74\22\2c\22\6f\70\63\6f\64\65\22\3a\31\30\34\2c\22\70\61\72\61\6d\73\22\3a\5b\5d\2c\22\72\65\74\75\72\6e\73\22\3a\22\75\31\32\38\22\7d\2c\7b\22\6e\61\6d\65\22\3a\22\67\65\74\5f\6d\61\78\5f\73\75\70\70\6c\79\22\2c\22\6f\70\63\6f\64\65\22\3a\31\30\35\2c\22\70\61\72\61\6d\73\22\3a\5b\5d\2c\22\72\65\74\75\72\6e\73\22\3a\22\75\31\32\38\22\7d\2c\7b\22\6e\61\6d\65\22\3a\22\67\65\74\5f\64\61\74\61\22\2c\22\6f\70\63\6f\64\65\22\3a\31\30\30\30\2c\22\70\61\72\61\6d\73\22\3a\5b\5d\2c\22\72\65\74\75\72\6e\73\22\3a\22\56\65\63\3c\75\38\3e\22\7d\5d\7d")
  (data (i32.const 2044) "\25\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\08\c3\79\a0\69\6e\76\61\6c\69\64\20\69\6e\70\75\74")
  (data (i32.const 2172) "\2c\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\08\c3\79\a0\6e\6f\20\64\65\70\6f\73\69\74\73\20\61\63\63\65\70\74\65\64")
  (data (i32.const 2300) "\2b\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\08\c3\79\a0\61\6c\72\65\61\64\79\20\69\6e\69\74\69\61\6c\69\7a\65\64")
  (data (i32.const 2428) "\26\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\08\c3\79\a0\6d\69\73\73\69\6e\67\20\73\75\70\70\6c\79")
  (data (i32.const 2556) "\26\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\08\c3\79\a0\69\6e\76\61\6c\69\64\20\73\75\70\70\6c\79")
  (data (i32.const 2684) "\23\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\08\c3\79\a0\63\61\70\20\72\65\61\63\68\65\64")
  (data (i32.const 2812) "\26\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\08\c3\79\a0\75\6e\6b\6e\6f\77\6e\20\6f\70\63\6f\64\65")
  (func (export "__meta") (result i32) i32.const 1024)
  (func $fail (param $ptr i32) (result i32)
    (call $abort (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0))
    local.get $ptr)
  (func $reply (param $len i32) (result i32)
    (i32.store (i32.const 252) (local.get $len))
    i32.const 256)
  (func $number (param $x i64) (result i32)
    (i64.store (i32.const 276) (local.get $x))
    (call $reply (i32.const 36)))
  ;; One write, consisting of count, length-prefixed key and length-prefixed u128.
  (func $write (param $p i32) (param $s i64)
    (i32.store (local.get $p) (i32.const 1))
    (memory.copy (i32.add (local.get $p) (i32.const 4)) (i32.const 60) (i32.const 11))
    (i32.store offset=15 (local.get $p) (i32.const 16))
    (i64.store offset=19 (local.get $p) (local.get $s)))
  (func (export "__execute") (result i32)
    (local $len i32) (local $op i32) (local $i i32)
    (local $s i64) (local $new i64)
    (memory.fill (i32.const 256) (i32.const 0) (i32.const 128))
    (local.set $len (call $ctx_size))
    (if (i32.or (i32.lt_u (local.get $len) (i32.const 112))
                (i32.gt_u (local.get $len) (i32.const 4096)))
        (then (return (call $fail (i32.const 2048)))))
    (i32.store (i32.const 4092) (local.get $len))
    (drop (call $ctx_load (i32.const 4096)))
    ;; Headers: myself, caller, vout, incoming count. No deposits accepted.
    (if (i64.ne (i64.or (i64.load (i32.const 4176)) (i64.load (i32.const 4184))) (i64.const 0))
        (then (return (call $fail (i32.const 2176)))))
    ;; Only a u32 opcode is used. A protostone can carry zero padding.
    (local.set $op (i32.load (i32.const 4192)))
    (local.set $i (i32.const 100))
    (loop $check
      (if (i32.load8_u offset=4096 (local.get $i))
          (then (return (call $fail (i32.const 2048)))))
      (br_if $check (i32.lt_u (local.tee $i (i32.add (local.get $i) (i32.const 1))) (local.get $len))))
    (local.set $len (call $size (i32.const 64)))
    (if (i32.eqz (local.get $op)) (then
      (if (local.get $len) (then (return (call $fail (i32.const 2304)))))
      (call $write (i32.const 272) (i64.const 0))
      (return (call $reply (i32.const 51)))))
    (if (i32.ne (local.get $len) (i32.const 16))
        (then (return (call $fail (i32.const 2432)))))
    (drop (call $load (i32.const 64) (i32.const 96)))
    (local.set $s (i64.load (i32.const 96)))
    ;; Check the full u128 and the Rattle precondition before narrowing.
    (if (i32.or (i64.ne (i64.load (i32.const 104)) (i64.const 0))
                (i64.gt_u (local.get $s) (i64.const 2100000000000000)))
        (then (return (call $fail (i32.const 2560)))))
    (if (i64.ne (i64.rem_u (local.get $s) (i64.const 100000000000)) (i64.const 0))
        (then (return (call $fail (i32.const 2560)))))
    (if (i32.eq (local.get $op) (i32.const 77)) (then
      (local.set $new (call $next_supply (local.get $s)))
      (if (i64.eq (local.get $new) (local.get $s))
          (then (return (call $fail (i32.const 2688)))))
      ;; Emit one transfer of the executing Alkane ID and the exact supply delta.
      (i32.store (i32.const 256) (i32.const 1))
      (memory.copy (i32.const 272) (i32.const 4096) (i32.const 32))
      (i64.store (i32.const 304) (i64.sub (local.get $new) (local.get $s)))
      (call $write (i32.const 320) (local.get $new))
      (return (call $reply (i32.const 99)))))
    (if (i32.eq (local.get $op) (i32.const 99)) (then
      (memory.copy (i32.const 276) (i32.const 144) (i32.const 9))
      (return (call $reply (i32.const 29)))))
    (if (i32.eq (local.get $op) (i32.const 100)) (then
      (memory.copy (i32.const 276) (i32.const 192) (i32.const 4))
      (return (call $reply (i32.const 24)))))
    (if (i32.eq (local.get $op) (i32.const 101)) (then (return (call $number (local.get $s)))))
    (if (i32.eq (local.get $op) (i32.const 102)) (then (return (call $number (i64.const 21000)))))
    (if (i32.eq (local.get $op) (i32.const 103))
        (then (return (call $number (i64.div_u (local.get $s) (i64.const 100000000000))))))
    (if (i32.eq (local.get $op) (i32.const 104)) (then (return (call $number (i64.const 100000000000)))))
    (if (i32.eq (local.get $op) (i32.const 105)) (then (return (call $number (i64.const 2100000000000000)))))
    (if (i32.eq (local.get $op) (i32.const 1000)) (then (return (call $reply (i32.const 20)))))
    (call $fail (i32.const 2816)))
)
