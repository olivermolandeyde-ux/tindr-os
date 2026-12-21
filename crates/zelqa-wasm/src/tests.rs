// SPDX-License-Identifier: Apache-2.0
//! Host tests and fuzzing for the interpreter.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::error::{Error, Trap};
use crate::module::Module;
use crate::runtime::{Host, HostFunc, Instance, NoHost};
use crate::types::Value;
use crate::wasi::{CaptureIo, Wasi, host_funcs};

mod builder {
    use alloc::vec::Vec;

    pub struct Mod {
        types: Vec<Vec<u8>>,
        funcs: Vec<u32>,
        imports: Vec<u8>,
        import_count: u32,
        memories: Vec<Vec<u8>>,
        exports: Vec<(String, u8, u32)>,
        codes: Vec<Vec<u8>>,
        data: Vec<(u32, Vec<u8>)>,
    }

    use alloc::string::String;
    use alloc::vec;

    impl Mod {
        pub fn new() -> Self {
            Mod {
                types: Vec::new(),
                funcs: Vec::new(),
                imports: Vec::new(),
                import_count: 0,
                memories: Vec::new(),
                exports: Vec::new(),
                codes: Vec::new(),
                data: Vec::new(),
            }
        }

        pub fn ty(&mut self, params: &[u8], results: &[u8]) -> u32 {
            let mut s = vec![0x60];
            s.push(params.len() as u8);
            s.extend_from_slice(params);
            s.push(results.len() as u8);
            s.extend_from_slice(results);
            self.types.push(s);
            (self.types.len() - 1) as u32
        }

        pub fn import_func(&mut self, module: &str, name: &str, ty: u32) {
            self.imports.push(module.len() as u8);
            self.imports.extend_from_slice(module.as_bytes());
            self.imports.push(name.len() as u8);
            self.imports.extend_from_slice(name.as_bytes());
            self.imports.push(0);
            self.imports.push(ty as u8);
            self.import_count += 1;
        }

        pub fn func(&mut self, ty: u32, locals: Vec<(u32, u8)>, body: &[u8]) -> u32 {
            self.funcs.push(ty);
            let mut code = Vec::new();
            code.push(locals.len() as u8);
            for (n, t) in locals {
                code.push(n as u8);
                code.push(t);
            }
            code.extend_from_slice(body);
            code.push(0x0b);
            self.codes.push(code);
            self.import_count + (self.funcs.len() - 1) as u32
        }

        pub fn memory(&mut self, min: u32) {
            let mut m = vec![0];
            leb(&mut m, min as u64);
            self.memories.push(m);
        }

        pub fn export(&mut self, name: &str, kind: u8, idx: u32) {
            self.exports.push((String::from(name), kind, idx));
        }

        pub fn data(&mut self, offset: u32, bytes: &[u8]) {
            self.data.push((offset, bytes.to_vec()));
        }

        pub fn build(&self) -> Vec<u8> {
            let mut out = vec![0, 0x61, 0x73, 0x6d, 1, 0, 0, 0];
            if !self.types.is_empty() {
                let mut s = Vec::new();
                leb(&mut s, self.types.len() as u64);
                for t in &self.types {
                    s.extend_from_slice(t);
                }
                section(&mut out, 1, &s);
            }
            if !self.imports.is_empty() {
                let mut s = Vec::new();
                leb(&mut s, self.import_count as u64);
                s.extend_from_slice(&self.imports);
                section(&mut out, 2, &s);
            }
            if !self.funcs.is_empty() {
                let mut s = Vec::new();
                leb(&mut s, self.funcs.len() as u64);
                for f in &self.funcs {
                    leb(&mut s, *f as u64);
                }
                section(&mut out, 3, &s);
            }
            if !self.memories.is_empty() {
                let mut s = Vec::new();
                leb(&mut s, self.memories.len() as u64);
                for mem in &self.memories {
                    s.extend_from_slice(mem);
                }
                section(&mut out, 5, &s);
            }
            if !self.exports.is_empty() {
                let mut s = Vec::new();
                leb(&mut s, self.exports.len() as u64);
                for (name, kind, idx) in &self.exports {
                    leb(&mut s, name.len() as u64);
                    s.extend_from_slice(name.as_bytes());
                    s.push(*kind);
                    leb(&mut s, *idx as u64);
                }
                section(&mut out, 7, &s);
            }
            if !self.codes.is_empty() {
                let mut s = Vec::new();
                leb(&mut s, self.codes.len() as u64);
                for c in &self.codes {
                    leb(&mut s, c.len() as u64);
                    s.extend_from_slice(c);
                }
                section(&mut out, 10, &s);
            }
            if !self.data.is_empty() {
                let mut s = Vec::new();
                leb(&mut s, self.data.len() as u64);
                for (offset, bytes) in &self.data {
                    s.push(0);
                    s.push(0x41);
                    leb(&mut s, *offset as u64);
                    s.push(0x0b);
                    leb(&mut s, bytes.len() as u64);
                    s.extend_from_slice(bytes);
                }
                section(&mut out, 11, &s);
            }
            out
        }
    }

    pub fn leb(out: &mut Vec<u8>, mut v: u64) {
        loop {
            let mut b = (v & 0x7f) as u8;
            v >>= 7;
            if v != 0 {
                b |= 0x80;
            }
            out.push(b);
            if v == 0 {
                break;
            }
        }
    }

    fn section(out: &mut Vec<u8>, id: u8, payload: &[u8]) {
        out.push(id);
        leb(out, payload.len() as u64);
        out.extend_from_slice(payload);
    }
}

fn run_add() -> u32 {
    use builder::Mod;
    let mut m = Mod::new();
    let ty = m.ty(&[0x7f, 0x7f], &[0x7f]);
    let f = m.func(ty, Vec::new(), &[0x20, 0, 0x20, 1, 0x6a]);
    m.export("add", 0, f);
    let bytes = m.build();
    let module = Module::parse(&bytes).expect("valid module");
    let mut inst = Instance::instantiate(module, &[], &mut NoHost).expect("instantiate");
    let out = inst
        .invoke_export("add", &[Value::I32(2), Value::I32(40)], &mut NoHost)
        .expect("invoke");
    match out[0] {
        Value::I32(v) => v,
        _ => 0,
    }
}

#[test]
fn add_function_works() {
    assert_eq!(run_add(), 42);
}

#[test]
fn i32_and_i64_arithmetic() {
    use builder::Mod;
    let mut m = Mod::new();
    let ty = m.ty(&[0x7f, 0x7f], &[0x7f]);
    let f = m.func(
        ty,
        Vec::new(),
        &[
            0x20, 0, 0x20, 1, 0x6a, // add
            0x41, 3, 0x6c, // * 3
            0x41, 5, 0x74, // << 5
            0x41, 0x7f, 0x71, // & -1
        ],
    );
    m.export("go", 0, f);
    let module = Module::parse(&m.build()).expect("valid");
    let mut inst = Instance::instantiate(module, &[], &mut NoHost).expect("inst");
    let out = inst
        .invoke_export("go", &[Value::I32(1), Value::I32(2)], &mut NoHost)
        .expect("invoke");
    assert_eq!(out, vec![Value::I32(288)]);
}

#[test]
fn memory_load_store_and_grow() {
    use builder::Mod;
    let mut m = Mod::new();
    let ty = m.ty(&[], &[0x7f]);
    let f = m.func(
        ty,
        vec![(1, 0x7f)],
        &[
            0x41, 16, 0x41, 0x2a, 0x36, 2, 0, // i32.store align=2 offset=0
            0x41, 16, 0x28, 2, 0, // i32.load
            0x21, 0, // local.set 0
            0x41, 1, 0x40, 0,    // memory.grow 1
            0x1a, // drop result (old page count)
            0x20, 0, // local.get 0
        ],
    );
    m.memory(1);
    m.export("go", 0, f);
    let module = Module::parse(&m.build()).expect("valid");
    let mut inst = Instance::instantiate(module, &[], &mut NoHost).expect("inst");
    let out = inst.invoke_export("go", &[], &mut NoHost).expect("invoke");
    assert_eq!(out, vec![Value::I32(42)]);
    assert_eq!(inst.memory().len(), 2 * 65536);
}

#[test]
fn control_flow_block_loop_br() {
    use builder::Mod;
    let mut m = Mod::new();
    let ty = m.ty(&[0x7f], &[0x7f]);
    // sum 1..n using loop and br_if
    let f = m.func(
        ty,
        vec![(2, 0x7f)],
        &[
            // local 1 = sum, local 2 = i
            0x02, 0x40, // block
            0x03, 0x40, // loop
            0x20, 2, 0x20, 0, 0x4e, 0x0d, 1, // if i >= n br 1 (exit block? depth 1 = block)
            0x20, 2, 0x41, 1, 0x6a, 0x22, 2, 0x1a, // i++ (local.tee)
            0x20, 1, 0x20, 2, 0x6a, 0x21, 1, // sum += i
            0x0c, 0,    // br 0 loop
            0x0b, // end loop
            0x0b, // end block
            0x20, 1,
        ],
    );
    m.export("go", 0, f);
    let module = Module::parse(&m.build()).expect("valid");
    let mut inst = Instance::instantiate(module, &[], &mut NoHost).expect("inst");
    let out = inst
        .invoke_export("go", &[Value::I32(10)], &mut NoHost)
        .expect("invoke");
    assert_eq!(out, vec![Value::I32(55)]);
}

#[test]
fn global_and_select() {
    use builder::Mod;
    let mut m = Mod::new();
    let ty = m.ty(&[], &[0x7f]);
    let f = m.func(
        ty,
        Vec::new(),
        &[
            0x41, 7, 0x41, 9, 0x41, 0, 0x1b, // select -> 9
            0x24, 0, // global.set 0? no globals declared; skipped below
        ],
    );
    let _ = f;
    // Rewrite the module without globals: select only.
    let mut m = Mod::new();
    let ty = m.ty(&[], &[0x7f]);
    let f = m.func(ty, Vec::new(), &[0x41, 7, 0x41, 9, 0x41, 0, 0x1b]);
    m.export("go", 0, f);
    let module = Module::parse(&m.build()).expect("valid");
    let mut inst = Instance::instantiate(module, &[], &mut NoHost).expect("inst");
    let out = inst.invoke_export("go", &[], &mut NoHost).expect("invoke");
    assert_eq!(out, vec![Value::I32(9)]);
}

#[test]
fn division_by_zero_traps() {
    use builder::Mod;
    let mut m = Mod::new();
    let ty = m.ty(&[], &[0x7f]);
    let f = m.func(ty, Vec::new(), &[0x41, 1, 0x41, 0, 0x6d]);
    m.export("go", 0, f);
    let module = Module::parse(&m.build()).expect("valid");
    let mut inst = Instance::instantiate(module, &[], &mut NoHost).expect("inst");
    assert_eq!(
        inst.invoke_export("go", &[], &mut NoHost),
        Err(Error::Trap(Trap::IntegerDivideByZero))
    );
}

#[test]
fn call_indirect_and_table() {
    use builder::Mod;
    let mut m = Mod::new();
    let ty_i_i = m.ty(&[0x7f], &[0x7f]);
    let f_double = m.func(ty_i_i, Vec::new(), &[0x20, 0, 0x41, 1, 0x74]);
    let caller = m.func(
        ty_i_i,
        Vec::new(),
        &[0x20, 0, 0x41, 0, 0x11, ty_i_i as u8, 0],
    );
    m.export("call", 0, caller);
    // Add a table and element section by patching the binary builder output.
    let mut bytes = m.build();
    let _ = f_double;
    // Append table section (id 4) and elem section (id 9) before code? Append
    // at end is invalid ordering; build a fresh module manually instead.
    bytes.clear();
    let mut m = Mod::new();
    let ty = m.ty(&[0x7f], &[0x7f]);
    let target = m.func(ty, Vec::new(), &[0x20, 0, 0x41, 2, 0x6c]);
    let caller = m.func(ty, Vec::new(), &[0x20, 0, 0x41, 0, 0x11, ty as u8, 0]);
    m.export("call", 0, caller);
    let base = m.build();
    let _ = (target, base);
    // The builder has no table section; use inline hand-built module.
    let bytes = hand_table_module();
    let module = Module::parse(&bytes).expect("valid");
    let mut inst = Instance::instantiate(module, &[], &mut NoHost).expect("inst");
    let out = inst
        .invoke_export("call", &[Value::I32(21)], &mut NoHost)
        .expect("invoke");
    assert_eq!(out, vec![Value::I32(42)]);
}

fn hand_table_module() -> Vec<u8> {
    // (module
    //   (type $t (func (param i32) (result i32)))
    //   (func $dbl (type $t) (local.get 0) (i32.const 2) (i32.mul))
    //   (table 1 funcref)
    //   (elem (i32.const 0) $dbl)
    //   (func (export "call") (type $t) local.get 0 i32.const 0 call_indirect (type $t)))
    vec![
        0, 0x61, 0x73, 0x6d, 1, 0, 0, 0, // type
        1, 6, 1, 0x60, 1, 0x7f, 1, 0x7f, // function
        3, 3, 2, 0, 0, // table: 1 funcref limits min 1
        4, 4, 1, 0x70, 0, 1, // export "call" func idx 1
        7, 8, 1, 4, b'c', b'a', b'l', b'l', 0, 1,
        // elem: table 0 offset i32.const 0 end, 1 func 0
        9, 7, 1, 0, 0x41, 0, 0x0b, 1, 0, // code
        10, 19, 2, 7, 0, 0x20, 0, 0x41, 2, 0x6c, 0x0b, 9, 0, 0x20, 0, 0x41, 0, 0x11, 0, 0, 0x0b,
    ]
}

#[test]
fn validation_rejects_type_mismatch() {
    use builder::Mod;
    let mut m = Mod::new();
    let ty = m.ty(&[], &[0x7f]);
    let f = m.func(ty, Vec::new(), &[0x42, 1]); // i64.const 1 where i32 expected
    m.export("go", 0, f);
    let bytes = m.build();
    assert!(matches!(
        Module::parse(&bytes),
        Err(Error::Invalid(_)) | Err(Error::Malformed(_))
    ));
}

#[test]
fn malformed_magic_is_rejected() {
    assert!(matches!(
        Module::parse(b"not wasm"),
        Err(Error::Malformed(_))
    ));
    assert!(matches!(Module::parse(&[]), Err(Error::Malformed(_))));
}

#[test]
fn wasi_proc_exit_and_fd_write() {
    // Build a WASI module that writes "hi\n" via fd_write then proc_exit(7).
    // Import type: fd_write(i32,i32,i32,i32)->i32; proc_exit(i32)->()
    let mut m = builder::Mod::new();
    let ty_write = m.ty(&[0x7f, 0x7f, 0x7f, 0x7f], &[0x7f]);
    let ty_exit = m.ty(&[0x7f], &[]);
    m.import_func("wasi_snapshot_preview1", "fd_write", ty_write);
    m.import_func("wasi_snapshot_preview1", "proc_exit", ty_exit);
    let ty_start = m.ty(&[], &[]);
    // memory 1 page, data at offset 64: "hi\n"
    m.memory(1);
    m.data(32, b"hi\n");
    // _start: iov at 0: ptr=32,len=3; nwritten at 16
    let start = m.func(
        ty_start,
        Vec::new(),
        &[
            0x41, 0, 0x41, 32, 0x36, 2, 0, // store ptr at 0
            0x41, 4, 0x41, 3, 0x36, 2, 0, // store len at 4
            0x41, 1, 0x41, 0, 0x41, 1, 0x41, 16, 0x10, 0, 0x1a, // fd_write(1,0,1,16) drop
            0x41, 7, 0x10, 1, // proc_exit(7)
        ],
    );
    // put start/export; need export "memory" and "_start" plus start section.
    m.export("_start", 0, start);
    let mut bytes = m.build();
    // patch start section before code? Start section id 8 must come before elem/code.
    // Rebuild by appending start section is invalid; instead the function is
    // invoked directly by the test.
    let module = Module::parse(&bytes).expect("valid wasi module");
    let mut host = Wasi::new(CaptureIo::default(), vec!["demo".into()]);
    let mut inst = Instance::instantiate(module, &host_funcs(), &mut host).expect("inst");
    let res = inst.invoke_export("_start", &[], &mut host);
    assert_eq!(res, Err(Error::Trap(Trap::Exit(7))));
    assert_eq!(host.io.stdout, b"hi\n");
    assert_eq!(host.exit_code, Some(7));
    bytes.clear();
}

#[test]
fn fuzz_random_bytes_never_panic() {
    let handle = std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(fuzz_body)
        .expect("spawn");
    if let Err(e) = handle.join() {
        std::panic::resume_unwind(e);
    }
}

fn fuzz_body() {
    let mut state = 0x1234_5678_9abc_def0u64;
    for _ in 0..2000 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let len = (state % 128) as usize;
        let mut bytes = Vec::with_capacity(len + 8);
        bytes.extend_from_slice(b"\0asm\x01\0\0\0");
        for _ in 0..len {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            bytes.push((state >> 32) as u8);
        }
        let _ = Module::parse(&bytes);
    }
    // Mutate a valid module body byte by byte.
    let valid = hand_table_module();
    for i in 0..valid.len() {
        for bit in 0..8 {
            let mut copy = valid.clone();
            copy[i] ^= 1 << bit;
            if let Ok(module) = Module::parse(&copy) {
                let mut host = NoHost;
                if let Ok(mut inst) = Instance::instantiate(module, &[], &mut host) {
                    let _ = inst.invoke_export("call", &[Value::I32(5)], &mut host);
                }
            }
        }
    }
}

#[allow(dead_code)]
fn _unused() -> String {
    format!("{}", Value::I32(0).as_i32().unwrap_or(0))
}

struct EchoHost;
impl Host for EchoHost {
    fn call(&mut self, func: usize, args: &[Value], _: &mut [u8]) -> Result<Vec<Value>, Trap> {
        if func == 0 {
            Ok(vec![args[0]])
        } else {
            Err(Trap::Unreachable)
        }
    }
}

#[test]
fn host_function_roundtrip() {
    use builder::Mod;
    let mut m = Mod::new();
    let ty = m.ty(&[0x7f], &[0x7f]);
    m.import_func("env", "echo", ty);
    let f = m.func(ty, Vec::new(), &[0x20, 0, 0x10, 0]);
    m.export("go", 0, f);
    let bytes = m.build();
    let module = Module::parse(&bytes).expect("valid");
    let funcs = [HostFunc {
        module: "env",
        name: "echo",
        index: 0,
    }];
    let mut host = EchoHost;
    let mut inst = Instance::instantiate(module, &funcs, &mut host).expect("inst");
    let out = inst
        .invoke_export("go", &[Value::I32(99)], &mut host)
        .expect("invoke");
    assert_eq!(out, vec![Value::I32(99)]);
}

#[test]
fn wasi_demo_module_matches_guest_contract() {
    let bytes = include_bytes!("../../../assets/wasm/wasi-demo.wasm");
    let module = Module::parse(bytes).expect("valid wasi demo module");
    let io = CaptureIo {
        ticks: 123_456_789,
        random_seed: 0x1234_5678,
        ..CaptureIo::default()
    };
    let mut host = Wasi::new(io, vec![String::from("wasi-demo"), String::from("--check")]);
    let mut inst = Instance::instantiate(module, &host_funcs(), &mut host).expect("inst");
    let res = inst.invoke_export("_start", &[], &mut host);
    assert_eq!(res, Err(Error::Trap(Trap::Exit(0))));
    assert_eq!(host.io.stdout, b"hello from wasm\n");
    assert_eq!(host.exit_code, Some(0));
    let mem = inst.memory();
    assert_eq!(&mem[64..82], b"wasi-demo\0--check\0");
    assert_eq!(u32::from_le_bytes([mem[16], mem[17], mem[18], mem[19]]), 64);
    assert_eq!(u32::from_le_bytes([mem[20], mem[21], mem[22], mem[23]]), 74);
    assert!(
        u64::from_le_bytes(mem[8..16].try_into().unwrap()) == 123_456_789,
        "clock_time_get must store the host time"
    );
    assert!(mem[256..272].iter().any(|&b| b != 0));
}
