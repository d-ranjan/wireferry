# winit 0.30.13, patched

Unmodified copy of winit 0.30.13 from crates.io except for one fix:

`IDropTarget::DragEnter`, `DragOver` and `Drop` take `POINTL pt` **by value**
(Windows SDK `oleidl.h`). winit declares it as `*const POINTL`.

- On x64 an 8-byte struct and a pointer are both passed in one register, so
  the bug is invisible.
- On 32-bit Windows (`stdcall`) the struct takes 8 bytes of stack, the
  pointer 4. Every later argument is read from the wrong slot: `pdwEffect`
  becomes the cursor's y coordinate, writing to it faults, and Windows stops
  talking to the drop target. LANShare then shows its drop overlay forever
  and never receives the dropped files.

Changed files:

- `src/platform_impl/windows/definitions.rs` — `IDropTargetVtbl`
- `src/platform_impl/windows/drop_handler.rs` — the three implementations

Remove this folder and the `[patch.crates-io]` entry in LANShare's
`Cargo.toml` once a winit release LANShare uses has the fix.
