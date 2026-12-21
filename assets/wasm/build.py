#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Builds assets/wasm/wasi-demo.wasm, the WASI preview1 demo module for M19 T5.

The module is generated directly from WebAssembly binary encoding helpers (no
external assembler). It imports args_sizes_get, args_get, fd_write,
clock_time_get, random_get and proc_exit from wasi_snapshot_preview1, checks
the guest argv count, reads the monotonic clock and 16 random bytes, writes
"hello from wasm\\n" through fd_write and exits with code 0.
"""

from pathlib import Path

WASI = "wasi_snapshot_preview1"


def uleb(n: int) -> bytes:
    out = bytearray()
    while True:
        b = n & 0x7F
        n >>= 7
        if n:
            b |= 0x80
        out.append(b)
        if not n:
            return bytes(out)


def sleb(n: int) -> bytes:
    out = bytearray()
    more = True
    while more:
        b = n & 0x7F
        n >>= 7
        if (n == 0 and not (b & 0x40)) or (n == -1 and (b & 0x40)):
            more = False
        else:
            b |= 0x80
        out.append(b)
    return bytes(out)


def name(s: str) -> bytes:
    b = s.encode()
    return uleb(len(b)) + b


def section(section_id: int, payload: bytes) -> bytes:
    return bytes([section_id]) + uleb(len(payload)) + payload


def func_type(params, results) -> bytes:
    return (
        bytes([0x60])
        + uleb(len(params))
        + bytes(params)
        + uleb(len(results))
        + bytes(results)
    )


def import_func(module: str, field: str, type_index: int) -> bytes:
    return name(module) + name(field) + bytes([0x00]) + uleb(type_index)


def main() -> None:
    i32 = 0x7F
    i64 = 0x7E
    types = [
        func_type([i32, i32], [i32]),  # 0: args_sizes_get, args_get, random_get
        func_type([i32, i32, i32, i32], [i32]),  # 1: fd_write
        func_type([i32, i64, i32], [i32]),  # 2: clock_time_get
        func_type([i32], []),  # 3: proc_exit
        func_type([], []),  # 4: _start
    ]
    imports = [
        (f"{WASI}", "args_sizes_get", 0),
        (WASI, "args_get", 0),
        (WASI, "fd_write", 1),
        (WASI, "clock_time_get", 2),
        (WASI, "random_get", 0),
        (WASI, "proc_exit", 3),
    ]
    # Imported functions are indices 0..5; _start is function 6.
    start_index = len(imports)
    msg = b"hello from wasm\n"
    msg_addr = 1024

    body = bytearray()

    def i32c(n: int) -> None:
        body.extend(b"\x41" + sleb(n))

    def i64c(n: int) -> None:
        body.extend(b"\x42" + sleb(n))

    def call(index: int) -> None:
        body.extend(b"\x10" + uleb(index))

    def if_exit(code: int) -> None:
        # Stack top is the condition; exit with `code` when it is non-zero.
        body.extend(b"\x04\x40")
        i32c(code)
        call(5)
        body.extend(b"\x0b")

    # argv count from args_sizes_get(0, 4) must be 2 and errno must be 0.
    i32c(0)
    i32c(4)
    call(0)
    i32c(0)
    body.append(0x47)  # i32.ne
    if_exit(1)
    i32c(0)
    body.extend(b"\x28\x02\x00")  # i32.load align=2 offset=0
    i32c(2)
    body.append(0x47)
    if_exit(1)

    # Fill argv at memory[16..] from the buffer at 64.
    i32c(16)
    i32c(64)
    call(1)
    i32c(0)
    body.append(0x47)
    if_exit(1)

    # Monotonic clock time at memory[8..16] must be non-zero.
    i32c(0)
    i64c(0)
    i32c(8)
    call(3)
    i32c(0)
    body.append(0x47)
    if_exit(1)
    i32c(8)
    body.extend(b"\x29\x03\x00")  # i64.load align=3 offset=0
    body.append(0x50)  # i64.eqz
    if_exit(1)

    # 16 random bytes at memory[256..272].
    i32c(256)
    i32c(16)
    call(4)
    i32c(0)
    body.append(0x47)
    if_exit(1)

    # iovec {ptr=msg_addr, len=len(msg)} at memory[32..40].
    i32c(32)
    i32c(msg_addr)
    body.extend(b"\x36\x02\x00")  # i32.store align=2 offset=0
    i32c(36)
    i32c(len(msg))
    body.extend(b"\x36\x02\x00")

    # fd_write(1, 32, 1, 40) with nwritten at memory[40..44].
    i32c(1)
    i32c(32)
    i32c(1)
    i32c(40)
    call(2)
    i32c(0)
    body.append(0x47)
    if_exit(1)
    i32c(40)
    body.extend(b"\x28\x02\x00")
    i32c(len(msg))
    body.append(0x47)
    if_exit(1)

    # proc_exit(0).
    i32c(0)
    call(5)
    body.append(0x0B)  # end of function

    code_body = b"\x00" + bytes(body)  # zero local groups

    module = bytearray(b"\x00asm\x01\x00\x00\x00")
    module += section(1, uleb(len(types)) + b"".join(types))
    module += section(
        2,
        uleb(len(imports))
        + b"".join(import_func(m, f, t) for m, f, t in imports),
    )
    module += section(3, uleb(1) + uleb(4))
    module += section(5, uleb(1) + b"\x01" + uleb(1) + uleb(1))
    module += section(
        7,
        uleb(2)
        + name("_start")
        + b"\x00"
        + uleb(start_index)
        + name("memory")
        + b"\x02"
        + uleb(0),
    )
    module += section(10, uleb(1) + uleb(len(code_body)) + code_body)
    data_seg = (
        uleb(0)
        + b"\x41"
        + sleb(msg_addr)
        + b"\x0b"
        + uleb(len(msg))
        + msg
    )
    module += section(11, uleb(1) + data_seg)

    out = Path(__file__).with_name("wasi-demo.wasm")
    out.write_bytes(module)
    print(f"wrote {out} ({len(module)} bytes)")


if __name__ == "__main__":
    main()
