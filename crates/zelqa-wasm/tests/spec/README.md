<!-- SPDX-License-Identifier: Apache-2.0 -->
# WebAssembly spec tests

Selected WebAssembly 1.0 core tests from `WebAssembly/spec`, tag `wg-1.0`
(`test/core/*.wast`), under the Apache License 2.0 (`test/LICENSE`). The full
license text is in `LICENSE`.

The `.wast` files were converted with WABT 1.0.42 `wast2json`. WABT 1.0.42 no
longer accepts the legacy `assert_return_canonical_nan` and
`assert_return_arithmetic_nan` forms used by the 1.0 tests, so those lines were
mechanically rewritten to the current syntax before conversion:

    (assert_return_canonical_nan (invoke "add" ...))
    (assert_return (invoke "add" ...) (f32.const nan:canonical))

The result type for the rewrite comes from the invoked field name (`f64.*` /
`f32.*`) or the source file (`f32.wast` / `f64.wast`). Then:

    wast2json NAME.wast -o NAME.json

Only the produced JSON, `.wasm` binaries, and `.wat` sources for malformed text
modules are kept. JSON is minified with Python `json.dumps`.

Selected files (48): address, align, binary, binary-leb128, block, br, br_if,
br_table, call, call_indirect, const, conversions, custom, data, endianness,
exports, f32, f32_bitwise, f32_cmp, f64, f64_bitwise, f64_cmp, fac,
float_literals, forward, i32, i64, if, int_exprs, int_literals, labels, load,
local_get, local_set, local_tee, loop, memory_grow, memory_size, nop, return,
select, stack, start, store, switch, traps, type, unreachable.

`elem.wast` is omitted because WABT rejects its legacy element-segment syntax;
table and indirect-call behaviour is covered by `call_indirect.wast` and
`crates/zelqa-wasm/src/tests.rs`.

## What the harness runs

The harness in `tests/spec.rs` is a JSON command runner; it decodes binary
modules only (there is no WAT parser). It executes 14,778 binary assertions:
13,590 `assert_return`, 786 `assert_invalid`, 129 binary `assert_malformed`,
249 `assert_trap`, 5 `assert_exhaustion`, 14 `assert_unlinkable`, 1
`assert_uninstantiable` and 4 standalone actions. `assert_unlinkable` and
`assert_uninstantiable` require the expected error (for example
`Trap::MemoryOutOfBounds` for `data segment does not fit` and
`Trap::Unreachable` for the trapping start function). The 220 `assert_malformed`
commands whose fixture is raw `.wat` text (`module_type: "text"`) cannot be
checked without a WAT parser; the harness counts and skips them separately so
they do not pass trivially.
