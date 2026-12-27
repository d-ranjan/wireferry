# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

WireFerry: fast file sharing and messaging on your local network, for Windows with a WhatsApp-style Slint UI. The engine also builds for Android, for a Kotlin phone app being built (`docs/android.md`); everything else is Windows only. User docs live in `docs/`; keep the README short and put new documentation on the matching `docs/*.md` page.

## Commands

```powershell
cargo build --release                      # target\release\wireferry.exe
cargo clippy --all-targets                 # must stay warning-free
cargo fmt
cargo test                                 # everything
cargo test --lib proto::                   # engine unit tests, filtered by module path
cargo test --test transfer <name>          # one end-to-end test (tests/transfer.rs)
cargo test --test cowork <name>            # shared folders, two engines in one process (tests/cowork.rs)
cargo test -p wireferry-app <name>          # tests of the UI's logic (app/src/ui/**)
powershell -ExecutionPolicy Bypass -File tools\build-win7.ps1   # 32-bit Win7 build -> dist\, runs the import check
powershell -ExecutionPolicy Bypass -File tools\build-installer.ps1   # both builds (dist\wireferry-x64.exe, dist\wireferry-win7-x86.exe) + Inno Setup 7 -> dist\WireFerry-Setup-<version>.exe and dist\WireFerry-Setup-<version>-win7-x86.exe
powershell -ExecutionPolicy Bypass -File tools\build-pi.ps1 -Quick   # Raspberry Pi package for trying a change -> dist\wireferry_<version>-1_arm64.deb; releases get theirs from linux.yml
cargo +nightly test --release --target i686-win7-windows-msvc '-Zbuild-std=std,panic_abort,test'   # 32-bit tests; debug mode hits a nightly link bug
cargo ndk -t arm64-v8a check -p wireferry   # the engine for Android (needs the NDK, docs/building.md#android)
cargo test -p wireferry-android            # the Android bridge (android/rust), two engines over loopback
```

`cargo build --release` fails with "Access is denied" when the user has WireFerry running from `target\release`. Don't kill their process; report it instead.

## Architecture

**Packages.** A workspace of three (plus `android/rust`, `wireferry-android`, the phone app's uniffi bridge, and `android/uniffi-bindgen`; members, but not default members): the root package `wireferry` (`src/lib.rs`) is the engine (discovery, send/recv, history, model) and knows nothing about the UI; `ui/` (`wireferry-ui`) is only `ui/*.slint` compiled into Rust (it doesn't know the engine); `app/` (`wireferry-app`, builds `wireferry.exe`) has `main.rs`, which starts the engine, and `app/src/ui/`, the Rust side of the window. The window is its own package so engine and `app/` changes don't recompile its generated code (a `.slint` change costs about 4 minutes in release), and so it alone is optimised for size (`opt-level = "z"`; on the engine that cost ~25% single-stream transfer speed). Keep engine code out of `ui/` and window code out of `src/`. In the engine, desktop-only modules (tray, window, instance, autostart, firewall, sound, cowork) exist for Windows, Linux (`src/linux/`) and macOS (`src/macos/`, which shares Linux's window module; `docs/mac.md`), and Android-only code (`platform`) is `#[cfg(target_os = "android")]`; no Cargo features. `wireferry::apply_ports` (re)starts the listener and discovery on the configured ports; a port that can't be bound becomes a sidebar warning, never a silent fallback to another port.

**Shared state.** Everything goes through one `Arc<model::Shared>`: config, peers, transfers, messages, warnings, the history handle. Lists are behind mutexes (always use `model::lock`, which ignores poisoning); progress counters are atomics. The engine calls `Shared::notify()` after visible changes; the UI installs a notifier that refreshes the window (coalesced through `invoke_from_event_loop`).

**Transfers.** Wire format is in `proto.rs`: every connection opens with a `LANS` request (protocol number, kind: transfer or text message), then a transfer streams frames `item, offset, len`. Transfers ≥16 MB use several TCP streams that pull 4 MB chunks from a shared `ChunkCursor`. The sender has one prefetch thread reading files ahead. The receiver writes through one in-order writer thread per transfer, using a reorder buffer, into a hidden `.wireferry-incoming-<id>` staging folder (files are created at their first chunk), then moves the files into place and records what it placed (`Transfer::placed`, what a delete removes). Incoming requests can wait for Accept/Decline (`Transfer::decide` / `wait_decision`). A failed transfer's staging folder is kept for 7 days, with a `<staging>.json` description (`recv::Partial`; `clean_staging` removes older ones at startup), so `send::retry` can resume it (request kind 6, see `docs/protocol.md#resuming`).

**History.** SQLite (`rusqlite`, bundled, with `functions`: search matches through `wireferry_matches`, i.e. `search::Query::matches`) in `history.rs`. Each `Transfer`/`Message` has a `Versions` counter; the `history` writer thread stores whatever changed about once a second. Pages are 50 items; retention runs only at startup.

**UI rule.** The `.slint` files only show the `Store` global and report what the person did through one callback, `Store.act(kind, a, b)`; `App::act` (`app/src/ui/app.rs`) performs every state change (the one other callback, `clipboard-has-files`, only answers whether Ctrl+V should send files), then `App::refresh` (`app/src/ui/refresh.rs`) fills `Store` again. Only widget state (typed text, Settings values being edited, scroll positions) lives in Slint. Lists change only in the rows that differ (`app::sync`) and equal property values are no-ops, so Slint redraws only what changed; keep it that way (no rebuilding whole models). `ui::act` queues actions that arrive while the `App` is busy (file pickers run a message loop), and `with_app` skips rather than double-borrowing. Never compute a size from the element's own `width` in a binding (binding loop); set it in `changed width`. A `Rectangle` takes no size from children that come and go (`if`): wrap them in a layout that is always there, and let that layout size it rather than binding `height: x.preferred-height` (that measures wrapped text before its width is known, so it comes out a line short). Text the person typed goes into `StyledText` only through `refresh::escape_markdown`. Use the widgets in `ui/widgets.slint`, not Slint's `std-widgets` ComboBox, SpinBox or ContextMenuArea: those look unlike the rest of the window, and the context menu is a native one that stays light in dark mode. Logic that should be testable without the window lives outside `refresh.rs`, e.g. `chat.rs`, `draft.rs` in `app/src/ui/`; rules the phone app needs too (which devices show, why sending is refused, the timeline, error texts) go in the engine's `src/view/`, without UI types.

**Windows 7 constraints.** The 32-bit build must not import anything Windows 7 lacks; `tools/check-win7-imports.ps1` (run by the build script) enforces this.
- `rfd` is pinned to `=0.16.0`, because newer versions import from `combase.dll`.
- `windows-sys` stays at 0.52.
- `vendor/winit` is winit 0.30.13 with an IDropTarget `POINTL` signature fix for 32-bit drag-and-drop, and file drops on Wayland (which winit lacks), used via `[patch.crates-io]` (see `vendor/winit/PATCHED.md`).
- `vendor/i-slint-backend-winit` (Slint 1.18.1) avoids `SystemParametersInfoForDpi`, presents the whole buffer on every redraw (otherwise stale pixels without desktop composition), and on Wayland doesn't create a window before it's shown (a hidden start left an undrawn window); `vendor/windows-core` and `vendor/windows-result` import from `ole32.dll` instead of `combase.dll` and drop `RoOriginateErrorW`; the `windows` crate (accesskit) still names `combase.dll` for two of them, so `.cargo/config.toml` puts `ole32.lib` first for the Win7 target (`-Zpre-link-arg`; the linker takes the first import library that has a function). `vendor/i-slint-renderer-software` (not a Windows 7 matter) draws each pixel of a thin border on a rounded shape once; it used to blend both edges into the same pixels, which beaded chips and pill buttons. See each `PATCHED.md`; redo them when upgrading Slint.
- Windows 7's DirectWrite has no font fallback: `ui::add_font_fallbacks` names a font per script. Software-renderer limits: no drop shadows (fake them with offset rectangles), no `border-radius` with `clip`, no rotation.
- The Slint compiler can crash (internal panic) instead of reporting an error; bisect by compiling parts of the UI. A component that inherits `ContextMenuArea` and wraps children inside a layout triggered it.

Check the Win7 build after adding dependencies or Win32 calls.

**Window and tray.** The window is created when first shown (`window::before_window` handles the tray's Open/Quit until then). Closing it only hides it (`window.rs` subclasses the window once `window::attach` finds it); a close that gets through ends the event loop (`on_close_requested`); `tray.rs` owns the tray icon, menu and notifications while hidden; `instance.rs` allows one WireFerry per profile and makes a second start show the running one. `--minimized` (used by start-at-sign-in) starts hidden in the tray. Start-at-sign-in is switched on once on the main profile's first run (`Config::autostart_default_applied`), so running a dev build without `--profile` registers that `.exe`.

**Installer.** `installer/wireferry.iss` (Inno Setup 7) relies on things in the app: the tray window class `WireFerry.Tray` and its quit message (`WM_APP + 3`, `tray::WM_QUIT_APP`), `wireferry.exe --firewall allow|remove` (run elevated by Setup), and the Run-key entry format in `autostart.rs`. Keep them in step. `app/build.rs` embeds the icon and the application manifest (Common Controls 6, supported OS list) by writing a `.res` the MSVC linker takes directly; it also writes `wireferry.ico` for Setup. Installing changes the system (Program Files, firewall, HKCU Run), so leave running the installer to the user.

**Encryption.** Every connection is a Noise session (`src/secure/`): `send.rs` opens it with `secure::connect_any` and checks `Shared::trust`, `recv.rs` accepts it with `secure::accept`. A device's first key is remembered (`devices.json`); a different key is refused until it is confirmed again: the asked PC shows a number, the person asking types it, and SPAKE2 checks it (`secure::pairing`, request kind 7; `Pairing::submit`/`close` from the UI). Contacts are separate from keys: a `contact` flag next to the key in `devices.json` (`Trust::add_contact`/`remove_contact`), set by a contact request the other PC accepts (request kind 8, `send::ask_contact`/`answer_contact`, open requests in `Shared::contact_requests`, both PCs online). Removing a contact (`Shared::remove_contact`) is silent and stops its shared folders. **Only contacts** (Settings → Privacy, `Config::visible_to`) hides the PC: `Shared::hidden` (false while "Let people find me" runs, `Shared::let_people_find`), discovery unicasts to `Shared::hidden_targets`, and `recv::handle` drops other connections before the handshake (`may_connect_from`) and after it (`may_reach`). Tests use `Shared::new` (fresh in-memory key); the app uses `Shared::open` (key in `key.dat`, DPAPI).

**Co-work (shared folders).** `src/cowork/` is a second engine beside chat (design and reasons in `docs/cowork.md`, messages in `docs/protocol.md`): an `Engine` in `Shared::cowork` (started by `cowork::init`, in-memory in tests via `Engine::start`), one `Link` thread per device that connects and keeps one encrypted session (request kind 4, contacts only, see `Engine::may_connect`), and one worker thread per shared folder (`folder.rs`) that does everything touching the files and `cowork.db`; messages from the other PC only record what they say and wake it. Never block a thread that reads a session on writing to it (the writer thread and queue exist for that). The folder watcher keeps two overlapped `ReadDirectoryChangesW` requests pending, since changes while none is pending are lost; test it under CPU load, not only idle. Tests that cut a connection must stop both sides from reconnecting first (`disconnect` in `tests/cowork.rs`). Every path from the other PC goes through `cowork::paths`; nothing is replaced or deleted without `history::keep` first.

**The app's name.** Text people read names the app through `wireferry::NAME` (in `.slint`, `Store.app-name`), never a literal "WireFerry": the Windows app can be built under another name with `WIREFERRY_NAME` (`tools\build-installer.ps1 -Name`, `docs/building.md#another-name`). File and folder names, the data folder, the firewall rules, the Run-key entry, the mutex and tray class keep the regular name.

**Protocol and logs.** Raise `proto::PROTOCOL` with every incompatible wire change; the `LANS` marker + protocol number at the start of every request, the reply format, and the announcement's `app`/`v`/`uuid` must never change (see `docs/protocol.md`). Numbers on the wire are big-endian. Log through the `log` crate (`log::info!`/`warn!`); never log message texts or file contents.

**Profiles.** `--profile <name>` or `WIREFERRY_PROFILE` runs a separate instance with its own config, history, port (41819), single-instance lock and tray. Use a throwaway profile with its own `discovery_port` when running the real app for testing, so it doesn't announce itself to the user's network, and delete its files afterwards (`%APPDATA%\WireFerry\config\*-<profile>.*`, `Downloads\WireFerry-<profile>`).

## Verifying UI changes

The user checks how things look. After a visual change, build it and tell them exactly what to look at (which screen, which state, what should be different) instead of rendering, cropping and comparing screenshots yourself. Use tests for behaviour, not looks. To check that the window shows something, run it with a throwaway profile and list what it exposes to screen readers (UI Automation) rather than taking screenshots.

Tests must not press Settings → Save: it writes the real config file under `%APPDATA%`.

Tests listen on 127.0.0.1 only (`recv::start_on`/`restart_on` with `LOOPBACK`), never on all adapters: Windows Firewall prompts the user for every new test program that does.

## Working with this user

- Discuss the design and get approval before implementing features or structural changes.
- Commit only when asked. End commit messages with the `Co-Authored-By` trailer.
- Don't change firewall or other system security settings yourself. The firewall card in Settings → Network does that through UAC, at the user's request.
- UI text stays plain: no technical explanations in the interface.
