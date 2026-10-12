# windows-core 0.62.2, patched

Unmodified copy from crates.io except that `CoCreateFreeThreadedMarshaler`,
`CoTaskMemAlloc` and `CoTaskMemFree` are imported from `ole32.dll` instead
of `combase.dll`, which Windows 7 doesn't have (`src/imp/marshaler.rs`,
`src/imp/bindings.rs`). `ole32.dll` exports the same functions on every
Windows version.

Pulled in by Slint's font lookup (`fontique`).

The `windows` crate (used by Slint's screen reader support, `accesskit_windows`)
still declares `CoTaskMemFree` and `CoCreateFreeThreadedMarshaler` in
`combase.dll`. The linker takes a function from the first import library that has it, so
`.cargo/config.toml` puts Windows' own `ole32.lib` first for the Windows 7
target (`-Zpre-link-arg`).
