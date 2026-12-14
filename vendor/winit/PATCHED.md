# winit 0.30.13, patched

Unmodified copy of winit 0.30.13 from crates.io except for two changes.

## 1. Drag and drop on 32-bit Windows


`IDropTarget::DragEnter`, `DragOver` and `Drop` take `POINTL pt` **by value**
(Windows SDK `oleidl.h`). winit declares it as `*const POINTL`.

- On x64 an 8-byte struct and a pointer are both passed in one register, so
  the bug is invisible.
- On 32-bit Windows (`stdcall`) the struct takes 8 bytes of stack, the
  pointer 4. Every later argument is read from the wrong slot: `pdwEffect`
  becomes the cursor's y coordinate, writing to it faults, and Windows stops
  talking to the drop target. AntarShare then shows its drop overlay forever
  and never receives the dropped files.

Changed files:

- `src/platform_impl/windows/definitions.rs` — `IDropTargetVtbl`
- `src/platform_impl/windows/drop_handler.rs` — the three implementations

## 2. Drag and drop of files on Wayland

winit 0.30 sends `HoveredFile`, `DroppedFile` and `HoveredFileCancelled` on
Windows, X11 and macOS, but has no drag and drop on Wayland at all, so files
dragged from GNOME Files or Dolphin onto AntarShare did nothing. The Wayland
toolkit underneath (smithay-client-toolkit 0.19, `data_device_manager`) has
it; the patch connects it:

- every seat gets a `wl_data_device`;
- on enter, an offer with `text/uri-list` is accepted as a copy and its list
  is read through the event loop (a pipe from the file manager);
- once read, the window gets `HoveredFile` for each file; after the drop,
  `DroppedFile` for each, and the offer is finished. Leaving without a drop
  sends `HoveredFileCancelled`. Drags without files are refused.

Changed files:

- `src/platform_impl/linux/wayland/dnd.rs` — new: the handlers and the
  `text/uri-list` parsing (with a test)
- `src/platform_impl/linux/wayland/mod.rs` — `mod dnd`
- `src/platform_impl/linux/wayland/state.rs` — binds `wl_data_device_manager`,
  holds the current drag
- `src/platform_impl/linux/wayland/seat/mod.rs` — a data device per seat

## Removing

Remove this folder and the `[patch.crates-io]` entry in AntarShare's
`Cargo.toml` once a winit release AntarShare uses has both: the `POINTL`
fix and drag and drop on Wayland. Until then, redo both when upgrading
winit (Slint chooses the winit version).
