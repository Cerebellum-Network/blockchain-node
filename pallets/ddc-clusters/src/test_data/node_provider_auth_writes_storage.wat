(module
	(import "seal0" "seal_set_storage" (func $set_storage (param i32 i32 i32)))
	(import "seal0" "seal_return" (func $seal_return (param i32 i32 i32)))
	(import "env" "memory" (memory 1 1))

	;; bytes 0..32: storage key; bytes 32..34: SCALE `Ok(true)`, the answer an ink! whitelist returns.
	(data (i32.const 32) "\00\01")

	(func (export "deploy"))
	(func (export "call")
		(call $set_storage (i32.const 0) (i32.const 32) (i32.const 2))
		(call $seal_return (i32.const 0) (i32.const 32) (i32.const 2))
	)
)
