(module
	(import "seal0" "seal_return" (func $seal_return (param i32 i32 i32)))
	(import "env" "memory" (memory 1 1))

	;; SCALE `Ok(true)`.
	(data (i32.const 0) "\00\01")

	(func (export "deploy"))
	(func (export "call")
		;; flags = 1: the call reverts
		(call $seal_return (i32.const 1) (i32.const 0) (i32.const 2))
	)
)
