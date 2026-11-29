;; fixtures/exceptions/legacy.wat for the test game (`ibc-testgame`), with its import module. A throw and
;; catch in the legacy encoding of wasm exception handling (`try` / `catch`), which clang emits for
;; `-fwasm-exceptions` unless given `-mllvm -wasm-use-legacy-eh=false`. Wasmtime cannot run it, so the
;; runner (platform/runner/tests/exceptions.rs) and the upload check (platform/coordinator/src/wasmcheck.rs)
;; both refuse it.
(module
  (import "testgame" "end_turn" (func $end_turn))
  (memory (export "memory") 1)
  (tag $miss (param i32))
  (func (export "_start")
    loop $turn
      try
        i32.const 3
        throw $miss
      catch $miss
        drop
      end
      call $end_turn
      br $turn
    end))
