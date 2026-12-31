(module
  (memory (export "memory") 1)
  (global $next (mut i32) (i32.const 1024))

  (func (export "init") (result i32)
    i32.const 16)

  (func (export "tick"))

  (func (export "render"))

  (func (export "on-event") (param i32 i32 i32))

  (func (export "cabi_realloc")
    (param $old i32) (param $old_size i32) (param $align i32) (param $new_size i32)
    (result i32)
    (local $ptr i32)
    (local $end i32)
    (if (i32.eqz (local.get $new_size))
      (then (return (local.get $align))))
    (local.set $ptr
      (i32.and
        (i32.add (global.get $next) (i32.sub (local.get $align) (i32.const 1)))
        (i32.sub (i32.const 0) (local.get $align))))
    (local.set $end (i32.add (local.get $ptr) (local.get $new_size)))
    (if (i32.lt_u (local.get $end) (local.get $ptr))
      (then unreachable))
    (if (i32.gt_u (local.get $end) (i32.mul (memory.size) (i32.const 65536)))
      (then
        (if
          (i32.eq
            (memory.grow
              (i32.add
                (i32.shr_u
                  (i32.sub
                    (i32.sub (local.get $end) (i32.mul (memory.size) (i32.const 65536)))
                    (i32.const 1))
                  (i32.const 16))
                (i32.const 1)))
            (i32.const -1))
          (then unreachable))))
    (global.set $next (local.get $end))
    (memory.copy
      (local.get $ptr)
      (local.get $old)
      (select
        (local.get $old_size)
        (local.get $new_size)
        (i32.lt_u (local.get $old_size) (local.get $new_size))))
    (local.get $ptr)))
