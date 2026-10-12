# windows-result 0.4.1, patched

Unmodified copy from crates.io except that `RoOriginateErrorW` (from
`api-ms-win-core-winrt-error-l1-1-0.dll`, Windows 8 and later) is no longer
called or imported (`src/bindings.rs`, `src/error.rs`). It only reports an
error to an attached debugger.

Pulled in by Slint's font lookup (`fontique`).
