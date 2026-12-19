(module
  (import "env" "__request_context" (func $ctx_size (result i32)))
  (import "env" "__load_context" (func $ctx_load (param i32) (result i32)))
  (import "env" "__request_storage" (func $size (param i32) (result i32)))
  (import "env" "__load_storage" (func $load (param i32 i32) (result i32)))
  (import "env" "abort" (func $abort (param i32 i32 i32 i32)))
  (memory (export "memory") 1)
  ;; Alkanes ArrayBuffer pointers follow a u32 length. The two 48-byte
  ;; reserve records at 128 and 176 each hold a full Alkane ID and u128 balance.
  (data (i32.const 60) "\05\00\00\00/pool")
  (data (i32.const 124) "\60\00\00\00")
  (func $quote (param i64 i64 i64) (result i64)
    (local i32 i32 i64 i64 i64 i64 i64 i64 i64 i64 i64 i32 i64 i64 i64)
    block (result i64)  ;; label = @1
      local.get 2
      i64.const 997
      i64.mul
      local.set 6
      local.get 0
      i64.const 1000
      i64.mul
      local.set 10
      local.get 10
      local.get 6
      i64.add
      local.set 7
      local.get 6
      local.get 1
      i64.mul
      local.set 8
      local.get 8
      local.get 7
      i64.div_u
      local.set 9
      local.get 9
      local.set 5
      local.get 5
      br 0 (;@1;)
      unreachable
    end)
  (func $swap (param i64 i64 i64 i64) (result i64)
    (local i32 i32 i64 i64 i32 i64 i64 i64 i32 i64 i64 i64)
    block (result i64)  ;; label = @1
      local.get 0
      local.get 1
      local.get 2
      call $quote
      local.set 7
      local.get 7
      local.get 3
      i64.lt_u
      local.set 8
      local.get 8
      if  ;; label = @2
        i64.const 0
        local.set 6
      else
        local.get 7
        local.set 6
      end
      local.get 6
      br 0 (;@1;)
      unreachable
    end)
  (data (i32.const 1020) "\81\01\00\00\7b\22\63\6f\6e\74\72\61\63\74\22\3a\22\43\6f\6e\73\74\61\6e\74\50\72\6f\64\75\63\74\22\2c\22\6d\65\74\68\6f\64\73\22\3a\5b\7b\22\6e\61\6d\65\22\3a\22\69\6e\69\74\69\61\6c\69\7a\65\22\2c\22\6f\70\63\6f\64\65\22\3a\30\2c\22\70\61\72\61\6d\73\22\3a\5b\5d\2c\22\72\65\74\75\72\6e\73\22\3a\22\76\6f\69\64\22\7d\2c\7b\22\6e\61\6d\65\22\3a\22\73\77\61\70\22\2c\22\6f\70\63\6f\64\65\22\3a\31\2c\22\70\61\72\61\6d\73\22\3a\5b\7b\22\74\79\70\65\22\3a\22\75\31\32\38\22\2c\22\6e\61\6d\65\22\3a\22\6d\69\6e\69\6d\75\6d\5f\6f\75\74\70\75\74\22\7d\5d\2c\22\72\65\74\75\72\6e\73\22\3a\22\76\6f\69\64\22\7d\2c\7b\22\6e\61\6d\65\22\3a\22\73\74\61\74\65\22\2c\22\6f\70\63\6f\64\65\22\3a\32\2c\22\70\61\72\61\6d\73\22\3a\5b\5d\2c\22\72\65\74\75\72\6e\73\22\3a\22\56\65\63\3c\75\38\3e\22\7d\2c\7b\22\6e\61\6d\65\22\3a\22\71\75\6f\74\65\22\2c\22\6f\70\63\6f\64\65\22\3a\33\2c\22\70\61\72\61\6d\73\22\3a\5b\7b\22\74\79\70\65\22\3a\22\75\31\32\38\22\2c\22\6e\61\6d\65\22\3a\22\64\69\72\65\63\74\69\6f\6e\22\7d\2c\7b\22\74\79\70\65\22\3a\22\75\31\32\38\22\2c\22\6e\61\6d\65\22\3a\22\61\6d\6f\75\6e\74\5f\69\6e\22\7d\5d\2c\22\72\65\74\75\72\6e\73\22\3a\22\75\31\32\38\22\7d\5d\7d")
  (func (export "__meta") (result i32) i32.const 1024)

  (func $reply (param $len i32) (result i32)
    (i32.store (i32.const 252) (local.get $len))
    i32.const 256)

  ;; Length-prefixed error strings. All rejection paths precede writes to the
  ;; cleared reply, leaving an empty transfer list and an empty storage map.
  (data (i32.const 2048) "\0dinvalid input")
  (data (i32.const 2080) "\0einvalid assets")
  (data (i32.const 2112) "\0einvalid amount")
  (data (i32.const 2144) "\13already initialized")
  (data (i32.const 2176) "\0cinvalid pool")
  (data (i32.const 2208) "\08slippage")
  (data (i32.const 2240) "\0eunknown opcode")
  (func $fail (param $p i32) (result i32)
    (local $n i32)
    (local.set $n (i32.load8_u (local.get $p)))
    (i32.store (i32.const 276) (i32.const 0xa079c308))
    (memory.copy (i32.const 280) (i32.add (local.get $p) (i32.const 1)) (local.get $n))
    (call $abort (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0))
    (call $reply (i32.add (i32.const 24) (local.get $n))))

  ;; Read an unsigned 128-bit field. Each caller rejects the overflow sentinel.
  (func $small (param $p i32) (result i32)
    (if (i64.ne (i64.load offset=8 (local.get $p)) (i64.const 0))
        (then (return (i32.const -1))))
    (if (i32.load offset=4 (local.get $p)) (then (return (i32.const -1))))
    (i32.load (local.get $p)))

  ;; Invalid amounts map to zero. Callers require positive values.
  (func $amount (param $p i32) (result i64)
    (local $n i32)
    (local.set $n (call $small (local.get $p)))
    (select (i64.extend_i32_u (local.get $n)) (i64.const 0)
            (i32.le_u (local.get $n) (i32.const 100000000))))

  (func $same (param $a i32) (param $b i32) (result i32)
    (i32.and
      (i32.and (i64.eq (i64.load (local.get $a)) (i64.load (local.get $b)))
               (i64.eq (i64.load offset=8 (local.get $a)) (i64.load offset=8 (local.get $b))))
      (i32.and (i64.eq (i64.load offset=16 (local.get $a)) (i64.load offset=16 (local.get $b)))
               (i64.eq (i64.load offset=24 (local.get $a)) (i64.load offset=24 (local.get $b))))))

  ;; Allow only deployed Alkane namespaces. Never trade the pool's own ID.
  (func $asset (param $p i32) (result i32)
    (local $b i32)
    (if (call $same (local.get $p) (i32.const 4096)) (then (return (i32.const 0))))
    (local.set $b (call $small (local.get $p)))
    (i32.or (i32.eq (local.get $b) (i32.const 2))
      (i32.or (i32.eq (local.get $b) (i32.const 4))
              (i32.eq (local.get $b) (i32.const 32)))))

  ;; Append one storage write after the outgoing transfers.
  (func $save (param $p i32) (result i32)
    (i32.store (local.get $p) (i32.const 1))
    (memory.copy (i32.add (local.get $p) (i32.const 4)) (i32.const 60) (i32.const 9))
    (i32.store offset=13 (local.get $p) (i32.const 96))
    (memory.copy (i32.add (local.get $p) (i32.const 17)) (i32.const 128) (i32.const 96))
    (call $reply (i32.sub (i32.add (local.get $p) (i32.const 113)) (i32.const 256))))

  (func (export "__execute") (result i32)
    (local $len i32) (local $end i32) (local $count i32) (local $op i32)
    (local $args i32) (local $i i32) (local $size i32) (local $dir i32)
    (local $src i32) (local $dst i32)
    (local $x i64) (local $y i64) (local $dx i64) (local $min i64) (local $out i64)

    (memory.fill (i32.const 256) (i32.const 0) (i32.const 177))
    (local.set $len (call $ctx_size))
    (if (i32.or (i32.and (local.get $len) (i32.const 15))
          (i32.or (i32.lt_u (local.get $len) (i32.const 112))
                  (i32.gt_u (local.get $len) (i32.const 4096))))
        (then (return (call $fail (i32.const 2048)))))
    (i32.store (i32.const 4092) (local.get $len))
    (drop (call $ctx_load (i32.const 4096)))
    (local.set $end (i32.add (i32.const 4096) (local.get $len)))

    ;; Header: myself, caller, vout, incoming count. Each transfer occupies 48
    ;; bytes, followed by the opcode and arguments as little-endian u128 words.
    (local.set $count (call $small (i32.const 4176)))
    (if (i32.gt_u (local.get $count) (i32.const 2))
        (then (return (call $fail (i32.const 2080)))))
    (local.set $args (i32.add (i32.const 4192) (i32.mul (local.get $count) (i32.const 48))))
    (local.set $i (i32.add (local.get $args) (i32.const 16)))
    (if (i32.gt_u (local.get $i) (local.get $end))
        (then (return (call $fail (i32.const 2048)))))
    (local.set $op (call $small (local.get $args)))
    (if (i32.gt_u (local.get $op) (i32.const 3))
        (then (return (call $fail (i32.const 2240)))))
    ;; [0] with two assets, [1,minOut] with one, [2] or [3,dir,dx] without.
    (if (i32.ne (local.get $count)
          (select (i32.sub (i32.const 2) (local.get $op)) (i32.const 0)
                  (i32.lt_u (local.get $op) (i32.const 2))))
        (then (return (call $fail (i32.const 2080)))))
    (if (i32.eq (local.get $op) (i32.const 1))
        (then (local.set $i (i32.add (local.get $i) (i32.const 16)))))
    (if (i32.eq (local.get $op) (i32.const 3))
        (then (local.set $i (i32.add (local.get $i) (i32.const 32)))))
    (if (i32.gt_u (local.get $i) (local.get $end))
        (then (return (call $fail (i32.const 2048)))))
    (block $done
      (loop $pad
        (br_if $done (i32.eq (local.get $i) (local.get $end)))
        (if (i64.ne (i64.load (local.get $i)) (i64.const 0))
            (then (return (call $fail (i32.const 2048)))))
        (local.set $i (i32.add (local.get $i) (i32.const 8)))
        (br $pad)))

    ;; Seed once in received order. No LP tokens or withdrawal path.
    (local.set $size (call $size (i32.const 64)))
    (if (i32.eqz (local.get $op))
        (then
          (if (local.get $size) (then (return (call $fail (i32.const 2144)))))
          (memory.copy (i32.const 128) (i32.const 4192) (i32.const 96)))
        (else
          (if (i32.ne (local.get $size) (i32.const 96))
              (then (return (call $fail (i32.const 2176)))))
          (drop (call $load (i32.const 64) (i32.const 128)))))

    ;; Enforce identical invariants for a new pair and a stored pair.
    (if (i32.or (call $same (i32.const 128) (i32.const 176))
          (i32.eqz (i32.and (call $asset (i32.const 128)) (call $asset (i32.const 176)))))
        (then (return (call $fail (i32.const 2080)))))
    (if (i32.or (i64.eqz (call $amount (i32.const 160)))
                (i64.eqz (call $amount (i32.const 208))))
        (then (return (call $fail (i32.const 2112)))))
    (if (i32.eqz (local.get $op)) (then (return (call $save (i32.const 272)))))
    (if (i32.eq (local.get $op) (i32.const 2))
        (then
          (memory.copy (i32.const 276) (i32.const 128) (i32.const 96))
          (return (call $reply (i32.const 116)))))

    (if (i32.eq (local.get $op) (i32.const 1))
        (then
          ;; The asset actually deposited determines the direction.
          (local.set $dir (call $same (i32.const 4192) (i32.const 176)))
          (if (i32.eqz (i32.or (local.get $dir) (call $same (i32.const 4192) (i32.const 128))))
              (then (return (call $fail (i32.const 2080)))))
          (local.set $dx (call $amount (i32.const 4224)))
          (local.set $min (call $amount (i32.add (local.get $args) (i32.const 16))))
          (if (i64.eqz (local.get $min)) (then (return (call $fail (i32.const 2112))))))
        (else
          (local.set $dir (call $small (i32.add (local.get $args) (i32.const 16))))
          (if (i32.gt_u (local.get $dir) (i32.const 1))
              (then (return (call $fail (i32.const 2048)))))
          (local.set $dx (call $amount (i32.add (local.get $args) (i32.const 32))))))

    (local.set $src (select (i32.const 176) (i32.const 128) (local.get $dir)))
    (local.set $dst (select (i32.const 128) (i32.const 176) (local.get $dir)))
    (local.set $x (i64.load offset=32 (local.get $src)))
    (local.set $y (i64.load offset=32 (local.get $dst)))
    (if (i32.or (i64.eqz (local.get $dx))
                (i64.gt_u (i64.add (local.get $x) (local.get $dx)) (i64.const 100000000)))
        (then (return (call $fail (i32.const 2112)))))
    (local.set $out
      (if (result i64) (i32.eq (local.get $op) (i32.const 3))
          (then (call $quote (local.get $x) (local.get $y) (local.get $dx)))
          (else (call $swap (local.get $x) (local.get $y) (local.get $dx) (local.get $min)))))
    (if (i64.ge_u (local.get $out) (local.get $y))
        (then (return (call $fail (i32.const 2176)))))
    (if (i32.eq (local.get $op) (i32.const 3))
        (then
          (i64.store (i32.const 276) (local.get $out))
          (return (call $reply (i32.const 36)))))
    (if (i64.lt_u (local.get $out) (local.get $min))
        (then (return (call $fail (i32.const 2208)))))

    ;; Credit the full input including its fee and transfer only the output.
    (i64.store offset=32 (local.get $src) (i64.add (local.get $x) (local.get $dx)))
    (i64.store offset=32 (local.get $dst) (i64.sub (local.get $y) (local.get $out)))
    (i32.store (i32.const 256) (i32.const 1))
    (memory.copy (i32.const 272) (local.get $dst) (i32.const 32))
    (i64.store (i32.const 304) (local.get $out))
    (call $save (i32.const 320)))
)
