(module
  (func $main::add (param $count i64) (param $delta i64) (result i64)
    (i64.add (local.get $count) (local.get $delta))))
