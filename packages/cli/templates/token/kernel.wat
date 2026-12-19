(module
  (func $main::next_supply (param $s i64) (result i64)
    (select (i64.add (local.get $s) (i64.const 100000000000))
            (local.get $s) (i64.le_u (local.get $s) (i64.const 2099900000000000)))))
