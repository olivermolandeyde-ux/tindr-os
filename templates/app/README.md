<!-- SPDX-License-Identifier: Apache-2.0 -->
# ZELQA app template

A minimal ZELQA program in C (`main.c`) or Rust (`main.rs`). Both print
`sdk-app-ok` and exit with status 0.

Build from the repository root:

```sh
sdk/zelqa-cc --arch x86_64 -o build/hello-x86.elf templates/app/main.c
sdk/zelqa-rs --arch aarch64 -o build/hello-arm.elf templates/app/main.rs
```

`manifest` is a Hearth service manifest. See [docs/sdk.md](../../docs/sdk.md)
for the syscall surface, handles, the manifest format and troubleshooting.
