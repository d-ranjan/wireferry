# i-slint-backend-winit 1.18.1, patched

LANShare's window uses it. Unmodified copy from crates.io except for two fixes for
Windows 7:

- `lib.rs`: the system message-font size was read with
  `SystemParametersInfoForDpi`, which needs Windows 10 1607; the 32-bit
  Windows 7 build would not start. It now uses `SystemParametersInfoW` at
  the system DPI and converts the size to 96 DPI.
- `renderer/sw.rs`: the software renderer presented only what Slint itself
  had redrawn. Without desktop composition (Windows 7 Basic theme, Remote
  Desktop), Windows asks a window to repaint the area another window
  uncovered; Slint has nothing dirty then, so that area kept the other
  window's pixels. The whole buffer is now presented on every redraw.
  Drawing stays partial; only the copy to the screen is full.

Found with the Windows 7 spike in `../../slint-win7-spike`. Redo these changes when upgrading Slint.
