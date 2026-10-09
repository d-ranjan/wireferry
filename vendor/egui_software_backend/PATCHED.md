# egui_software_backend 0.0.3, patched

Unmodified copy of egui_software_backend 0.0.3 from crates.io except for two
changes in `src/winit.rs`, marked "LANShare patch".

## Delayed repaints redrew at once

egui hands every repaint request to the backend with the time it is due.
`user_event` redrew at once whatever that time was. LANShare asks for a
repaint in a second at the end of every frame (and egui itself asks for
delayed repaints, e.g. a blinking text cursor), so the window was redrawn
continuously: one CPU core busy whenever the window was shown.

Now a repaint that isn't due yet is kept in `RunningEguiAppState::repaint_at`
(the earliest one), and `about_to_wait` redraws when it is due or sleeps until
then with `ControlFlow::WaitUntil`. The `WaitUntil` that `user_event` used to
set had no effect, since `handle_event` sets `Wait` on every event.

## The pixel buffer stayed while the window was off screen

LANShare spends most of its time hidden in the tray, but the window-sized
pixel buffer (3 MB at the default size) was kept. `about_to_wait` now shrinks
it to one pixel when the window is hidden or minimized (`shrunk`); the next
frame sizes it to the window again, as every frame does.

Remove this folder and the `[patch.crates-io]` entry in LANShare's
`Cargo.toml` once a release LANShare uses has the fix.
